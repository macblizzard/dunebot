//! Provider usage: how much of the provider's allowance each harness has left.
//!
//! The numbers are the *provider's*, not this host's, so they are read where the credentials are —
//! here, and never on the phone or the Mac.
//!
//! * **codex** writes a `rate_limits` snapshot into every session rollout after a turn: the
//!   rolling five-hour window and the weekly one, each with `used_percent`, `window_minutes` and a
//!   reset time. The newest snapshot on disk answers without a network call, without a secret and
//!   without a subprocess — so a host that has used codex at all can answer.
//! * **opencode** answers its own account usage on `GET /api/experimental/usage/limits`, served by
//!   the `opencode serve` it can start. That server needs a password (`Basic opencode:<password>`),
//!   so one is started for the question, asked, and stopped. A host whose opencode is not signed in
//!   to a plan answers `data: null`: that is reported as *no limits here*, not as a fault.
//!
//! Both sources are third-party shapes, so both parsers are tolerant by construction: any spelling
//! of the fields (`used_percent`/`usedPercent`, `resets_at`/`resetsAt`/`resets_in_seconds`) is
//! accepted, a provider that cannot answer is a row with a sentence, and a provider this host does
//! not run is simply absent. Nothing here guesses a number.
//!
//! `GET /v1/providers/usage` → `{"checked_at": …, "providers": [ … ]}` where a provider is
//! `{"id", "label", "state": "available"|"unavailable", "note", "observed_at", "windows": [ … ]}`
//! and a window is `{"kind", "label", "used_percent", "remaining_percent", "window_minutes",
//! "resets_at"}`. `resets_at` and `observed_at` are epoch seconds, and are null when the provider
//! did not say.

use crate::routes::{require_device, AppState};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Fail = (StatusCode, Json<Value>);

/// How much of a rollout is read for its newest snapshot. The snapshots sit at the end of the file
/// (one per turn), so the tail is enough and a multi-megabyte transcript is never loaded whole.
const SNAPSHOT_TAIL: u64 = 512 * 1024;

/// How long the opencode answer is reused. Starting its server costs a second or two, and a pane
/// opened twice in a minute must not pay that twice.
const OPENCODE_CACHE: Duration = Duration::from_secs(60);

/// The longest one opencode server is given to open its listener, and to answer afterwards.
const OPENCODE_TIMEOUT: Duration = Duration::from_secs(8);

// ---------------------------------------------------------------------------------------------
// The route
// ---------------------------------------------------------------------------------------------

/// `GET /v1/providers/usage` — what each provider this host runs has left, or why it cannot say.
pub async fn provider_usage(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let home = st.home.clone();
    let codex = codex_row(&home);
    let opencode = opencode_row(&home).await;
    Ok(Json(json!({
        "checked_at": now_secs(),
        "providers": [codex, opencode],
    })))
}

// ---------------------------------------------------------------------------------------------
// Shared shapes
// ---------------------------------------------------------------------------------------------

fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// One provider row, with its windows in the order a person asks for them (shortest first).
fn provider_row(id: &str, label: &str, windows: Vec<Value>, observed_at: Option<f64>, note: Option<String>) -> Value {
    let state = if note.is_some() { "unavailable" } else { "available" };
    let mut windows = windows;
    windows.sort_by(|a, b| {
        let minutes = |value: &Value| value.get("window_minutes").and_then(Value::as_f64).unwrap_or(f64::MAX);
        minutes(a).partial_cmp(&minutes(b)).unwrap_or(std::cmp::Ordering::Equal)
    });
    json!({
        "id": id,
        "label": label,
        "state": state,
        "note": note,
        "observed_at": observed_at,
        "windows": windows,
    })
}

/// A number under any of `keys`, as f64. Providers spell their JSON both ways depending on version.
fn number(value: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(found) = value.get(*key) {
            if let Some(number) = found.as_f64() {
                return Some(number);
            }
            if let Some(text) = found.as_str() {
                if let Ok(parsed) = text.trim().parse::<f64>() {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

/// A name for a window, from its length in minutes. The two providers we know name their windows
/// in hours, days and weeks; an unknown length is still described honestly.
fn window_label(minutes: Option<f64>) -> String {
    let Some(minutes) = minutes.filter(|m| *m > 0.0) else {
        return "Allowance".to_string();
    };
    if minutes >= 10_000.0 {
        return "Week".to_string();
    }
    if (minutes - 300.0).abs() < 1.0 {
        return "5 hours".to_string();
    }
    if minutes >= 1_440.0 {
        let days = (minutes / 1_440.0).round() as i64;
        return if days == 1 { "Day".to_string() } else { format!("{days} days") };
    }
    let hours = (minutes / 60.0).round() as i64;
    if hours <= 1 {
        return format!("{} minutes", minutes.round() as i64);
    }
    format!("{hours} hours")
}

/// The window's kind, which is what the app groups and words. Short rolling windows are `rolling5h`,
/// a week is `weekly`, a day is `daily`, a month is `monthly`; anything else keeps its length.
fn window_kind(minutes: Option<f64>, fallback: &str) -> String {
    match minutes {
        Some(m) if (m - 300.0).abs() < 1.0 => "rolling5h".to_string(),
        Some(m) if (m - 1_440.0).abs() < 1.0 => "daily".to_string(),
        Some(m) if (m - 10_080.0).abs() < 1.0 => "weekly".to_string(),
        Some(m) if (m - 43_200.0).abs() < 120.0 => "monthly".to_string(),
        _ => fallback.to_string(),
    }
}

/// One window as the app reads it. `used` is clamped because a provider that reports 103% used
/// would otherwise draw a negative remaining figure.
fn window_value(
    kind: &str,
    label: Option<String>,
    used_percent: Option<f64>,
    window_minutes: Option<f64>,
    resets_at: Option<f64>,
) -> Value {
    let used = used_percent.map(|percent| percent.clamp(0.0, 100.0));
    json!({
        "kind": window_kind(window_minutes, kind),
        "label": label.unwrap_or_else(|| window_label(window_minutes)),
        "used_percent": used,
        "remaining_percent": used.map(|percent| (100.0 - percent).clamp(0.0, 100.0)),
        "window_minutes": window_minutes,
        "resets_at": resets_at,
    })
}

/// `resets_at` as epoch seconds, from whichever field the provider used.
///
/// A provider may send a time (`resets_at`, seconds or milliseconds) or a countdown
/// (`resets_in_seconds`). Both are normalised here so the app draws one clock.
fn reset_at(value: &Value, now: f64) -> Option<f64> {
    if let Some(at) = number(value, &["resets_at", "resetsAt", "reset_at", "resetAt"]) {
        // Epoch milliseconds are unambiguous at this scale: no host clock in 2026 is at 1e9 seconds
        // and no sensible provider sends 1e12 seconds.
        return Some(if at > 1e12 { at / 1000.0 } else { at });
    }
    number(
        value,
        &["resets_in_seconds", "resetsInSeconds", "reset_in_seconds", "resets_in"],
    )
    .filter(|seconds| *seconds >= 0.0)
    .map(|seconds| now + seconds)
}

// ---------------------------------------------------------------------------------------------
// Codex: the snapshot its own rollouts carry
// ---------------------------------------------------------------------------------------------

/// The codex row: the newest `rate_limits` snapshot on disk, or a sentence saying there is none.
fn codex_row(home: &Path) -> Value {
    match newest_codex_snapshot(home) {
        Some((windows, observed_at)) if !windows.is_empty() => {
            provider_row("codex", "Codex", windows, Some(observed_at), None)
        }
        Some(_) => provider_row(
            "codex",
            "Codex",
            Vec::new(),
            None,
            Some("codex's newest session carries no rate limits".to_string()),
        ),
        None => provider_row(
            "codex",
            "Codex",
            Vec::new(),
            None,
            Some("no codex session on this host yet — the allowances appear after its first turn".to_string()),
        ),
    }
}

/// Walk `<home>/.codex/sessions` for the newest rollout file. Depth is bounded and a file that
/// cannot be read is skipped: an unreadable session is not an error to report, it is a file to
/// ignore on the way to a readable one.
fn newest_codex_snapshot(home: &Path) -> Option<(Vec<Value>, f64)> {
    let sessions = home.join(".codex").join("sessions");
    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    collect_rollouts(&sessions, 0, &mut candidates);
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    for (modified, path) in candidates.into_iter().take(8) {
        if let Some(windows) = windows_from_rollout(&path).filter(|w| !w.is_empty()) {
            let observed = modified
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            return Some((windows, observed));
        }
    }
    None
}

fn collect_rollouts(directory: &Path, depth: usize, out: &mut Vec<(SystemTime, PathBuf)>) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            collect_rollouts(&path, depth + 1, out);
        } else if kind.is_file()
            && path.extension().and_then(|ext| ext.to_str()).map(|ext| ext.eq_ignore_ascii_case("jsonl")).unwrap_or(false)
        {
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    out.push((modified, path));
                }
            }
        }
    }
}

/// The `rate_limits` object in the last snapshot of one rollout, as windows.
fn windows_from_rollout(path: &Path) -> Option<Vec<Value>> {
    let text = read_tail(path, SNAPSHOT_TAIL)?;
    let now = now_secs();
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() || !line.contains("rate_limits") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else { continue };
        if let Some(limits) = find_key(&value, "rate_limits") {
            let windows = codex_windows(limits, now);
            if !windows.is_empty() {
                return Some(windows);
            }
        }
    }
    None
}

/// The last `bytes` of a file, decoded lossily. A snapshot line is far shorter than this, and the
/// first line may be cut — the walk skips unparsable lines.
fn read_tail(path: &Path, bytes: u64) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let start = length.saturating_sub(bytes);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buffer = Vec::with_capacity((length - start) as usize);
    file.read_to_end(&mut buffer).ok()?;
    Some(String::from_utf8_lossy(&buffer).into_owned())
}

/// Depth-first search for `key` in a JSON value.
fn find_key<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) => {
            if let Some(found) = map.get(key) {
                return Some(found);
            }
            map.values().find_map(|inner| find_key(inner, key))
        }
        Value::Array(items) => items.iter().find_map(|inner| find_key(inner, key)),
        _ => None,
    }
}

/// The windows inside a codex `rate_limits` object: `primary` and `secondary`, named by length.
fn codex_windows(limits: &Value, now: f64) -> Vec<Value> {
    let mut windows = Vec::new();
    for (fallback, key) in [("primary", "primary"), ("secondary", "secondary")] {
        let Some(window) = limits.get(key) else { continue };
        let used = number(window, &["used_percent", "usedPercent"]);
        let minutes = number(window, &["window_minutes", "windowDurationMins", "window_minutes_total"]);
        let resets = reset_at(window, now);
        windows.push(window_value(fallback, None, used, minutes, resets));
    }
    // A provider that names its windows by id instead of primary/secondary (codex has begun to) is
    // still read: every object with a percentage is a window.
    if windows.is_empty() {
        if let Value::Object(map) = limits {
            for (name, window) in map {
                let used = number(window, &["used_percent", "usedPercent"]);
                if used.is_none() {
                    continue;
                }
                let minutes = number(window, &["window_minutes", "windowDurationMins"]);
                windows.push(window_value(name, None, used, minutes, reset_at(window, now)));
            }
        }
    }
    windows
}

// ---------------------------------------------------------------------------------------------
// opencode: its own usage route
// ---------------------------------------------------------------------------------------------

/// The opencode row, read from the server it can start for the question.
async fn opencode_row(home: &Path) -> Value {
    match opencode_limits(home).await {
        Ok(Some((windows, observed_at))) => {
            provider_row("opencode", "opencode", windows, Some(observed_at), None)
        }
        Ok(None) => provider_row(
            "opencode",
            "opencode",
            Vec::new(),
            None,
            Some("this host's opencode reports no usage limits — it is not signed in to a plan that has them".to_string()),
        ),
        Err(why) => provider_row("opencode", "opencode", Vec::new(), None, Some(why)),
    }
}

static OPENCODE_ANSWER: std::sync::OnceLock<std::sync::Mutex<Option<(f64, Option<(Vec<Value>, f64)>, Option<String>)>>> =
    std::sync::OnceLock::new();

fn opencode_cache() -> &'static std::sync::Mutex<Option<(f64, Option<(Vec<Value>, f64)>, Option<String>)>> {
    OPENCODE_ANSWER.get_or_init(|| std::sync::Mutex::new(None))
}

/// The cached answer while it is younger than [`OPENCODE_CACHE`], else a fresh one.
async fn opencode_limits(home: &Path) -> Result<Option<(Vec<Value>, f64)>, String> {
    let now = now_secs();
    if let Ok(guard) = opencode_cache().lock() {
        if let Some((at, answer, error)) = guard.as_ref() {
            if now - at < OPENCODE_CACHE.as_secs_f64() {
                return match (answer, error) {
                    (Some(value), _) => Ok(Some(value.clone())),
                    (None, Some(why)) => Err(why.clone()),
                    (None, None) => Ok(None),
                };
            }
        }
    }
    let answer = ask_opencode(home).await;
    if let Ok(mut guard) = opencode_cache().lock() {
        *guard = Some(match &answer {
            Ok(value) => (now, value.clone(), None),
            Err(why) => (now, None, Some(why.clone())),
        });
    }
    answer
}

/// Start `opencode serve`, read its port and password, ask for the limits, stop it.
///
/// The server prints `server listening on http://127.0.0.1:<port>` and `server password <secret>` on
/// stdout. The password is used once, in a `Basic` header, and never printed or kept.
async fn ask_opencode(home: &Path) -> Result<Option<(Vec<Value>, f64)>, String> {
    let binary = ["/usr/local/bin/opencode", "/opt/homebrew/bin/opencode"]
        .into_iter()
        .find(|path| Path::new(path).exists())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|dir| dir.join("opencode"))
                    .find(|path| path.exists())
            })
        })
        .ok_or_else(|| "opencode is not installed on this host".to_string())?;

    let mut child = tokio::process::Command::new(&binary)
        .arg("serve")
        .arg("--port")
        .arg("0")
        .arg("--print-logs")
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join(".local").join("share"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("opencode could not be started ({error})"))?;

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        return Err("opencode started without an answer channel".to_string());
    };
    use tokio::io::AsyncBufReadExt;
    let mut lines = tokio::io::BufReader::new(stdout).lines();

    let mut port: Option<u16> = None;
    let mut password: Option<String> = None;
    let deadline = tokio::time::Instant::now() + OPENCODE_TIMEOUT;
    while port.is_none() || password.is_none() {
        let line = tokio::time::timeout_at(deadline, lines.next_line()).await;
        match line {
            Ok(Ok(Some(text))) => {
                if port.is_none() {
                    if let Some(at) = text.find("http://127.0.0.1:") {
                        let rest = &text[at + "http://127.0.0.1:".len()..];
                        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                        port = digits.parse::<u16>().ok();
                    }
                }
                if password.is_none() {
                    if let Some(rest) = text.split("server password ").nth(1) {
                        password = Some(rest.trim().to_string());
                    }
                }
            }
            _ => break,
        }
    }
    let (Some(port), Some(password)) = (port, password) else {
        let _ = child.kill().await;
        return Err("opencode's server did not come up in time".to_string());
    };

    let body = fetch_opencode_limits(port, &password).await;
    let _ = child.kill().await;
    let body = body?;
    let windows = opencode_windows_from_body(&body);
    match windows {
        Some(windows) if !windows.is_empty() => Ok(Some((windows, now_secs()))),
        Some(_) => Ok(None),
        None => Ok(None),
    }
}

/// One authenticated GET against the opencode server's usage route.
async fn fetch_opencode_limits(port: u16, password: &str) -> Result<Value, String> {
    use base64::Engine as _;
    let token = base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"));
    let client = reqwest::Client::new();
    let response = client
        .get(format!("http://127.0.0.1:{port}/api/experimental/usage/limits"))
        .header(reqwest::header::AUTHORIZATION, format!("Basic {token}"))
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .map_err(|error| format!("opencode's usage route did not answer ({error})"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("opencode's usage answer could not be read ({error})"))?;
    if !status.is_success() {
        return Err(format!("opencode's usage route answered {}", status.as_u16()));
    }
    serde_json::from_str::<Value>(&text)
        .map_err(|_| "opencode's usage answer was not JSON".to_string())
}

/// The windows inside one opencode usage answer: `{"data": {…}}` or a bare object, with a `budgets`
/// list whose entries are `{used, limit|shared, resetsAt, …}` in whichever spelling that build uses.
fn opencode_windows_from_body(body: &Value) -> Option<Vec<Value>> {
    let data = body.get("data").filter(|value| !value.is_null()).unwrap_or(body);
    let budgets = data
        .get("budgets")
        .or_else(|| data.get("limits"))
        .and_then(Value::as_array)?;
    let now = now_secs();
    let mut windows = Vec::new();
    for budget in budgets {
        let used = number(budget, &["used_percent", "usedPercent", "percent", "usedPercentOfLimit"]);
        let limit = number(budget, &["limit", "total", "shared", "allowance"]);
        let spent = number(budget, &["used", "spent", "consumed"]);
        let percent = used.or_else(|| match (spent, limit) {
            (Some(spent), Some(limit)) if limit > 0.0 => Some(spent / limit * 100.0),
            _ => None,
        });
        let Some(percent) = percent else { continue };
        let minutes = number(budget, &["window_minutes", "windowMinutes", "period_minutes"])
            .or_else(|| {
                number(budget, &["window_days", "windowDays"]).map(|days| days * 1_440.0)
            });
        let kind = budget
            .get("kind")
            .or_else(|| budget.get("window"))
            .or_else(|| budget.get("period"))
            .and_then(Value::as_str)
            .unwrap_or("allowance");
        let kind = match kind {
            "day" | "daily" => "daily",
            "week" | "weekly" => "weekly",
            "month" | "monthly" => "monthly",
            other => other,
        };
        let label = budget
            .get("label")
            .or_else(|| budget.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        windows.push(window_value(kind, label, Some(percent), minutes, reset_at(budget, now)));
    }
    Some(windows)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(primary: Value, secondary: Value) -> Value {
        json!({
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "rate_limits": {"primary": primary, "secondary": secondary}
            }
        })
    }

    #[test]
    fn the_five_hour_and_the_weekly_window_are_named_from_their_length() {
        let limits = json!({
            "primary": {"used_percent": 41.5, "window_minutes": 300, "resets_at": 1_796_000_000},
            "secondary": {"used_percent": 12.0, "window_minutes": 10080, "resets_at": 1_796_500_000}
        });
        let windows = codex_windows(&limits, 1_795_000_000.0);
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0]["kind"], json!("rolling5h"));
        assert_eq!(windows[0]["label"], json!("5 hours"));
        assert_eq!(windows[0]["remaining_percent"], json!(58.5));
        assert_eq!(windows[1]["kind"], json!("weekly"));
        assert_eq!(windows[1]["label"], json!("Week"));
        assert_eq!(windows[1]["used_percent"], json!(12.0));
    }

    #[test]
    fn camel_case_and_a_countdown_are_read_the_same_way() {
        // Newer codex builds spell the same two fields in camelCase and count down instead of
        // stamping a time; both must draw the same window.
        let limits = json!({
            "primary": {"usedPercent": 20.0, "windowDurationMins": 300, "resetsInSeconds": 600},
            "secondary": {"usedPercent": 5.0, "windowDurationMins": 10080, "resetsInSeconds": 3600}
        });
        let windows = codex_windows(&limits, 100.0);
        assert_eq!(windows[0]["remaining_percent"], json!(80.0));
        assert_eq!(windows[0]["resets_at"], json!(700.0));
        assert_eq!(windows[1]["kind"], json!("weekly"));
    }

    #[test]
    fn the_newest_rate_limits_line_wins_and_a_cut_line_is_skipped() {
        let dir = std::env::temp_dir().join(format!("dune-usage-{}", std::process::id()));
        let sessions = dir.join(".codex").join("sessions").join("2026").join("12");
        std::fs::create_dir_all(&sessions).unwrap();
        let rollout = sessions.join("rollout.jsonl");
        let lines = [
            json!({"type": "event_msg", "payload": {"rate_limits": {"primary": {"used_percent": 90.0, "window_minutes": 300}}}}).to_string(),
            json!({"type": "event_msg", "payload": {"rate_limits": {"primary": {"used_percent": 10.0, "window_minutes": 300}}}}).to_string(),
        ];
        // The first line is cut on purpose: the tail reader must not trust it.
        std::fs::write(&rollout, format!("{}{}\n{}", "x".repeat(40), lines[0], lines[1])).unwrap();
        let windows = windows_from_rollout(&rollout).expect("a snapshot is in the file");
        assert_eq!(windows[0]["used_percent"], json!(10.0), "the last snapshot is the newest");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_host_with_no_codex_session_says_so_instead_of_guessing() {
        let dir = std::env::temp_dir().join(format!("dune-usage-empty-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".codex")).unwrap();
        let row = codex_row(&dir);
        assert_eq!(row["state"], json!("unavailable"));
        assert!(row["windows"].as_array().unwrap().is_empty());
        assert!(row["note"].as_str().unwrap().contains("no codex session"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn opencode_budgets_become_daily_weekly_and_monthly_windows() {
        let body = json!({
            "location": {"directory": "/"},
            "data": {
                "workspace": {"id": "w", "name": "work"},
                "budgets": [
                    {"kind": "monthly", "used": 30.0, "limit": 100.0, "resetsAt": 1_796_000_000},
                    {"kind": "daily", "used": 4.0, "limit": 20.0},
                    {"kind": "weekly", "used_percent": 55.0}
                ]
            }
        });
        let mut windows = opencode_windows_from_body(&body).expect("budgets");
        windows.sort_by(|a, b| {
            let minutes = |value: &Value| value.get("window_minutes").and_then(Value::as_f64).unwrap_or(f64::MAX);
            minutes(a).partial_cmp(&minutes(b)).unwrap()
        });
        assert_eq!(windows.len(), 3);
        assert_eq!(windows.iter().filter(|w| w["kind"] == json!("daily")).count(), 1);
        assert_eq!(windows.iter().filter(|w| w["kind"] == json!("weekly")).count(), 1);
        assert_eq!(windows.iter().filter(|w| w["kind"] == json!("monthly")).count(), 1);
        let monthly = windows.iter().find(|w| w["kind"] == json!("monthly")).unwrap();
        assert_eq!(monthly["remaining_percent"], json!(70.0), "30 of 100 used is 70 left");
    }

    #[test]
    fn an_opencode_answer_with_no_limits_is_not_a_fault() {
        let body = json!({"location": {"directory": "/"}, "data": null});
        assert!(opencode_windows_from_body(&body).is_none());
        let empty = json!({"data": {"budgets": []}});
        assert_eq!(opencode_windows_from_body(&empty).map(|w| w.len()), Some(0));
    }
}
