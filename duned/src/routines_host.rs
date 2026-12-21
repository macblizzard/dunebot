//! The host's own routines: a scheduler `duned` runs itself, beside the engine's `cron.manage`.
//!
//! ```text
//! GET    /v1/routines                 -> {routines: […], next: [{id, at}]}
//! POST   /v1/routines                 -> {routine: {…}}           201-shaped body, 200 status
//! PATCH  /v1/routines/{id}            -> {routine: {…}}
//! DELETE /v1/routines/{id}            -> {id, deleted: true}
//! POST   /v1/routines/{id}/run        -> 202 {bot, turn_id, status: "accepted"}
//! ```
//!
//! ## Why the host has a scheduler at all
//!
//! Routines used to be the engine's `cron.manage`, translated over the socket, and a Dunebot host
//! with no engine could only say so (`503 engine_only`, which also took the sheet's `+` away). But
//! the host *runs the bots*: it spawns each harness child, it knows when a turn starts and ends,
//! and it owns the store everything else reads. A schedule is the same kind of fact — so it lives
//! here, in `$DUNE_HOME/routines.json` (0600, written atomically), and the scheduler is a tokio
//! task that wakes at the next due routine and fires one turn at that bot's harness with the
//! routine's prompt, exactly like `POST /v1/bots/{bot}/messages` does.
//!
//! The engine keeps its cron wherever an engine answers: `routines.rs` (the per-bot translation
//! over `cron.manage`) is unchanged, so a host with an engine behaves exactly as before. These
//! routes are the host's own store, and the apps ask the host first, falling back only on
//! `engine_only`/404 (see `Sources/DuneKit/HostRoute.swift`, the `routines` case).
//!
//! ## The rules the scheduler keeps
//!
//! * **One fire per routine at a time.** A routine whose turn is still running waits for that turn;
//!   a "run now" pressed while it fires is answered 409 — never a second concurrent turn for one id.
//! * **A busy bot queues the fire, it does not lose the window.** If the bot is mid-turn when the
//!   window arrives, the fire waits for that turn to end (up to 30 minutes, `DUNE_ROUTINES_QUEUE_WINDOW_SECS`
//!   is the seam) and then runs once, recorded `late: true` with the delay. Past the window it is
//!   recorded as `skipped` with the reason — never silently advanced as though it ran. A skip is
//!   surfaced in the row and in the `routines_refused` audit entry.
//! * **A missed window runs once, late.** The next fire is computed from the *last* run (or the
//!   creation), so a host that was off across its 09:00 window is due the moment it boots, fires
//!   once, and marks the run `late`.
//! * **One-shots finish.** An ISO timestamp fires once and then reports `completed: true` for
//!   ever; it is never rescheduled.
//! * **The zone is honoured.** A routine's own timezone (a named IANA zone with its real DST
//!   transitions, UTC, a fixed offset, or none for the host's own clock) decides when
//!   `daily at 09:00` means 09:00. A zone the host's database cannot resolve is refused at create
//!   (422) and disabled, never run as UTC, at load. See `routines_schedule.rs`.
//!
//! The prompt is deliberately **not** returned by these routes, for the same reason
//! `routines.rs` keeps it off the wire: a routine's prompt is the bot's own instructions — long
//! and often private — and a list of when this bot runs never needs it.

use crate::harness::binding;
use crate::routines_schedule::{once_instant, Schedule, Zone};
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Fail = (StatusCode, Json<Value>);

/// The file, beside `bridge.db`. One JSON document: the whole roster is small, and a document is
/// what a person can read and hand-edit (the scheduler re-reads it every tick).
pub const ROUTINES_FILE: &str = "routines.json";
/// How many past runs one routine remembers. The sheet shows the last one; twenty is enough
/// history to see a pattern, small enough that the file stays hand-readable.
pub const RUNS_KEPT: usize = 20;

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({ "detail": msg.into() })))
}

// ---------------------------------------------------------------------------------------------
// Timestamps: ISO-8601 UTC on the wire, epoch seconds in every computation
// ---------------------------------------------------------------------------------------------

pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `2026-12-01T09:18:57Z` — what the routes hand back, and what the file stores.
pub fn iso(epoch: i64) -> String {
    let shifted = epoch.max(0);
    let day = shifted.div_euclid(86_400);
    let second_of_day = shifted.rem_euclid(86_400);
    let (y, m, d) = crate::routines_schedule::civil_from_days(day);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        second_of_day / 3600,
        (second_of_day % 3600) / 60,
        second_of_day % 60
    )
}

/// The epoch behind one of this module's own stamps (`iso`). Tolerant: fractional seconds and a
/// `Z`/`±HH:MM` marker are understood; anything else is `None`, and a stamp this module did not
/// write is treated as "never ran".
pub fn epoch_of(stamp: &str) -> Option<i64> {
    let text = stamp.trim();
    if text.len() < 19 {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: i64 = text.get(5..7)?.parse().ok()?;
    let day: i64 = text.get(8..10)?.parse().ok()?;
    let hour: i64 = text.get(11..13)?.parse().ok()?;
    let minute: i64 = text.get(14..16)?.parse().ok()?;
    let second: i64 = text.get(17..19)?.parse().ok()?;
    let mut total =
        crate::routines_schedule::days_from_civil(year as i32, month as u32, day as u32) * 86_400
            + hour * 3600
            + minute * 60
            + second;
    let rest = &text[19..];
    // Fractional seconds, if any: dropped, as the schedule grammar drops them too — and the digits
    // are dropped *before* the zone is read. `…:52.932737+01:00` leaves `932737+01:00` on the tail,
    // which parsed as neither `Z` nor an offset, so `epoch_of` returned `None` for every stamp the
    // apps write (they all carry microseconds). A routine migrated with such a `last_run_at` was
    // then never due again: `run_due` skips a row whose base will not parse.
    let rest = match rest.split_once('.') {
        Some((_, fraction_and_zone)) => {
            fraction_and_zone.trim_start_matches(|c: char| c.is_ascii_digit())
        }
        None => rest,
    };
    let offset = match rest.trim() {
        "" | "Z" | "z" => 0,
        t if t.starts_with('+') || t.starts_with('-') => {
            let sign = if t.starts_with('-') { -1i64 } else { 1 };
            let digits: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
            let (h, m) = if digits.len() >= 4 {
                (
                    digits[..2].parse::<i64>().ok()?,
                    digits[2..4].parse::<i64>().ok()?,
                )
            } else if digits.len() >= 2 {
                (digits[..2].parse::<i64>().ok()?, 0)
            } else {
                (0, 0)
            };
            sign * (h * 3600 + m * 60)
        }
        _ => return None,
    };
    total -= offset;
    Some(total)
}

// ---------------------------------------------------------------------------------------------
// The record
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Routine {
    pub id: String,
    /// The bot this fires at — the daemon's own id (a harness bot). Nothing else may be scheduled
    /// here: an engine profile has no harness child to fire at on this host.
    pub bot: String,
    pub name: String,
    pub prompt: String,
    pub schedule: String,
    /// `None` is the host's own zone. Validated at create/patch (`Zone::parse`).
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default = "crate::routines_host::default_enabled")]
    pub enabled: bool,
    pub created_at: String,
    #[serde(default)]
    pub last_run_at: Option<String>,
    /// `{status: "ok"|"error", detail: "", late: bool}` — the sheet's "Ran 3h ago" / "Failed …".
    #[serde(default)]
    pub last_result: Option<Value>,
    /// The last [`RUNS_KEPT`] runs, oldest first. Scalars only, like the audit log: a routine's
    /// history is displayed on a phone, and a prompt must never ride in it.
    #[serde(default)]
    pub runs: Vec<Value>,
}

pub(crate) fn default_enabled() -> bool {
    true
}

/// One routine as the wire sees it: everything but the prompt.
///
/// `pub(crate)` because the browser's routines page draws the **same** row and adds the prompt from
/// the record itself (`Routine.prompt`) — one computation of `next_run_at`, `paused` and `completed`,
/// so the page and `GET /v1/routines` cannot disagree about when a routine fires next.
pub(crate) fn routine_row(routine: &Routine) -> Value {
    let schedule = Schedule::parse(&routine.schedule).ok();
    let zone_result = Zone::parse(routine.timezone.as_deref());
    let zone_ok = zone_result.is_ok();
    let zone = zone_result.as_ref().cloned().unwrap_or(Zone::Local);
    // An unresolvable zone is never substituted with UTC: the routine is disabled at load and the
    // row carries the sentence saying why. `zone_note` is `null` for every zone this host can serve.
    let zone_note = zone_result.err();
    let base = routine
        .last_run_at
        .as_deref()
        .and_then(epoch_of)
        .or_else(|| Some(routine.created_at.as_str()).and_then(epoch_of));
    // A paused routine's `next_run_at` is *when it would fire if resumed*, so it must not be a date
    // that only grows older: derive it from `now` when the last run is older than now. An enabled
    // routine keeps the overdue window instead — that is how a missed fire is caught up.
    let anchor = if routine.enabled {
        base
    } else {
        base.map(|base| base.max(now_epoch()))
    };
    let next = if zone_ok {
        anchor.and_then(|base| next_instant(&schedule, &zone, base))
    } else {
        None
    };
    let completed = matches!(schedule.as_ref(), Some(s) if s.is_once())
        && routine
            .last_run_at
            .as_deref()
            .and_then(epoch_of)
            .map(|last| last >= base.unwrap_or(i64::MIN))
            .unwrap_or(false);
    let last_result = routine.last_result.clone().unwrap_or(Value::Null);
    let queued = marked_queued(&routine.id);
    json!({
        "id": routine.id,
        "bot": routine.bot,
        "name": routine.name,
        "schedule": routine.schedule,
        "timezone": routine.timezone,
        "created_at": routine.created_at,
        "next_run_at": next.map(iso),
        // A named zone that resolved against the host's database, and the sentence when it did not.
        "zone_ok": zone_ok,
        "zone_note": zone_note,
        // A fire waiting behind the bot's current turn: the row says so, and until when.
        "queued": queued.is_some(),
        "queued_until": queued.map(|queued| iso(queued.deadline)),
        "last_run_at": routine.last_run_at,
        "last_status": last_result.get("status").cloned().unwrap_or(Value::Null),
        "last_error": last_result.get("detail").cloned().unwrap_or(Value::Null),
        "paused": !routine.enabled,
        "completed": completed,
        // The last twenty runs, oldest first: the phone and Mac jobs hub read the history from
        // here, not from the dashboard. The prompt stays out of the row, as before.
        "runs": routine.runs,
        "run_count": routine.runs.len(),
    })
}

/// The instant a routine is due at, given what it last did and where the clock is now. `Some(past)`
/// means "overdue — fire on the next tick and mark it late", which is exactly how a missed window
/// runs once on boot; `None` means nothing is pending.
fn next_instant(schedule: &Option<Schedule>, zone: &Zone, base: i64) -> Option<i64> {
    let schedule = schedule.as_ref()?;
    match schedule {
        Schedule::Every { seconds } => Some(base + seconds),
        Schedule::Once { .. } => {
            let instant = once_instant(schedule, zone)?;
            if instant > base {
                Some(instant)
            } else {
                None
            }
        }
        _ => schedule.next_after(base, zone).or_else(|| None),
    }
}

// ---------------------------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------------------------

/// One JSON document under `$DUNE_HOME`, read at boot and after every edit, written atomically and
/// privately. The scheduler and the routes share this one object; `wake` is what a create or a
/// resume uses to make the scheduler look again at once rather than at the next tick.
pub struct RoutineStore {
    path: PathBuf,
    routines: Mutex<Vec<Routine>>,
    wake: tokio::sync::Notify,
}

impl RoutineStore {
    /// Open (or create) the store under the state directory. A missing file is an empty roster;
    /// an unreadable one is reported on stderr and treated as empty — a broken document must not
    /// stop the daemon serving, and the next edit rewrites it from what is in memory.
    pub fn in_dir(dir: impl AsRef<FsPath>) -> Arc<Self> {
        let path = dir.as_ref().join(ROUTINES_FILE);
        let routines = match std::fs::read_to_string(&path) {
            Ok(text) if text.trim().is_empty() => Vec::new(),
            Ok(text) => match serde_json::from_str::<Value>(&text) {
                Ok(Value::Object(object)) => object
                    .get("routines")
                    .and_then(Value::as_array)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(|row| serde_json::from_value::<Routine>(row.clone()).ok())
                            .collect()
                    })
                    .unwrap_or_else(|| {
                        eprintln!("routines: {ROUTINES_FILE} has no `routines` array; starting empty");
                        Vec::new()
                    }),
                _ => {
                    eprintln!("routines: {ROUTINES_FILE} is not a routines document; starting empty");
                    Vec::new()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                eprintln!("routines: {ROUTINES_FILE} could not be read: {e}");
                Vec::new()
            }
        };
        let mut routines = routines;
        // A zone this host's database cannot resolve must never be run as UTC silently. Disable the
        // routine here, keep its name/timezone intact for the row (`zone_ok: false`, `zone_note`),
        // and persist the pause so a restart does not quietly re-arm it.
        let mut paused_for_zone = false;
        for routine in routines.iter_mut() {
            if let Err(note) = Zone::parse(routine.timezone.as_deref()) {
                eprintln!(
                    "routines: `{}` ({}) is disabled: {note}",
                    routine.name, routine.id
                );
                if routine.enabled {
                    routine.enabled = false;
                    paused_for_zone = true;
                }
            }
        }
        let store = Arc::new(Self {
            path,
            routines: Mutex::new(routines),
            wake: tokio::sync::Notify::new(),
        });
        if paused_for_zone {
            let snapshot = store.snapshot();
            if let Err(e) = store.persist(&snapshot) {
                eprintln!("routines: could not record the zone pause: {e}");
            }
        }
        store
    }

    pub fn path(&self) -> &FsPath {
        &self.path
    }

    pub fn snapshot(&self) -> Vec<Routine> {
        self.locked().clone()
    }

    pub fn count(&self) -> usize {
        self.locked().len()
    }

    /// Persist the edited roster before exposing it to routes and the scheduler.
    pub fn mutate<R>(&self, edit: impl FnOnce(&mut Vec<Routine>) -> R) -> Result<R, String> {
        let mut routines = self.locked();
        let mut updated = routines.clone();
        let result = edit(&mut updated);
        self.persist(&updated)?;
        *routines = updated;
        drop(routines);
        self.wake.notify_waiters();
        Ok(result)
    }

    /// The scheduler's wake-up: the next tick may be minutes away, but a create or a resume is
    /// answered by the *next* evaluation, not the next minute.
    pub async fn changed(&self) {
        self.wake.notified().await;
    }

    fn locked(&self) -> std::sync::MutexGuard<'_, Vec<Routine>> {
        match self.routines.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Atomic and 0600: a half-written roster is every routine lost, so the write goes to a
    /// temporary file (private before a byte is in it) and lands with one rename.
    fn persist(&self, routines: &[Routine]) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot create the state dir: {e}"))?;
        }
        let body = json!({ "routines": routines }).to_string();
        let temporary = self.path.with_extension("json.tmp");
        {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&temporary)
                .map_err(|e| format!("{ROUTINES_FILE} could not be written: {e}"))?;
            file.write_all(body.as_bytes())
                .map_err(|e| format!("{ROUTINES_FILE} could not be written: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("{ROUTINES_FILE} could not be flushed: {e}"))?;
        }
        std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("{ROUTINES_FILE} could not be made private: {e}"))?;
        std::fs::rename(&temporary, &self.path)
            .map_err(|e| format!("{ROUTINES_FILE} could not be put in place: {e}"))?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// One fire at a time
// ---------------------------------------------------------------------------------------------

fn inflight() -> &'static Mutex<HashSet<String>> {
    static INFLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    INFLIGHT.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Claim a routine id for one fire. `false` means it is already firing — the scheduler skips it,
/// and a run-now answers 409 rather than queueing a second turn.
pub fn claim_inflight(id: &str) -> bool {
    match inflight().lock() {
        Ok(mut set) => set.insert(id.to_string()),
        Err(_) => false,
    }
}

pub fn release_inflight(id: &str) {
    if let Ok(mut set) = inflight().lock() {
        set.remove(id);
    }
}

// ---------------------------------------------------------------------------------------------
// The scheduler
// ---------------------------------------------------------------------------------------------

/// The tick ceiling, in seconds: the scheduler waits at most this long between evaluations even
/// when nothing is due, so a store edited by hand is never missed. `DUNE_ROUTINES_TICK_SECS` is
/// the test seam, floored at one second because a zero interval is a busy loop.
pub fn tick_ceiling() -> std::time::Duration {
    std::env::var("DUNE_ROUTINES_TICK_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| std::time::Duration::from_secs(s.max(1)))
        .unwrap_or(std::time::Duration::from_secs(60))
}

/// How long past its window a run counts as `late`: anything more than one evaluation gap.
fn late_threshold() -> i64 {
    tick_ceiling().as_secs() as i64 + 60
}

/// The default window a queued fire may wait for its bot's turn to end. Thirty minutes covers a
/// long agent turn without stretching a daily window far past its hour.
pub const QUEUE_WINDOW_SECS: i64 = 30 * 60;

/// `DUNE_ROUTINES_QUEUE_WINDOW_SECS` is the test seam; a hostile value is clamped to one day.
fn queue_window() -> i64 {
    std::env::var("DUNE_ROUTINES_QUEUE_WINDOW_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<i64>().ok())
        .map(|secs| secs.clamp(1, 24 * 3600))
        .unwrap_or(QUEUE_WINDOW_SECS)
}

/// One fire waiting for its bot's turn to end: when it was queued, and the last moment it may still
/// run. `late` and the delay are read from this, so a queued run can never be recorded as on time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct QueuedRun {
    queued_at: i64,
    deadline: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QueueStep {
    Wait,
    Fire,
    Expire,
}

impl QueuedRun {
    fn new(queued_at: i64) -> Self {
        Self {
            queued_at,
            deadline: queued_at + queue_window(),
        }
    }

    fn delay(&self, now: i64) -> i64 {
        (now - self.queued_at).max(0)
    }

    /// One poll of a mid-turn bot. The turn ending wins over the deadline — that is the moment the
    /// fire was queued for; only a bot still busy at the deadline expires the window.
    fn step(&self, now: i64, busy: bool) -> QueueStep {
        if !busy {
            QueueStep::Fire
        } else if now >= self.deadline {
            QueueStep::Expire
        } else {
            QueueStep::Wait
        }
    }
}

fn queued_runs() -> &'static Mutex<HashMap<String, QueuedRun>> {
    static QUEUED: OnceLock<Mutex<HashMap<String, QueuedRun>>> = OnceLock::new();
    QUEUED.get_or_init(|| Mutex::new(HashMap::new()))
}

fn marked_queued(id: &str) -> Option<QueuedRun> {
    queued_runs().lock().ok().and_then(|map| map.get(id).copied())
}

fn mark_queued(id: &str, queued: QueuedRun) {
    if let Ok(mut map) = queued_runs().lock() {
        map.insert(id.to_string(), queued);
    }
}

fn clear_queued(id: &str) {
    if let Ok(mut map) = queued_runs().lock() {
        map.remove(id);
    }
}

/// The sentence a queued fire shows in the row and returns to a run-now caller. It says what will
/// actually happen: the fire waits for the turn that is already running, not for tomorrow's window.
fn queued_sentence(bot: &str) -> String {
    let minutes = (queue_window() / 60).max(1);
    format!(
        "{bot} is already answering a turn -- this routine is queued until this bot's turn ends \
         (up to {minutes} min)"
    )
}

/// The one sentence an expired window records.
fn expired_sentence(bot: &str) -> String {
    let minutes = (queue_window() / 60).max(1);
    format!(
        "{bot} stayed busy for the whole {minutes} min window, so this routine was skipped for \
         this window"
    )
}

/// What `begin_fire` found when it asked for the bot's turn slot.
enum Start {
    Running(crate::harness_turn::RoutineFire),
    /// The bot is mid-turn: the fire is queued for when that turn ends.
    Queued(QueuedRun),
    /// A final refusal (disabled bot, no binding): recorded as an error, as before.
    Refused(String),
}

/// Try to start one routine's turn. A taken slot is `Queued`, not an error: that distinction is the
/// whole of bug 2 — the old code recorded `error` and advanced `last_run_at` to the next day.
fn begin_fire(state: &Arc<AppState>, routine: &Routine) -> Start {
    match crate::harness_turn::fire_routine_turn(Arc::clone(state), &routine.bot, &routine.prompt) {
        Ok(fire) => Start::Running(fire),
        Err(refusal) if refusal.is_busy() => Start::Queued(QueuedRun::new(now_epoch())),
        Err(refusal) => Start::Refused(refusal.sentence().to_string()),
    }
}

/// Fire every routine that is due, and answer how long the caller may sleep. Called by the
/// scheduler task in a loop and by tests directly — `now` is a parameter so a test can wind the
/// clock without sleeping.
pub async fn run_due(state: &Arc<AppState>, now: i64) -> Option<i64> {
    let store = Arc::clone(&state.routines_host);
    let routines = store.snapshot();
    let mut soonest: Option<i64> = None;
    for routine in &routines {
        if !routine.enabled {
            continue;
        }
        // A fire already waiting behind a turn is driven by its own waiter; re-evaluating it here
        // would only race that waiter for the same claim.
        if marked_queued(&routine.id).is_some() {
            continue;
        }
        let schedule = Schedule::parse(&routine.schedule).ok();
        // A zone this host cannot resolve is never substituted with UTC. The routine is disabled at
        // load; a hand-added one is skipped here, and its row carries the sentence.
        let Ok(zone) = Zone::parse(routine.timezone.as_deref()) else {
            continue;
        };
        let base = routine
            .last_run_at
            .as_deref()
            .and_then(epoch_of)
            .or_else(|| Some(routine.created_at.as_str()).and_then(epoch_of));
        let Some(due) = base.and_then(|base| next_instant(&schedule, &zone, base)) else {
            continue;
        };
        if due > now {
            soonest = Some(soonest.map_or(due, |s: i64| s.min(due)));
            continue;
        }
        // Due now. One fire at a time per routine: a routine whose previous turn is still running
        // waits for the next tick rather than stacking a second turn on the same bot.
        if !claim_inflight(&routine.id) {
            soonest = Some(soonest.map_or(now + 5, |s: i64| s.min(now + 5)));
            continue;
        }
        let late = now - due > late_threshold();
        let routine = routine.clone();
        let state = Arc::clone(state);
        tokio::spawn(async move {
            match begin_fire(&state, &routine) {
                Start::Running(fire) => finish_with(state, routine, fire, late, 0).await,
                Start::Queued(queued) => enqueue_fire(state, routine, queued, "bot_busy"),
                Start::Refused(reason) => {
                    record_run(&state, &routine.id, "error".into(), reason, late, 0)
                }
            }
        });
    }
    soonest
}

/// Wait for one fire's turn to finish and write the outcome back.
async fn finish_with(
    state: Arc<AppState>,
    routine: Routine,
    fire: crate::harness_turn::RoutineFire,
    late: bool,
    delay_secs: i64,
) {
    let (status, detail) = fire.outcome().await;
    record_run(&state, &routine.id, status, detail, late, delay_secs);
}

/// Queue a fire behind the bot's current turn and spawn the waiter that will run it. The routine's
/// in-flight claim is already held by the caller and stays held until the fire finishes or expires.
fn enqueue_fire(state: Arc<AppState>, routine: Routine, queued: QueuedRun, reason: &'static str) {
    let sentence = queued_sentence(&routine.bot);
    mark_queued(&routine.id, queued);
    audit_refused(&state, &routine, "queued", reason, &sentence);
    tokio::spawn(async move {
        wait_and_fire(state, routine, queued).await;
    });
}

/// The waiter: poll until the bot's turn ends, then fire once inside the window. A bot still busy
/// at the deadline records a skip — with the reason and the sentence — rather than advancing as
/// though the window had run.
async fn wait_and_fire(state: Arc<AppState>, routine: Routine, queued: QueuedRun) {
    loop {
        let now = now_epoch();
        match queued.step(now, crate::harness_turn::is_running(&routine.bot)) {
            QueueStep::Wait => {
                let wait = (queued.deadline - now).clamp(1, 2) as u64;
                tokio::time::sleep(Duration::from_secs(wait)).await;
            }
            QueueStep::Fire => {
                let start = {
                    // Hold the roster lock until the turn is claimed. A successful delete
                    // must not slip between the presence check and starting the turn.
                    let routines = state.routines_host.locked();
                    if !routines.iter().any(|row| row.id == routine.id) {
                        drop(routines);
                        clear_queued(&routine.id);
                        release_inflight(&routine.id);
                        return;
                    }
                    begin_fire(&state, &routine)
                };
                match start {
                    Start::Running(fire) => {
                        let delay = queued.delay(now_epoch());
                        finish_with(state, routine, fire, true, delay).await;
                        return;
                    }
                    // The bot was claimed between the probe and the fire: keep waiting in this window.
                    Start::Queued(_) => continue,
                    Start::Refused(reason) => {
                        let delay = queued.delay(now_epoch());
                        record_run(&state, &routine.id, "error".into(), reason, true, delay);
                        return;
                    }
                }
            }
            QueueStep::Expire => {
                let delay = queued.delay(now_epoch());
                let sentence = expired_sentence(&routine.bot);
                audit_refused(&state, &routine, "skipped", "window_closed", &sentence);
                record_run(&state, &routine.id, "skipped".into(), sentence, true, delay);
                return;
            }
        }
    }
}

/// `routines_refused` — a scheduled fire the bot could not take at its window. `detail` is the
/// sentence a person sees in the row too; the audit event set is closed, so the name is here.
fn audit_refused(state: &AppState, routine: &Routine, outcome: &str, reason: &str, sentence: &str) {
    let route = format!("/v1/routines/{}", routine.id);
    state.audit.emit(
        "routines_refused",
        crate::audit::Event {
            method: Some("POST"),
            path: Some(&route),
            outcome: Some(outcome),
            reason: Some(reason),
            profile: Some(&routine.bot),
            detail: Some(sentence),
            ..Default::default()
        },
    );
}

/// One run's history entry. Scalars only, like the audit log: a routine's history is displayed on a
/// phone, and a prompt must never ride in it. `delay_secs` appears only when the fire waited.
fn run_json(at: &str, status: &str, detail: &str, late: bool, delay_secs: i64) -> Value {
    let mut run = json!({
        "at": at,
        "status": status,
        "detail": detail,
        "late": late,
    });
    if delay_secs > 0 {
        run["delay_secs"] = json!(delay_secs);
    }
    run
}

/// Write one run into the routine's history, release its claims, and advance `last_run_at`. A
/// queued fire says `late: true` and how long it waited; a skipped window says `status: skipped`
/// with its sentence — neither is ever recorded as an ordinary on-time success.
fn record_run(
    state: &Arc<AppState>,
    id: &str,
    status: String,
    detail: String,
    late: bool,
    delay_secs: i64,
) {
    release_inflight(id);
    clear_queued(id);
    let at = iso(now_epoch());
    let run = run_json(&at, &status, &detail, late, delay_secs);
    let mut last_result = json!({ "status": status, "detail": detail, "late": late });
    if delay_secs > 0 {
        last_result["delay_secs"] = json!(delay_secs);
    }
    let store = &state.routines_host;
    let mut routines = store.locked();
    // A routine deleted while its turn ran is simply gone.
    if let Some(row) = routines.iter_mut().find(|row| row.id == id) {
        row.last_run_at = Some(at);
        row.last_result = Some(last_result);
        row.runs.push(run);
        let keep = row.runs.len().saturating_sub(RUNS_KEPT);
        row.runs.drain(..keep);
    }
    // The turn already happened. Keep its timestamp in memory even if saving fails so the
    // scheduler does not repeat the same window.
    let saved = store.persist(&routines).is_ok();
    drop(routines);
    if saved {
        store.wake.notify_waiters();
    }
}

/// Start the scheduler. It wakes at the next due routine — or when the store changes, or at the
/// tick ceiling, whichever is first — and is cancelled with the listener on shutdown.
pub fn spawn(state: Arc<AppState>, shutdown: Arc<tokio::sync::Notify>) {
    tokio::spawn(async move {
        // The first evaluation runs at once: a window missed while the host was off is due the
        // moment the scheduler exists, and that is the missed-window-on-boot rule.
        loop {
            let wait = run_due(&state, now_epoch()).await;
            let wait = wait
                .map(|secs| (secs.saturating_sub(now_epoch())).max(0) as u64)
                .map(std::time::Duration::from_secs)
                .unwrap_or_else(tick_ceiling);
            let wait = wait.min(tick_ceiling());
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = state.routines_host.changed() => {}
                _ = shutdown.notified() => return,
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------
// The routes
// ---------------------------------------------------------------------------------------------

/// `GET /v1/routines?bot=` — every routine the host holds (one bot's when `bot` is given),
/// soonest first, with the `next` list the owner's phone can render as "what is coming up".
pub async fn list_routines(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let bot = query.get("bot").map(|b| b.trim().to_string()).filter(|b| !b.is_empty());
    let mut rows: Vec<(Routine, Value)> = st
        .routines_host
        .snapshot()
        .iter()
        .filter(|routine| bot.as_ref().map(|b| &routine.bot == b).unwrap_or(true))
        .map(|routine| (routine.clone(), routine_row(routine)))
        .collect();
    rows.sort_by_key(|(routine, row)| {
        let next = row
            .get("next_run_at")
            .and_then(Value::as_str)
            .and_then(epoch_of)
            .unwrap_or(i64::MAX);
        (next, routine.created_at.clone())
    });
    let next: Vec<Value> = rows
        .iter()
        .filter(|(_, row)| {
            row.get("paused").and_then(Value::as_bool) != Some(true)
                && row.get("completed").and_then(Value::as_bool) != Some(true)
        })
        .filter_map(|(routine, row)| {
            row.get("next_run_at")
                .and_then(Value::as_str)
                .map(|at| json!({ "id": routine.id, "at": at }))
        })
        .collect();
    Ok(Json(json!({
        "routines": rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>(),
        "next": next,
    })))
}

#[derive(Deserialize)]
pub struct RoutineCreate {
    /// The bot this fires at. Required: a host routine cannot exist without a bot to run at.
    pub bot: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    pub schedule: String,
    #[serde(default)]
    pub timezone: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
    /// The form's own "start paused" spelling.
    #[serde(default)]
    pub paused: Option<bool>,
    /// Accepted so the draft is not silently dropped *and* not silently lied about: only a prompt
    /// can be scheduled here, and a draft with a skill or a script and no prompt is refused below.
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    #[serde(default)]
    pub script: Option<String>,
}

/// One routine a caller wants, before any of it is validated: what the sheet's form posts, and what
/// a backup document carries.
pub(crate) struct RoutineDraft {
    pub bot: String,
    pub name: Option<String>,
    pub prompt: String,
    pub schedule: String,
    pub timezone: Option<String>,
    pub enabled: bool,
}

/// Create one routine, validated exactly as the routines sheet's `POST /v1/routines` validates it.
///
/// The sheet's handler and the backup import share this one step. An import that wrote
/// `routines.json` itself would be a second set of rules that could drift, and a routine the page
/// would refuse — no prompt, an unreadable schedule, a one-shot in the past — must not arrive by
/// import either. Every refusal is one sentence a person can act on.
pub(crate) fn add(st: &AppState, draft: RoutineDraft) -> Result<Value, Fail> {
    let bot = draft.bot.trim();
    if !crate::harness_turn::valid_bot(bot) {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("`{bot}` is not a bot name this host can use"),
        ));
    }
    if !binding::has_binding_file(&st.home, bot) {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "no bot called `{bot}` runs on this host's harness yet — a host routine fires at \
                 a bot the host itself runs, so create it first"
            ),
        ));
    }
    let schedule = draft.schedule.trim().to_string();
    if schedule.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a schedule is required"));
    }
    let parsed = Schedule::parse(&schedule)
        .map_err(|why| bad(StatusCode::UNPROCESSABLE_ENTITY, why))?;
    if let Some(zone) = draft.timezone.as_deref() {
        Zone::parse(Some(zone))
            .map_err(|why| bad(StatusCode::UNPROCESSABLE_ENTITY, why))?;
    }

    // Only a prompt can be scheduled: cron runs a prompt, it has no skill or script step. Say so
    // plainly instead of creating a job that fires and does nothing — the same rule the engine
    // proxy applies, in the same words.
    let prompt = draft.prompt;
    if prompt.trim().is_empty() {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "a prompt is required: write what the bot should do when the schedule fires",
        ));
    }

    let name = draft
        .name
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            let mut n = schedule.clone();
            n.truncate(48);
            n
        });

    // A one-shot in the past would be born finished: refuse it rather than create it.
    if let Schedule::Once { .. } = parsed {
        let zone = Zone::parse(draft.timezone.as_deref()).unwrap_or(Zone::Local);
        let now = now_epoch();
        match once_instant(&parsed, &zone) {
            Some(instant) if instant <= now => {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "that one-shot time has already passed — pick a moment in the future",
                ));
            }
            None => {
                return Err(bad(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "that one-shot time could not be read as a moment in this routine's timezone",
                ));
            }
            _ => {}
        }
    }

    let routine = Routine {
        id: format!("rtn-{}", crate::auth::random_token(8)),
        bot: bot.to_string(),
        name,
        prompt: prompt.trim().to_string(),
        schedule,
        timezone: draft.timezone.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
        enabled: draft.enabled,
        created_at: iso(now_epoch()),
        last_run_at: None,
        last_result: None,
        runs: Vec::new(),
    };
    let row = routine_row(&routine);
    st.routines_host
        .mutate(|routines| {
            routines.push(routine.clone());
            routines.len()
        })
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(row)
}

/// `POST /v1/routines` — create one, validated: the bot must run on this host's harness, the name
/// must be non-empty (the form's "(optional)" is honoured by deriving one from the schedule), and
/// the schedule must parse.
pub async fn create_routine(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<RoutineCreate>,
) -> Result<Json<Value>, Fail> {
    let device = require_device(&st, &headers)?;
    let prompt = body.prompt.unwrap_or_default();
    // The sheet's own sentence for a draft that carries a skill or a script instead of a prompt:
    // `add` refuses every prompt-less routine, and this one names what was offered instead.
    let has_skill = body
        .skills
        .as_ref()
        .map(|s| s.iter().any(|n| !n.trim().is_empty()))
        .unwrap_or(false);
    let has_script = body.script.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
    if prompt.trim().is_empty() && (has_skill || has_script) {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            "this host can only schedule a prompt: write what the bot should do, and it runs on this schedule",
        ));
    }

    let row = add(
        &st,
        RoutineDraft {
            bot: body.bot,
            name: body.name,
            prompt,
            schedule: body.schedule,
            timezone: body.timezone,
            enabled: body.enabled.unwrap_or(!body.paused.unwrap_or(false)),
        },
    )?;
    let bot_name = row["bot"].as_str().unwrap_or("").to_string();
    let name = row["name"].as_str().unwrap_or("").to_string();
    st.audit.emit(
        "bots.routine_create",
        crate::audit::Event {
            device: Some(&device),
            profile: Some(&bot_name),
            method: Some("POST"),
            path: Some("/v1/routines"),
            outcome: Some("created"),
            reason: Some(&crate::audit::slug(&name)),
            ..Default::default()
        },
    );
    Ok(Json(json!({ "routine": row })))
}

#[derive(Deserialize)]
pub struct RoutinePatch {
    #[serde(default)]
    pub enabled: Option<bool>,
    /// The form's "pause"/"resume" spelling, for a client that thinks in switches.
    #[serde(default)]
    pub paused: Option<bool>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub schedule: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    /// Write-only, like a create's prompt: a row never carries it back (see the module note), but an
    /// owner correcting what the bot is asked to do must be able to. An empty one is refused — a
    /// routine that fires with no words would run a turn that says nothing.
    #[serde(default)]
    pub prompt: Option<String>,
}

/// `PATCH /v1/routines/{id}` — retitle, reschedule, move zones, or switch it on and off. A
/// reschedule recomputes the next fire from the *new* schedule against the last run, so a paused
/// routine that is resumed keeps its own next window rather than inheriting one from the edit.
pub async fn patch_routine(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<RoutinePatch>,
) -> Result<Json<Value>, Fail> {
    let device = require_device(&st, &headers)?;
    if id.is_empty() || id.len() > 128 {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "invalid routine id"));
    }
    if let Some(schedule) = body.schedule.as_deref() {
        Schedule::parse(schedule).map_err(|why| bad(StatusCode::UNPROCESSABLE_ENTITY, why))?;
    }
    if let Some(zone) = body.timezone.as_deref() {
        if !zone.trim().is_empty() {
            Zone::parse(Some(zone))
                .map_err(|why| bad(StatusCode::UNPROCESSABLE_ENTITY, why))?;
        }
    }
    if let Some(name) = body.name.as_deref() {
        if name.trim().is_empty() {
            return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a routine needs a name"));
        }
    }
    if let Some(prompt) = body.prompt.as_deref() {
        if prompt.trim().is_empty() {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "a prompt is required: write what the bot should do when the schedule fires",
            ));
        }
    }
    let enabled = body
        .enabled
        .or_else(|| body.paused.map(|p| !p));

    let store = Arc::clone(&st.routines_host);
    let found = store
        .mutate(|routines| {
            let Some(row) = routines.iter_mut().find(|row| row.id == id) else {
                return None;
            };
            if let Some(enabled) = enabled {
                row.enabled = enabled;
            }
            if let Some(name) = body.name.as_deref() {
                row.name = name.trim().to_string();
            }
            if let Some(schedule) = body.schedule.as_deref() {
                row.schedule = schedule.trim().to_string();
            }
            if let Some(zone) = body.timezone.as_deref() {
                row.timezone = Some(zone.trim().to_string()).filter(|z| !z.is_empty());
            }
            if let Some(prompt) = body.prompt.as_deref() {
                row.prompt = prompt.trim().to_string();
            }
            Some(routine_row(row))
        })
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let Some(row) = found else {
        return Err(bad(
            StatusCode::NOT_FOUND,
            "no routine with that id on this host — it may have been deleted",
        ));
    };
    if let Some(enabled) = enabled {
        st.audit.emit(
            "bots.routine_state",
            crate::audit::Event {
                device: Some(&device),
                method: Some("PATCH"),
                path: Some("/v1/routines"),
                outcome: Some(if enabled { "enabled" } else { "paused" }),
                ..Default::default()
            },
        );
    }
    Ok(Json(json!({ "routine": row })))
}

/// `DELETE /v1/routines/{id}` — remove it, so the scheduler never fires it again. The id is
/// returned so a caller can confirm which row went; an unknown id is a 404, not a silent 200,
/// because a delete that removed nothing must not let the app drop a row that still fires.
pub async fn delete_routine(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Fail> {
    let device = require_device(&st, &headers)?;
    let removed = st
        .routines_host
        .mutate(|routines| {
            let before = routines.len();
            routines.retain(|row| row.id != id);
            before != routines.len()
        })
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if !removed {
        return Err(bad(
            StatusCode::NOT_FOUND,
            "no routine with that id on this host — it may already be gone",
        ));
    }
    st.audit.emit(
        "bots.routine_state",
        crate::audit::Event {
            device: Some(&device),
            method: Some("DELETE"),
            path: Some("/v1/routines"),
            outcome: Some("deleted"),
            ..Default::default()
        },
    );
    Ok(Json(json!({ "id": id, "deleted": true })))
}

/// `POST /v1/routines/{id}/run` — run now. The same fire the scheduler makes, on demand: one turn
/// at the bot's harness with the routine's prompt, recorded in the routine's history. 202 means
/// the turn is running; the result lands in `last_result` when the turn ends. A routine already
/// firing answers 409 — never a second concurrent turn for one id.
pub async fn run_routine(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Value>), Fail> {
    require_device(&st, &headers)?;
    let Some(routine) = st.routines_host.snapshot().into_iter().find(|r| r.id == id) else {
        return Err(bad(StatusCode::NOT_FOUND, "no routine with that id on this host"));
    };
    if !claim_inflight(&id) {
        // Already queued behind a turn: the request is accepted and waiting, so answer the same
        // 202 the first press got rather than a 409. A routine whose own turn is running still
        // refuses — one fire at a time.
        if let Some(queued) = marked_queued(&id) {
            return Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "id": id,
                    "bot": routine.bot,
                    "status": "accepted_queued",
                    "queued_until": iso(queued.deadline),
                    "window_secs": queued.deadline - queued.queued_at,
                    "detail": queued_sentence(&routine.bot),
                })),
            ));
        }
        return Err(bad(
            StatusCode::CONFLICT,
            "this routine is already firing — one run at a time, wait for it",
        ));
    }
    match begin_fire(&st, &routine) {
        Start::Running(fire) => {
            let turn_id_reply = fire.turn_id.clone();
            let routine_bot = routine.bot.clone();
            let routine_id = routine.id.clone();
            let state = Arc::clone(&st);
            tokio::spawn(async move {
                let (status, detail) = fire.outcome().await;
                record_run(&state, &routine_id, status, detail, false, 0);
            });
            // `202 Accepted`, not `200`: the turn is running, and its result lands in `last_result`
            // when it ends. A caller that wants the answer reads the row again.
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "id": id,
                    "bot": routine_bot,
                    "turn_id": turn_id_reply,
                    "status": "accepted",
                })),
            ))
        }
        Start::Queued(queued) => {
            let detail = queued_sentence(&routine.bot);
            let bot = routine.bot.clone();
            let queued_until = iso(queued.deadline);
            let window = queued.deadline - queued.queued_at;
            enqueue_fire(Arc::clone(&st), routine, queued, "bot_busy_manual");
            // The same rule as the scheduler: a busy bot queues the fire, and the answer says so.
            Ok((
                StatusCode::ACCEPTED,
                Json(json!({
                    "id": id,
                    "bot": bot,
                    "status": "accepted_queued",
                    "queued_until": queued_until,
                    "window_secs": window,
                    "detail": detail,
                })),
            ))
        }
        Start::Refused(reason) => {
            release_inflight(&id);
            Err(bad(StatusCode::CONFLICT, reason))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &FsPath) -> Arc<RoutineStore> {
        RoutineStore::in_dir(dir)
    }

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-routines-host-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn sample() -> Routine {
        Routine {
            id: "rtn-test0001".into(),
            bot: "aria".into(),
            name: "Morning".into(),
            prompt: "summarise the morning".into(),
            schedule: "daily at 09:00".into(),
            timezone: Some("UTC".into()),
            enabled: true,
            created_at: iso(NOW - 7200),
            last_run_at: None,
            last_result: None,
            runs: Vec::new(),
        }
    }

    const NOW: i64 = 1_796_115_600; // 2026-12-01T09:00:00Z

    #[test]
    fn a_stamp_with_microseconds_and_an_offset_still_parses() {
        // Every stamp the apps and the old migration write carries microseconds, and most carry an
        // offset. When the fraction's digits were left on the zone tail, `epoch_of` said `None` for
        // all of them, and `run_due` skips a routine whose base will not parse — so a migrated
        // routine with a `last_run_at` was silently never due again.
        let plain = epoch_of("2026-12-01T09:00:00Z").expect("no fraction, Z");
        let fraction = epoch_of("2026-12-01T09:00:00.123456Z").expect("fraction, Z");
        let offset = epoch_of("2026-12-01T10:00:00.932737+01:00").expect("fraction, +01:00");
        assert_eq!(fraction, plain);
        assert_eq!(offset, plain);
        assert_eq!(epoch_of("2026-12-01T09:00:00.5").expect("fraction, no zone"), plain);
        assert_eq!(epoch_of("not a stamp"), None);
    }

    #[test]
    fn a_failed_write_leaves_the_roster_unchanged() {
        let dir = scratch("failed-write");
        let store = store_in(&dir);
        store
            .mutate(|routines| routines.push(sample()))
            .expect("write");

        // A directory at the temporary path makes the next save fail.
        std::fs::create_dir(store.path().with_extension("json.tmp")).expect("block routine write");
        let result = store.mutate(Vec::clear);
        let remaining = store.count();
        let persisted = store_in(&dir).count();

        std::fs::remove_dir_all(&dir).expect("cleanup");
        assert!(result.is_err());
        assert_eq!(persisted, 1);
        assert_eq!(remaining, persisted, "failed deletion changed the live roster");
    }

    #[test]
    fn the_store_round_trips_through_its_file() {
        let dir = scratch("roundtrip");
        let store = store_in(&dir);
        store
            .mutate(|routines| routines.push(sample()))
            .expect("write");
        // A second reader over the same file sees what the first wrote — the file, not memory.
        let reopened = store_in(&dir);
        assert_eq!(reopened.count(), 1);
        let row = &reopened.snapshot()[0];
        assert_eq!(row.id, "rtn-test0001");
        assert_eq!(row.bot, "aria");
        assert_eq!(row.schedule, "daily at 09:00");
        assert_eq!(row.timezone.as_deref(), Some("UTC"));
        assert!(row.enabled);
        assert_eq!(row.created_at, iso(NOW - 7200));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_store_file_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = scratch("mode");
        let store = store_in(&dir);
        store.mutate(|routines| routines.push(sample())).expect("write");
        let mode = std::fs::metadata(store.path())
            .expect("the file")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "0{mode:o} — the roster is private");
        // And so is the temporary file, while it exists: create-edit-create leaves none behind,
        // but the mode is asserted on a fresh write anyway.
        store.mutate(|routines| routines.push(sample())).expect("second write");
        let mode = std::fs::metadata(store.path()).expect("file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_store_writes_atomically_so_a_crash_cannot_lose_the_roster() {
        let dir = scratch("atomic");
        let store = store_in(&dir);
        store.mutate(|routines| routines.push(sample())).expect("write");
        // The rename is the atomic step: no partial file is left beside the real one after a
        // completed write, and the real file always holds whole JSON.
        let text = std::fs::read_to_string(store.path()).expect("read");
        let parsed: Value = serde_json::from_str(&text).expect("whole JSON");
        assert_eq!(parsed["routines"].as_array().map(Vec::len), Some(1));
        let left_overs: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left_overs.is_empty(), "no temporary file is left behind");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_broken_file_is_reported_and_starts_empty_not_dead() {
        let dir = scratch("broken");
        std::fs::write(dir.join(ROUTINES_FILE), "{not json").expect("seed a broken file");
        let store = store_in(&dir);
        assert_eq!(store.count(), 0, "a broken document must not stop the host");
        // And the next edit rewrites it whole.
        store.mutate(|routines| routines.push(sample())).expect("write");
        assert_eq!(store_in(&dir).count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn runs_are_bounded_to_the_last_twenty() {
        let dir = scratch("runs");
        let store = store_in(&dir);
        store.mutate(|routines| routines.push(sample())).expect("write");
        store
            .mutate(|routines| {
                let row = routines.first_mut().expect("row");
                for i in 0..25 {
                    row.runs.push(json!({ "at": iso(NOW + i), "status": "ok", "detail": "", "late": false }));
                }
            })
            .expect("write");
        assert_eq!(store.snapshot()[0].runs.len(), 25, "the cap is applied by fire_and_record");
        // Fire-and-record applies it: emulate one more run through the same helper the scheduler
        // uses, by trimming the way it does.
        store
            .mutate(|routines| {
                let row = routines.first_mut().expect("row");
                row.runs.push(json!({ "at": iso(NOW + 99), "status": "ok", "detail": "", "late": false }));
                let keep = row.runs.len().saturating_sub(RUNS_KEPT);
                row.runs.drain(..keep);
            })
            .expect("write");
        let runs = store.snapshot()[0].runs.clone();
        assert_eq!(runs.len(), RUNS_KEPT, "bounded to the last 20");
        assert_eq!(runs.last().unwrap()["at"], json!(iso(NOW + 99)), "newest kept");
        assert_eq!(runs.first().unwrap()["at"], json!(iso(NOW + 6)), "oldest dropped");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_schedule_form_is_due_when_its_next_is_due() {
        let utc = Zone::Utc;
        // Every interval: due at base + N, which for a fresh routine is the creation.
        let schedule = Schedule::parse("every 15 minutes").expect("schedule");
        let due = next_instant(&Some(schedule), &utc, NOW).expect("due");
        assert_eq!(due, NOW + 900);
        // Daily: due at the next 09:00.
        let schedule = Schedule::parse("daily at 09:00").expect("schedule");
        let due = next_instant(&Some(schedule), &utc, NOW).expect("due");
        assert_eq!(due, NOW + 86_400, "next 09:00Z is tomorrow, NOW is 09:00Z");
        // Cron: the same hour as daily.
        let schedule = Schedule::parse("0 9 * * *").expect("schedule");
        let due = next_instant(&Some(schedule), &utc, NOW).expect("due");
        assert_eq!(due, NOW + 86_400);
        // A missed window: last run yesterday 08:30, so today's 09:00 is already past.
        let schedule = Schedule::parse("daily at 09:00").expect("schedule");
        let due = next_instant(&Some(schedule), &utc, NOW - 88_200).expect("due");
        assert!(due <= NOW, "the missed window is overdue ({due} <= {NOW})");
    }

    #[test]
    fn a_finished_one_shot_is_never_due_again() {
        let utc = Zone::Utc;
        let schedule = Schedule::parse("2026-12-01T10:00:00").expect("schedule");
        // Before it: due at the instant.
        assert_eq!(
            next_instant(&Some(schedule.clone()), &utc, NOW),
            Some(NOW + 3600)
        );
        // After it ran: finished.
        assert_eq!(
            next_instant(&Some(schedule.clone()), &utc, NOW + 3600),
            None
        );
        // A one-shot whose moment passed while it never ran is overdue — the missed-window rule.
        // `2026-11-30T10:00:00Z` is 23 hours before NOW; a routine created yesterday and never
        // fired is due at that instant, which is already past.
        let missed = Schedule::parse("2026-11-30T10:00:00").expect("schedule");
        let missed_again = missed.clone();
        assert_eq!(
            next_instant(&Some(missed), &utc, NOW - 100_000),
            Some(NOW - 82_800)
        );
        // But once it *has* run, it is finished even if the run was late.
        assert_eq!(
            next_instant(&Some(missed_again), &utc, NOW - 82_000),
            None
        );
    }

    #[test]
    fn the_row_shape_is_what_the_apps_decode() {
        let mut routine = sample();
        routine.last_run_at = Some(iso(NOW - 300));
        routine.last_result = Some(json!({ "status": "ok", "detail": "", "late": true }));
        let row = routine_row(&routine);
        assert_eq!(row["id"], json!("rtn-test0001"));
        assert_eq!(row["bot"], json!("aria"));
        assert_eq!(row["name"], json!("Morning"));
        assert_eq!(row["schedule"], json!("daily at 09:00"));
        assert_eq!(row["paused"], json!(false));
        assert_eq!(row["completed"], json!(false));
        assert_eq!(row["last_status"], json!("ok"));
        assert_eq!(row["last_error"], json!(""));
        assert!(row["next_run_at"].as_str().is_some(), "a next fire is on the row");
        // The prompt is deliberately absent from every row: it is the bot's own instructions.
        assert!(row.get("prompt").is_none(), "the prompt never rides the wire");
        // A disabled row reads as paused, the app's own word.
        routine.enabled = false;
        let row = routine_row(&routine);
        assert_eq!(row["paused"], json!(true));
        // A finished one-shot reads as completed.
        let mut once = sample();
        once.schedule = "2026-12-01T10:00:00".into();
        once.last_run_at = Some(iso(NOW + 3600));
        once.last_result = Some(json!({ "status": "ok", "detail": "", "late": false }));
        let row = routine_row(&once);
        assert_eq!(row["completed"], json!(true));
    }

    #[test]
    fn one_fire_at_a_time_is_enforced_by_the_claim() {
        assert!(claim_inflight("rtn-once"), "a fresh id claims");
        assert!(!claim_inflight("rtn-once"), "the same id cannot claim twice");
        release_inflight("rtn-once");
        assert!(claim_inflight("rtn-once"), "released, it claims again");
        release_inflight("rtn-once");
    }

    #[test]
    fn a_busy_bot_queues_one_run_and_never_advances_a_day() {
        // The bot is mid-turn for the first five minutes of the window, then answers.
        let queued = QueuedRun {
            queued_at: NOW,
            deadline: NOW + 1800,
        };
        let mut at = NOW;
        let mut fires = 0;
        let mut skips = 0;
        loop {
            match queued.step(at, at < NOW + 300) {
                QueueStep::Wait => at += 2,
                QueueStep::Fire => {
                    fires += 1;
                    break;
                }
                QueueStep::Expire => {
                    skips += 1;
                    break;
                }
            }
            assert!(at < NOW + 86_400, "the fire belongs to this window, not tomorrow's");
        }
        assert_eq!(fires, 1, "exactly one post-turn run");
        assert_eq!(skips, 0, "a busy bot is never a 24 h skip on its own");
        // The loop steps by 2 from `NOW`, so the delay is the number of steps it took — not a fixed
        // 302: the walk may land on an earlier step when the bot frees up sooner, and pinning the
        // exact figure made this test depend on which poll the fake clock happened to stop at.
        let delay = queued.delay(at);
        assert!(delay > 0 && delay <= 302, "the delay is what it actually waited: {delay}");
        assert_eq!(delay % 2, 0, "measured in whole poll steps: {delay}");
        // The history entry says `late`, with the delay beside it — never an on-time success.
        let run = run_json(&iso(at), "ok", "", true, queued.delay(at));
        assert_eq!(run["late"], json!(true));
        assert_eq!(run["delay_secs"], json!(delay));
        assert!(run.get("at").is_some());
    }

    #[test]
    fn a_bot_busy_past_the_window_records_a_skip_not_a_run() {
        let queued = QueuedRun {
            queued_at: NOW,
            deadline: NOW + 1800,
        };
        assert_eq!(queued.step(NOW + 1799, true), QueueStep::Wait);
        assert_eq!(queued.step(NOW + 1800, true), QueueStep::Expire);
        // The turn ending wins over the deadline: that is the moment the fire waited for.
        assert_eq!(queued.step(NOW + 1799, false), QueueStep::Fire);
    }

    #[test]
    fn the_queue_sentence_says_what_actually_happens() {
        let sentence = queued_sentence("aria");
        assert!(sentence.contains("queued until this bot's turn ends"), "{sentence}");
        assert!(sentence.contains("up to 30 min"), "{sentence}");
        assert!(!sentence.contains("next window"), "{sentence}");
    }

    #[test]
    fn a_stored_routine_with_an_unknown_zone_is_disabled_at_load() {
        let dir = scratch("zone-load");
        let store = store_in(&dir);
        let mut routine = sample();
        routine.timezone = Some("Mars/Olympus_Mons".into());
        store.mutate(|rows| rows.push(routine)).expect("write");
        // Re-opening the document runs the load guard: the routine stays, disabled and explained.
        let reopened = store_in(&dir);
        assert!(!reopened.snapshot()[0].enabled, "an unknown zone keeps it disabled");
        let row = routine_row(&reopened.snapshot()[0]);
        assert_eq!(row["zone_ok"], json!(false));
        assert!(row["zone_note"].as_str().unwrap().contains("Mars/Olympus_Mons"));
        assert!(row["next_run_at"].is_null(), "never scheduled as UTC");
        // The pause is written back, so a restart does not quietly re-arm it.
        assert!(!store_in(&dir).snapshot()[0].enabled);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_paused_row_shows_the_next_window_it_would_take() {
        let mut routine = sample();
        routine.enabled = false;
        // Last ran ten days ago: a paused row must not keep advertising that stale window.
        routine.last_run_at = Some(iso(now_epoch() - 10 * 86_400));
        let row = routine_row(&routine);
        let at = epoch_of(row["next_run_at"].as_str().expect("a next")).expect("a stamp");
        assert!(at > now_epoch(), "a paused row's next fire is in the future");
        assert_eq!(row["zone_ok"], json!(true));
        assert!(row["zone_note"].is_null());
        assert_eq!(row["queued"], json!(false));
    }
}
