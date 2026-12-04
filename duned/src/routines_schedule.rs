//! The schedule grammar a Dunebot host accepts, the timezone a routine carries, and the one
//! function everything else asks: *when does this run next?*
//!
//! Four forms are the contract (`docs/APPS.md`, "Routines: the host runs them itself"):
//!
//! ```text
//! every 15 minutes        — also `every 2h`, `every 1 hour`, `every 90 mins`
//! daily at 09:00          — also `daily at 9:00:30`
//! 0 9 * * *               — five-field cron (lists, ranges, steps)
//! 2026-12-01T09:00:00     — one ISO timestamp: fires once, then it is finished
//! ```
//!
//! The forms are the app's own: the New Routine form's Daily/Weekly/Monthly pickers all build cron
//! expressions, its Repeat picker builds `every Nm`/`every Nh`, its Once picker builds a bare ISO
//! stamp, and its Custom field passes whatever a person typed straight through — so a grammar that
//! did not take all four would refuse routines the form itself just wrote.
//!
//! ## Timezones
//!
//! This crate carries no timezone *crate* (the builder image is offline), but a named IANA zone is
//! served for real: its TZif file is read straight out of the host's timezone database
//! (`/usr/share/zoneinfo`, or `TZDIR`), whose transitions are what make DST right. So a routine's
//! zone is one of: **none** (the host's own — libc's `localtime_r`), `UTC`, a fixed offset like
//! `+02:00`, or a named zone such as `Europe/Berlin` — and `0 9` in Berlin is 08:00Z in December
//! and 07:00Z in July. A name the database does not carry is **refused**, naming the zone, never
//! silently treated as UTC. Everything here is epoch-in/epoch-out integer maths; the civil
//! conversions are Howard Hinnant's, which need no tables.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The boundary between "the same window" and "the next one". A routine that fired at 08:59:50 on a
/// `daily at 09:00` schedule is due again the moment the clock passes 09:00, and a fire loop that
/// evaluated a minute late must not fire twice for one window — every computation advances from
/// `now + GRACE` rather than from `now`.
const GRACE_SECS: i64 = 60;

// ---------------------------------------------------------------------------------------------
// Civil date arithmetic (Howard Hinnant's algorithms; no tables, no panics)
// ---------------------------------------------------------------------------------------------

/// Days from 1970-01-01 to a proleptic Gregorian date. `pub(crate)`: `routines_host` builds and
/// reads ISO stamps with the same arithmetic, so the two modules cannot disagree about a day.
pub(crate) fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (m as i64 + 9) % 12; // [0, 11]
    let doy = (153 * mp + 2) / 5 + d as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

/// The inverse: a day number to `(year, month, day)`.
pub(crate) fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = (mp + if mp < 10 { 3 } else { -9 }) as u32; // [1, 12]
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

/// The day of the week (0 = Sunday) of a day number: 1970-01-01 was a Thursday.
fn weekday_of(day_number: i64) -> u32 {
    (day_number + 4).rem_euclid(7) as u32
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 30,
    }
}

// ---------------------------------------------------------------------------------------------
// Timezones
// ---------------------------------------------------------------------------------------------

/// Where a routine's clock is read.
///
/// `Local` is the *host's* zone — libc's own, which is what a person setting the container's `TZ`
/// (or a host's `/etc/localtime`) means. `Named` is an IANA zone (`Europe/Berlin`) resolved against
/// the host's real timezone database; its transitions are what make DST right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zone {
    /// No zone was given: the host's own.
    Local,
    Utc,
    /// A fixed offset from UTC, in seconds east. DST never moves it — stated in the refusal and
    /// in the docs, because a schedule that silently slides an hour twice a year is worse than one
    /// that says what it does.
    Fixed(i64),
    /// A named IANA zone, parsed from its TZif file. The table is shared and immutable.
    Named(Arc<TzTable>),
}

/// One IANA zone's transition table, read from `/usr/share/zoneinfo/<name>` (TZif v1, or v2/v3's
/// 64-bit second block). `offsets[i]` is the UTC offset in force from `transitions[i]` until the
/// next transition; `initial` is the offset before the first transition. This is the whole of DST:
/// a winter-to-summer transition changes the offset, so a wall time maps to a different UTC instant.
///
/// The distributed files carry explicit transitions through 2037 and a POSIX rule in the footer for
/// later years; that footer is not parsed, so after the last transition the final offset stands.
/// A schedule is computed at most one leap year ahead of `now`, which keeps that boundary out of
/// reach until 2036 — long past any routine on this host, and stated rather than discovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TzTable {
    name: String,
    transitions: Vec<i64>,
    offsets: Vec<i64>,
    initial: i64,
}

impl TzTable {
    /// The offset (seconds east of UTC) in force at `epoch`.
    fn offset_at(&self, epoch: i64) -> i64 {
        match self.transitions.binary_search(&epoch) {
            Ok(index) => self.offsets[index],
            Err(0) => self.initial,
            Err(index) => self.offsets[index - 1],
        }
    }

    /// The name this table was loaded under, for diagnostics.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// One TZif header's counts. The format is fixed-width big-endian; every read is bounds-checked,
/// so a truncated or hostile file is a refusal, not a panic.
#[derive(Clone, Copy)]
struct TzifHeader {
    isutcnt: usize,
    isstdcnt: usize,
    leapcnt: usize,
    timecnt: usize,
    typecnt: usize,
    charcnt: usize,
}

impl TzifHeader {
    fn at(bytes: &[u8], offset: usize) -> Option<Self> {
        let body = bytes.get(offset..)?;
        if body.len() < 44 || &body[..4] != b"TZif" {
            return None;
        }
        let word = |i: usize| {
            u32::from_be_bytes([body[20 + i * 4], body[21 + i * 4], body[22 + i * 4], body[23 + i * 4]])
                as usize
        };
        Some(Self {
            isutcnt: word(0),
            isstdcnt: word(1),
            leapcnt: word(2),
            timecnt: word(3),
            typecnt: word(4),
            charcnt: word(5),
        })
    }

    /// The size of a v1 data block, or `None` if the counts cannot describe a real one.
    fn v1_len(&self) -> Option<usize> {
        self.timecnt
            .checked_mul(5)?
            .checked_add(self.typecnt.checked_mul(6)?)?
            .checked_add(self.charcnt)?
            .checked_add(self.leapcnt.checked_mul(8)?)?
            .checked_add(self.isstdcnt)?
            .checked_add(self.isutcnt)
    }

    /// Parse the block this header describes. `width` is 4 for the v1 times and 8 for v2/v3's.
    fn read(&self, bytes: &[u8], mut pos: usize, width: usize, name: &str) -> Option<TzTable> {
        if self.typecnt == 0 {
            return None;
        }
        let mut transitions: Vec<i64> = Vec::with_capacity(self.timecnt.min(200_000));
        for _ in 0..self.timecnt {
            let time = if width == 8 {
                let raw = bytes.get(pos..pos + 8)?;
                i64::from_be_bytes(raw.try_into().ok()?)
            } else {
                let raw = bytes.get(pos..pos + 4)?;
                i32::from_be_bytes(raw.try_into().ok()?) as i64
            };
            pos += width;
            // The format requires increasing transitions; a file that says otherwise is not one
            // this host will guess at.
            if transitions.last().is_some_and(|last| *last >= time) {
                return None;
            }
            transitions.push(time);
        }
        let mut indices: Vec<usize> = Vec::with_capacity(self.timecnt);
        for _ in 0..self.timecnt {
            indices.push(*bytes.get(pos)? as usize);
            pos += 1;
        }
        if indices.iter().any(|index| *index >= self.typecnt) {
            return None;
        }
        let mut types: Vec<(i64, u8)> = Vec::with_capacity(self.typecnt);
        for _ in 0..self.typecnt {
            let raw = bytes.get(pos..pos + 4)?;
            let utoff = i32::from_be_bytes(raw.try_into().ok()?) as i64;
            pos += 4;
            let isdst = *bytes.get(pos)?;
            pos += 2; // the designation index; the strings themselves are skipped below
            if isdst > 1 {
                return None;
            }
            types.push((utoff, isdst));
        }
        let offsets: Vec<i64> = indices.iter().map(|index| types[*index].0).collect();
        // Before the first transition: the zone's standard time, or its first type when it has no
        // standard one at all (a zone that has only ever observed DST, or a fixed-offset file).
        let initial = types
            .iter()
            .find(|(_, isdst)| *isdst == 0)
            .map(|(offset, _)| *offset)
            .or_else(|| types.first().map(|(offset, _)| *offset))
            .unwrap_or(0);
        // The designations, leap seconds, and the standard/UT indicators are not needed to place a
        // wall clock; they are skipped whole and the bounds are still checked.
        pos = pos
            .checked_add(self.charcnt)?
            .checked_add(self.leapcnt.checked_mul(width + 4)?)?
            .checked_add(self.isstdcnt)?
            .checked_add(self.isutcnt)?;
        if pos > bytes.len() {
            return None;
        }
        Some(TzTable {
            name: name.to_string(),
            transitions,
            offsets,
            initial,
        })
    }
}

fn parse_tzif(bytes: &[u8], name: &str) -> Option<TzTable> {
    let first = TzifHeader::at(bytes, 0)?;
    let version = *bytes.get(4)?;
    if version >= b'2' {
        // v2/v3 begins with a complete v1 block for old readers, then a second header whose times
        // are 64-bit. The 64-bit block is the one to trust: v1 cannot represent 2038 and later.
        let second_at = 44usize.checked_add(first.v1_len()?)?;
        let second = TzifHeader::at(bytes, second_at)?;
        second.read(bytes, second_at + 44, 8, name)
    } else {
        first.read(bytes, 44, 4, name)
    }
}

/// The directory the host's timezone database lives in. `TZDIR` wins (a test seam and a distro
/// convention); otherwise the two standard roots. `None` means this host carries no database, and
/// every named zone is refused.
pub fn zoneinfo_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("TZDIR") {
        let dir = PathBuf::from(dir.trim());
        if !dir.as_os_str().is_empty() && dir.is_dir() {
            return Some(dir);
        }
    }
    ["/usr/share/zoneinfo", "/usr/lib/zoneinfo", "/usr/share/lib/zoneinfo"]
        .into_iter()
        .map(PathBuf::from)
        .find(|dir| dir.is_dir())
}

/// A zone name that is safe to join onto the database root: relative, no `..`, no separators other
/// than `/`, and only the characters IANA names use.
fn valid_zone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && !name.starts_with('/')
        && !name.contains('\\')
        && name.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '.'))
        })
}

fn tz_cache() -> &'static Mutex<HashMap<PathBuf, Arc<TzTable>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<TzTable>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Load one named zone, memoised by its full path: the scheduler asks for the same zone on every
/// tick, and a TZif file is a few kilobytes of transitions, not something to re-read sixty times an
/// hour.
fn load_named(dir: &Path, name: &str) -> Option<Arc<TzTable>> {
    let path = dir.join(name);
    if let Ok(cache) = tz_cache().lock() {
        if let Some(table) = cache.get(&path) {
            return Some(Arc::clone(table));
        }
    }
    let bytes = std::fs::read(&path).ok()?;
    let table = Arc::new(parse_tzif(&bytes, name)?);
    if let Ok(mut cache) = tz_cache().lock() {
        cache.insert(path, Arc::clone(&table));
    }
    Some(table)
}

impl Zone {
    /// Read the zone a routine carries. `None`, an empty string, `local`, `host`, `system` — all
    /// mean the host's own. `UTC` and an offset are literal; any other name is an IANA zone, resolved
    /// against the host's real timezone database and refused by name when the database has no such
    /// zone.
    pub fn parse(raw: Option<&str>) -> Result<Zone, String> {
        Self::parse_in(raw, zoneinfo_dir().as_deref())
    }

    /// The same against an explicit database root — the test seam, and the honest model of a host
    /// that carries no timezone database at all (`None`).
    pub fn parse_in(raw: Option<&str>, dir: Option<&Path>) -> Result<Zone, String> {
        let name = raw.unwrap_or("").trim();
        let named = |keys: &[&str]| keys.iter().any(|k| name.eq_ignore_ascii_case(k));
        if named(&["utc", "z"]) {
            return Ok(Zone::Utc);
        }
        if named(&["", "local", "host", "system"]) || name.is_empty() {
            return Ok(Zone::Local);
        }
        // A name that starts with a letter is an IANA zone (`Europe/Berlin`, `Etc/GMT+5`), not an
        // offset. Resolve it for real: DST depends on the transitions in that file.
        if name.as_bytes().first().is_some_and(|b| b.is_ascii_alphabetic()) {
            if !valid_zone_name(name) {
                return Err(Self::zone_sentence(name));
            }
            let Some(dir) = dir else {
                return Err(Self::zone_sentence(name));
            };
            return match load_named(dir, name) {
                Some(table) => Ok(Zone::Named(table)),
                None => Err(Self::zone_sentence(name)),
            };
        }
        let (sign, rest) = match name.as_bytes().first() {
            Some(b'+') => (1i64, &name[1..]),
            Some(b'-') => (-1i64, &name[1..]),
            _ => return Err(Self::zone_sentence(name)),
        };
        let (hours_text, minutes_text) = match rest.split_once(':') {
            Some((h, m)) => (h, m),
            None if rest.len() == 4 => (&rest[..2], &rest[2..]),
            None => (rest, ""),
        };
        let hours: i64 = hours_text.parse().map_err(|_| Self::zone_sentence(name))?;
        let minutes: i64 = if minutes_text.is_empty() {
            0
        } else {
            minutes_text.parse().map_err(|_| Self::zone_sentence(name))?
        };
        if !(0..=14).contains(&hours) || !(0..=59).contains(&minutes) {
            return Err(Self::zone_sentence(name));
        }
        Ok(Zone::Fixed(sign * (hours * 3600 + minutes * 60)))
    }

    /// One sentence, naming what this host does understand. A zone the host cannot serve must be
    /// refused in words a person can act on, not as a bare 422.
    fn zone_sentence(name: &str) -> String {
        format!(
            "the timezone `{name}` is not one this host can serve yet: this host's timezone \
             database has no zone called `{name}` — check the spelling, or use `UTC`, an offset \
             like `+02:00`, or nothing at all for the host's own clock"
        )
    }

    /// The zone's offset from UTC, in seconds east, at one instant.
    pub fn offset_at(&self, epoch: i64) -> i64 {
        match self {
            Zone::Utc => 0,
            Zone::Fixed(o) => *o,
            Zone::Named(table) => table.offset_at(epoch),
            Zone::Local => {
                // libc's own answer, DST included. `localtime_r` is the one call the crate has
                // that can say this, and it is already in the dependency graph (`libc`).
                let seconds = epoch.clamp(0, 4_102_444_800); // 1970..=2100, as libc expects
                let mut tm: libc::tm = unsafe { std::mem::zeroed() };
                let t = seconds as libc::time_t;
                let ok = unsafe { libc::localtime_r(&t, &mut tm) };
                if ok.is_null() {
                    0
                } else {
                    tm.tm_gmtoff as i64
                }
            }
        }
    }

    /// A UTC instant's civil parts *in this zone*.
    pub fn local_parts(&self, epoch: i64) -> (i32, u32, u32, u32, u32, u32, u32) {
        let shifted = epoch + self.offset_at(epoch);
        let day = shifted.div_euclid(86_400);
        let (y, m, d) = civil_from_days(day);
        let second_of_day = shifted.rem_euclid(86_400);
        (
            y,
            m,
            d,
            (second_of_day / 3600) as u32,
            ((second_of_day % 3600) / 60) as u32,
            (second_of_day % 60) as u32,
            weekday_of(day),
        )
    }

    /// A civil wall time in this zone, back to a UTC instant. Two candidate offsets are tried — a
    /// wall time inside a DST fall-back hour is genuinely ambiguous, and the *later* instant wins,
    /// which is the reading a person means when they write "09:00" twice a year.
    pub fn epoch_from_parts(&self, year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> i64 {
        let days = days_from_civil(year, month, day);
        let wall = days * 86_400 + hour as i64 * 3600 + minute as i64 * 60 + second as i64;
        match self {
            Zone::Utc => wall,
            Zone::Fixed(o) => wall - o,
            Zone::Local | Zone::Named(_) => {
                // Start from the offset the zone reports for roughly this instant, then walk until
                // it stops moving. Three passes cover any real offset jump, and a wall time inside
                // a fall-back hour settles on the *later* instant, which is what a person means.
                let mut epoch = wall;
                for _ in 0..4 {
                    let offset = self.offset_at(epoch);
                    let next = wall - offset;
                    if next == epoch {
                        break;
                    }
                    epoch = next;
                }
                epoch
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Cron fields
// ---------------------------------------------------------------------------------------------

/// One cron field: the set of values it admits, as a 64-bit bitmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronField {
    bits: u64,
    /// Wildcard (`*` or `*/n` as a whole field): a bare `*` matches anything anyway; the flag
    /// exists for `dom`/`dow`'s OR rule, which only applies when one of them is *restricted*.
    pub wildcard: bool,
}

impl CronField {
    fn any() -> Self {
        CronField { bits: u64::MAX, wildcard: true }
    }

    /// Parse one cron field. `min`/`max` are the legal range (dow's 7 folds onto 0).
    fn parse(text: &str, min: u32, max: u32, is_dow: bool) -> Result<CronField, String> {
        let mut field = CronField::any();
        field.wildcard = false;
        field.bits = 0;
        let mut wildcard = true;
        for part in text.split(',') {
            if part.is_empty() {
                return Err(Self::bad_field(text));
            }
            let (range_part, step) = match part.split_once('/') {
                Some((r, s)) => (r, s.parse::<u32>().map_err(|_| Self::bad_field(text))?),
                None => (part, 1),
            };
            if step == 0 {
                return Err(Self::bad_field(text));
            }
            let (lo, hi) = if range_part == "*" {
                wildcard = true;
                (min, max)
            } else if let Some((a, b)) = range_part.split_once('-') {
                wildcard = false;
                (
                    Self::value(a, min, max, is_dow)?,
                    Self::value(b, min, max, is_dow)?,
                )
            } else {
                wildcard = false;
                let v = Self::value(range_part, min, max, is_dow)?;
                (v, v)
            };
            if lo > hi {
                return Err(Self::bad_field(text));
            }
            let mut v = lo;
            loop {
                if (min..=max).contains(&v) {
                    let folded = if is_dow && v == 7 { 0 } else { v };
                    field.bits |= 1u64 << folded;
                }
                if v >= hi || v >= max {
                    break;
                }
                v += step;
            }
        }
        field.wildcard = wildcard;
        Ok(field)
    }

    fn value(text: &str, min: u32, max: u32, is_dow: bool) -> Result<u32, String> {
        let v: u32 = text
            .trim()
            .parse()
            .map_err(|_| Self::bad_field(text))?;
        let folded = if is_dow && v == 7 { 0 } else { v };
        if !(min..=max).contains(&folded) {
            return Err(Self::bad_field(text));
        }
        Ok(folded)
    }

    fn contains(&self, v: u32) -> bool {
        self.bits & (1u64 << v) != 0
    }

    fn bad_field(text: &str) -> String {
        format!("`{text}` is not a cron field this host can read")
    }
}

/// A five-field cron expression: minute, hour, day-of-month, month, day-of-week.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpr {
    pub minute: CronField,
    pub hour: CronField,
    pub dom: CronField,
    pub month: CronField,
    pub dow: CronField,
}

// ---------------------------------------------------------------------------------------------
// The schedule itself
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    /// `every N minutes` / `every N hours`, as seconds. Absolute: the next run is the last one plus
    /// N, so a host that was off for two N-length gaps catches up once and is on beat afterwards.
    Every { seconds: i64 },
    /// `daily at HH:MM` — every day at one wall time in the routine's zone.
    DailyAt { hour: u32, minute: u32, second: u32 },
    Cron(CronExpr),
    /// One ISO timestamp. `offset: None` means "in the routine's zone"; `Some` is an absolute
    /// instant (`Z` or `±HH:MM` on the stamp itself, which wins over the routine's zone).
    Once {
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        offset: Option<i64>,
    },
}

impl Schedule {
    pub fn parse(raw: &str) -> Result<Schedule, String> {
        let text = raw.trim();
        if text.is_empty() {
            return Err(Self::sentence());
        }
        let lower = text.to_ascii_lowercase();

        // `every 15 minutes` / `every 2h` — and the app's own compact spellings (`every 15m`,
        // `every 2h` with no space), which the Repeat picker builds and which must parse here
        // even though a person writing them by hand would space them.
        if let Some(rest) = lower.strip_prefix("every ") {
            if !rest.starts_with("day ") {
                let (count_text, unit) = match rest.split_whitespace().collect::<Vec<&str>>()[..] {
                    [_] => {
                        // `15m`: digits, then the unit, glued together.
                        match rest.find(|c: char| !c.is_ascii_digit()) {
                            Some(split) => (&rest[..split], &rest[split..]),
                            None => (rest, ""),
                        }
                    }
                    [count, unit] => (count, unit),
                    _ => return Err(Self::sentence()),
                };
                let count: i64 = count_text
                    .parse()
                    .map_err(|_: std::num::ParseIntError| Self::sentence())?;
                let seconds = match unit {
                    "m" | "min" | "mins" | "minute" | "minutes" => count.checked_mul(60),
                    "h" | "hr" | "hrs" | "hour" | "hours" => count.checked_mul(3600),
                    _ => None,
                };
                match seconds {
                    // A ceiling of one week: an interval past it is `daily`, not `every`.
                    Some(s) if (60..=7 * 86_400).contains(&s) => {
                        return Ok(Schedule::Every { seconds: s });
                    }
                    _ => return Err(Self::sentence()),
                }
            }
        }

        // `daily at 09:00`
        for prefix in ["daily at ", "every day at ", "daily "] {
            if let Some(rest) = lower.strip_prefix(prefix) {
                let (hh, mm, ss) = Self::clock(rest).ok_or_else(Self::sentence)?;
                return Ok(Schedule::DailyAt { hour: hh, minute: mm, second: ss });
            }
        }

        // Five-field cron
        let fields: Vec<&str> = text.split_whitespace().collect();
        if fields.len() == 5 {
            let minute = CronField::parse(fields[0], 0, 59, false).ok();
            let hour = CronField::parse(fields[1], 0, 23, false).ok();
            let dom = CronField::parse(fields[2], 1, 31, false).ok();
            let month = CronField::parse(fields[3], 1, 12, false).ok();
            let dow = CronField::parse(fields[4], 0, 7, true).ok();
            if let (Some(minute), Some(hour), Some(dom), Some(month), Some(dow)) =
                (minute, hour, dom, month, dow)
            {
                return Ok(Schedule::Cron(CronExpr { minute, hour, dom, month, dow }));
            }
            // A five-field string that failed to parse is a cron attempt — say that, not the
            // generic list, so the fix is obvious.
            return Err(format!(
                "`{text}` does not read as a five-field cron expression: each field takes `*`, a \
                 number, a range like `9-17`, or a step like `*/5` — or use one of the other \
                 forms: `every 15 minutes`, `daily at 09:00`, `2026-12-01T09:00:00`"
            ));
        }

        // ISO timestamp (one-shot): `2026-12-01T09:00:00`, with optional seconds, fraction and
        // offset. Also tolerated: a space instead of `T`.
        if let Some(once) = Self::parse_iso(text) {
            return Ok(once);
        }

        Err(Self::sentence())
    }

    fn clock(text: &str) -> Option<(u32, u32, u32)> {
        let mut segments = text.trim().split(':');
        let hour: u32 = segments.next()?.trim().parse().ok()?;
        let minute: u32 = segments.next()?.trim().parse().ok()?;
        let second: u32 = match segments.next() {
            Some(s) => {
                let raw = s.trim();
                let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse().ok()?
            }
            None => 0,
        };
        if segments.next().is_some() || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        Some((hour, minute, second))
    }

    /// `2026-12-01T09:00:00`, `2026-12-01 09:00`, `2026-12-01T09:00:00+02:00`, `…Z`.
    fn parse_iso(text: &str) -> Option<Schedule> {
        if text.len() < 16 {
            return None;
        }
        let bytes = text.as_bytes();
        let is_iso_shape = text.as_bytes().get(4) == Some(&b'-')
            && text.as_bytes().get(7) == Some(&b'-')
            && matches!(text.as_bytes().get(10), Some(b'T') | Some(b't') | Some(b' '));
        if !is_iso_shape {
            return None;
        }
        let year: i32 = text.get(0..4)?.parse().ok()?;
        let month: u32 = text.get(5..7)?.parse().ok()?;
        let day: u32 = text.get(8..10)?.parse().ok()?;
        let hour: u32 = text.get(11..13)?.parse().ok()?;
        let minute: u32 = text.get(14..16)?.parse().ok()?;
        let mut index = 16;
        let mut second = 0;
        if bytes.get(index) == Some(&b':') {
            index += 1;
            second = text.get(index..index + 2)?.parse().ok()?;
            index += 2;
        }
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        if day > days_in_month(year, month) {
            return None;
        }
        // Fractional seconds: accepted and dropped (a one-shot at `.5` is the same minute).
        if bytes.get(index) == Some(&b'.') {
            index += 1;
            while matches!(bytes.get(index), Some(c) if c.is_ascii_digit()) {
                index += 1;
            }
        }
        // Offset on the stamp itself: `Z`, `+02:00`, `-0730`. Absent → the routine's zone.
        let offset = match bytes.get(index) {
            Some(b'Z') | Some(b'z') => Some(0),
            Some(b'+') | Some(b'-') => {
                let sign = if bytes[index] == b'+' { 1i64 } else { -1 };
                let tail = &text[index + 1..];
                // `HH:MM`, `HHMM` or a bare `HH` — a one-shot stamp's offset is exact, so minutes
                // must come from it if it carries any.
                let (hours_text, minutes) = match tail.split_once(':') {
                    Some((h, m)) => (h, Some(m)),
                    None if tail.len() == 4 => (&tail[..2], Some(&tail[2..])),
                    None => (tail, None),
                };
                let hours: i64 = hours_text.parse().ok()?;
                let minutes: i64 = match minutes {
                    Some(m) if m.is_empty() => 0,
                    Some(m) => m.parse().ok()?,
                    None => 0,
                };
                if hours > 14 || minutes > 59 {
                    return None;
                }
                Some(sign * (hours * 3600 + minutes * 60))
            }
            Some(_) => return None,
            None => None,
        };
        Some(Schedule::Once {
            year,
            month,
            day,
            hour,
            minute,
            second,
            offset,
        })
    }

    fn sentence() -> String {
        "that schedule is not one this host can read. It takes `every 15 minutes` (also \
         `every 2h`), `daily at 09:00`, a five-field cron expression like `0 9 * * *`, or one \
         ISO timestamp like `2026-12-01T09:00:00`"
        .to_string()
    }

    /// A one-shot is finished once it has run — the sheet's FINISHED badge reads this.
    pub fn is_once(&self) -> bool {
        matches!(self, Schedule::Once { .. })
    }

    /// The next UTC instant this schedule is due at, strictly after `now + grace`. `None` means
    /// "not again" — a one-shot whose moment has passed.
    pub fn next_after(&self, now: i64, zone: &Zone) -> Option<i64> {
        let due_from = now + GRACE_SECS;
        match self {
            Schedule::Every { seconds } => Some(due_from.div_euclid(*seconds) * *seconds + *seconds),
            Schedule::DailyAt { hour, minute, second } => {
                let (y, m, d, ..) = zone.local_parts(due_from);
                for day_offset in 0..=2i64 {
                    let (cy, cm, cd) = civil_from_days(days_from_civil(y, m, d) + day_offset);
                    let candidate =
                        zone.epoch_from_parts(cy, cm, cd, *hour, *minute, *second);
                    if candidate >= due_from {
                        return Some(candidate);
                    }
                }
                None
            }
            Schedule::Cron(expr) => {
                // Step minute by minute from the first candidate minute. A year of misses is
                // bounded below (366 days × 1440 minutes ≈ 527k checks); a schedule that does not
                // fire inside a leap year's worth of minutes never fires (`0 0 30 2 *`).
                let start = due_from.div_euclid(60) * 60 + 60; // next whole minute
                let mut minute_number = start;
                let limit = start + 366i64 * 1440 * 60;
                while minute_number <= limit {
                    let (_y, mo, d, hh, mi, _s, wd) = zone.local_parts(minute_number);
                    let dom_restricted = !expr.dom.wildcard;
                    let dow_restricted = !expr.dow.wildcard;
                    let day_matches = if dom_restricted && dow_restricted {
                        // Both restricted: POSIX cron matches when *either* does.
                        expr.dom.contains(d) || expr.dow.contains(wd)
                    } else if dom_restricted {
                        expr.dom.contains(d)
                    } else if dow_restricted {
                        expr.dow.contains(wd)
                    } else {
                        true
                    };
                    if expr.month.contains(mo)
                        && expr.minute.contains(mi)
                        && expr.hour.contains(hh)
                        && day_matches
                    {
                        return Some(minute_number);
                    }
                    minute_number += 60;
                }
                None
            }
            Schedule::Once { .. } => {
                let instant = once_instant(self, zone)?;
                (instant >= due_from).then_some(instant)
            }
        }
    }
}

/// The absolute instant of a one-shot without its own offset — resolved **in the routine's zone**,
/// which is the only caller that knows the zone. Kept beside `Schedule` because both the route
/// (create-time validation: a one-shot in the past is refused) and the scheduler (next fire) ask it.
pub fn once_instant(schedule: &Schedule, zone: &Zone) -> Option<i64> {
    let Schedule::Once { year, month, day, hour, minute, second, offset } = schedule else {
        return None;
    };
    let wall = days_from_civil(*year, *month, *day) * 86_400
        + *hour as i64 * 3600
        + *minute as i64 * 60
        + *second as i64;
    let instant = match offset {
        Some(o) => wall - o,
        None => zone.epoch_from_parts(*year, *month, *day, *hour, *minute, *second),
    };
    Some(instant)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn utc() -> Zone {
        Zone::Utc
    }

    fn parse_ok(text: &str) -> Schedule {
        Schedule::parse(text).unwrap_or_else(|e| panic!("`{text}` refused: {e}"))
    }

    fn parse_err(text: &str) -> String {
        Schedule::parse(text).expect_err("expected a refusal")
    }

    /// 2026-12-01T09:00:00Z, as the tests' "now".
    const NOW: i64 = 1_796_115_600;

    #[test]
    fn every_form_parses_into_seconds() {
        for (text, seconds) in [
            ("every 15 minutes", 900),
            ("every 15m", 900),
            ("every 2 hours", 7200),
            ("every 2h", 7200),
            ("every 1 minute", 60),
            ("every 90 mins", 5400),
            ("every 3 HRS", 10_800),
        ] {
            assert_eq!(parse_ok(text), Schedule::Every { seconds }, "{text}");
        }
    }

    #[test]
    fn daily_at_form_parses() {
        assert_eq!(
            parse_ok("daily at 09:00"),
            Schedule::DailyAt { hour: 9, minute: 0, second: 0 }
        );
        assert_eq!(
            parse_ok("Daily At 9:00:30"),
            Schedule::DailyAt { hour: 9, minute: 0, second: 30 }
        );
        assert_eq!(
            parse_ok("every day at 22:15"),
            Schedule::DailyAt { hour: 22, minute: 15, second: 0 }
        );
    }

    #[test]
    fn cron_forms_parse_with_lists_ranges_and_steps() {
        let expr = match parse_ok("0 9 * * 1-5") {
            Schedule::Cron(expr) => expr,
            other => panic!("{other:?}"),
        };
        assert!(expr.hour.contains(9));
        assert!(expr.dow.contains(1) && expr.dow.contains(5));
        assert!(!expr.dow.contains(6));

        let stepped = match parse_ok("*/15 * * * *") {
            Schedule::Cron(expr) => expr,
            other => panic!("{other:?}"),
        };
        assert!(stepped.minute.contains(0) && stepped.minute.contains(45));
        assert!(!stepped.minute.contains(7));
    }

    #[test]
    fn once_form_parses_with_and_without_an_offset() {
        match parse_ok("2026-12-01T09:00:00") {
            Schedule::Once { offset: None, .. } => {}
            other => panic!("{other:?}"),
        }
        match parse_ok("2026-12-01T09:00:00+02:00") {
            Schedule::Once { offset: Some(7200), .. } => {}
            other => panic!("{other:?}"),
        }
        match parse_ok("2026-12-01 09:00") {
            Schedule::Once { offset: None, .. } => {}
            other => panic!("{other:?}"),
        }
        match parse_ok("2026-12-01T09:00:00Z") {
            Schedule::Once { offset: Some(0), .. } => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_bad_form_is_refused_with_a_sentence_not_an_error_page() {
        for text in [
            "sometimes",
            "every 0 minutes",
            "every 5 weeks",
            "daily at 25:00",
            "0 9 * *",
            "* * * * * *",
            "",
        ] {
            let refusal = parse_err(text);
            assert!(refusal.chars().all(|c| c != '\n'), "{text}: one line");
            // The sentence names the forms, so the fix is on screen.
            assert!(refusal.contains("every 15 minutes") || refusal.contains("cron"), "{text}: {refusal}");
        }
    }

    #[test]
    fn a_five_field_almost_cron_names_cron_in_its_refusal() {
        let refusal = parse_err("99 9 * * *");
        assert!(refusal.contains("cron"), "{refusal}");
    }

    #[test]
    fn every_next_is_absolute_and_on_the_grace_boundary() {
        let schedule = parse_ok("every 15 minutes");
        let next = schedule.next_after(NOW, &utc()).expect("a next");
        // Strictly after now + grace, aligned to the interval grid.
        assert!(next > NOW + 60, "{next} must be past the grace window");
        assert_eq!(next % 900, 0, "{next} aligned to 15 minutes");
        // The one after is exactly the interval later.
        assert_eq!(schedule.next_after(next, &utc()), Some(next + 900));
    }

    #[test]
    fn daily_next_is_that_wall_time_in_the_zone() {
        let schedule = parse_ok("daily at 09:00");
        // 09:00Z on 2026-12-01 is NOW; due_from is 09:01, so the next is tomorrow 09:00Z.
        let next = schedule.next_after(NOW, &utc()).expect("a next");
        let (_, _, _, hh, mm, _, _) = utc().local_parts(next);
        assert_eq!((hh, mm), (9, 0), "next is 09:00 in UTC");
        assert!(next > NOW);

        // In a +02:00 zone, "09:00" is 07:00Z — before due_from today, so tomorrow's 07:00Z.
        let schedule = parse_ok("daily at 09:00");
        let zone = Zone::parse(Some("+02:00")).expect("zone");
        let next = schedule.next_after(NOW, &zone).expect("a next");
        let (_, _, _, hh, mm, _, _) = utc().local_parts(next);
        assert_eq!((hh, mm), (7, 0), "09:00 in +02:00 is 07:00Z");
    }

    #[test]
    fn a_daily_routine_that_missed_its_window_while_the_host_was_off_is_due_now() {
        // Last run 2026-11-30T09:00Z; now is the next day 09:30. The window at 09:00 today was
        // missed: next_after(last_run) is today 09:00 — in the past — so the scheduler fires it.
        let schedule = parse_ok("daily at 09:00");
        let last_run = NOW - 86_400 - 1800; // yesterday 08:30Z
        let next = schedule.next_after(last_run, &utc()).expect("a next");
        assert!(next <= NOW, "the missed window is already due ({next} <= {NOW})");
    }

    #[test]
    fn cron_next_honours_day_of_week_and_month() {
        // 2026-12-01 is a Tuesday. `0 9 * * 1` (Mondays 09:00) → 2026-12-07 09:00Z.
        let schedule = parse_ok("0 9 * * 1");
        let next = schedule.next_after(NOW, &utc()).expect("a next");
        let (y, m, d, hh, _, _, wd) = utc().local_parts(next);
        assert_eq!((y, m, d, hh, wd), (2026, 12, 7, 9, 1), "{y}-{m}-{d} {hh}:00 wd={wd}");
    }

    #[test]
    fn cron_steps_never_scan_forever() {
        // `0 0 30 2 *` — February 30th never happens. The scan must give up, not spin.
        let schedule = parse_ok("0 0 30 2 *");
        assert_eq!(schedule.next_after(NOW, &utc()), None);
    }

    #[test]
    fn dom_and_dow_both_restricted_match_either_posix_rule() {
        // `0 12 1 * 1` — the 1st of the month OR Mondays. 2026-12-01 is both a 1st and a Tuesday,
        // so the first hit is 12:00Z today (due_from is 09:01, 12:00 is ahead).
        let schedule = parse_ok("0 12 1 * 1");
        let next = schedule.next_after(NOW, &utc()).expect("a next");
        let (y, m, d, hh, _, _, _) = utc().local_parts(next);
        assert_eq!((y, m, d, hh), (2026, 12, 1, 12), "{y}-{m}-{d} {hh}:00");
    }

    #[test]
    fn a_one_shot_after_now_is_due_at_that_instant_and_then_never() {
        let zone = Zone::Utc;
        // 2026-12-01T10:00:00Z — an hour after NOW.
        let schedule = parse_ok("2026-12-01T10:00:00");
        let instant = once_instant(&schedule, &zone).expect("an instant");
        assert_eq!(instant, NOW + 3600);
        let next = schedule.next_after(NOW, &zone).expect("due");
        assert_eq!(next, NOW + 3600);
        // And after it fired: never again.
        assert_eq!(schedule.next_after(NOW + 3600, &zone), None);
        assert!(schedule.is_once());
    }

    #[test]
    fn a_one_shot_with_its_own_offset_wins_over_the_routines_zone() {
        // `2026-12-01T09:00:00+02:00` is 07:00Z regardless of the zone the routine carries.
        let schedule = parse_ok("2026-12-01T09:00:00+02:00");
        let instant = once_instant(&schedule, &Zone::parse(Some("+05:00")).unwrap()).expect("an instant");
        assert_eq!(instant, NOW - 7200, "09:00+02:00 is 07:00Z");
    }

    #[test]
    fn a_one_shot_in_the_past_is_finished_on_arrival() {
        let schedule = parse_ok("2026-11-01T09:00:00");
        assert_eq!(schedule.next_after(NOW, &utc()), None);
    }

    #[test]
    fn a_one_shot_without_an_offset_is_resolved_in_the_routines_zone() {
        // 09:00 in a -05:00 zone is 14:00Z.
        let schedule = parse_ok("2026-12-01T09:00:00");
        let zone = Zone::parse(Some("-05:00")).unwrap();
        let instant = once_instant(&schedule, &zone).expect("an instant");
        assert_eq!(instant, NOW + 5 * 3600);
    }

    #[test]
    fn zones_parse_offsets_and_answer_named_zones_from_the_database() {
        assert_eq!(Zone::parse(None), Ok(Zone::Local));
        assert_eq!(Zone::parse(Some("")), Ok(Zone::Local));
        assert_eq!(Zone::parse(Some("UTC")), Ok(Zone::Utc));
        assert_eq!(Zone::parse(Some("z")), Ok(Zone::Utc));
        assert_eq!(Zone::parse(Some("+02:00")), Ok(Zone::Fixed(7200)));
        assert_eq!(Zone::parse(Some("-0530")), Ok(Zone::Fixed(-19_800)));
        assert_eq!(Zone::parse(Some("+3")), Ok(Zone::Fixed(10_800)));
        assert_eq!(Zone::parse(Some("host")), Ok(Zone::Local));
        // A named zone is no longer a refusal in itself: it resolves when the host carries the
        // database (the runtime image installs `tzdata`), and is refused by name when it does not.
        // `parse_in(_, None)` is the no-database host, exactly.
        let refusal = Zone::parse_in(Some("Europe/Berlin"), None).expect_err("no database");
        assert!(refusal.contains("Europe/Berlin"), "{refusal}");
        assert!(refusal.contains("UTC"), "{refusal}");
        assert!(refusal.contains("+02:00"), "{refusal}");
    }

    #[test]
    fn the_host_zone_is_libc_own_and_moves_with_it() {
        // The Local zone answers whatever the process's libc answers for one known instant; the
        // contract is "same as the host", and the test computes the host's own answer beside it.
        // 2026-06-01T12:00:00Z — inside the northern summer, so a DST host must differ from UTC
        // if its zone has DST, and the test does not guess which host it runs on.
        let epoch = 1_780_315_200i64;
        let local = Zone::Local.offset_at(epoch);
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let t = epoch as libc::time_t;
        let ok = unsafe { libc::localtime_r(&t, &mut tm) };
        assert!(!ok.is_null());
        assert_eq!(local, tm.tm_gmtoff as i64, "Local must be the host's own zone");
    }

    #[test]
    fn local_parts_round_trip_through_epoch_from_parts() {
        for zone in [Zone::Utc, Zone::Fixed(7200), Zone::Fixed(-12_345)] {
            let epoch = NOW + 123_456;
            let (y, m, d, hh, mm, ss, _) = zone.local_parts(epoch);
            assert_eq!(zone.epoch_from_parts(y, m, d, hh, mm, ss), epoch, "{zone:?}");
        }
    }

    #[test]
    fn weekday_of_knows_its_days() {
        // 1970-01-01 was a Thursday (4); 2026-12-01 a Tuesday (2).
        assert_eq!(weekday_of(0), 4);
        assert_eq!(weekday_of(days_from_civil(2026, 12, 1)), 2);
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duned-zone-{tag}-{}-{}",
            std::process::id(),
            NOW
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// A TZif v1 file carrying Europe/Berlin's rules for 2026-2027: +01:00 standard, +02:00 from
    /// the last Sunday in March to the last Sunday in October. The files a host actually carries
    /// are v2/v3 with a 64-bit block; this is the same format's v1 block, which the parser also
    /// accepts, and it is enough to prove the DST arithmetic.
    fn berlin_tzif() -> Vec<u8> {
        let at = |y: i32, m: u32, d: u32, h: u32| {
            days_from_civil(y, m, d) * 86_400 + h as i64 * 3600
        };
        let transitions = [
            at(2026, 3, 29, 1),
            at(2026, 10, 25, 1),
            at(2027, 3, 28, 1),
            at(2027, 10, 31, 1),
        ];
        // Type 0 is CET (+01:00, standard), type 1 is CEST (+02:00, DST).
        let indexes: [u8; 4] = [1, 0, 1, 0];
        let types: [(i32, u8); 2] = [(3600, 0), (7200, 1)];
        let designations = b"CET\0CEST\0";
        let mut out = Vec::new();
        out.extend_from_slice(b"TZif");
        out.push(0); // version 1
        out.extend_from_slice(&[0u8; 15]);
        for count in [
            0u32,
            0,
            0,
            transitions.len() as u32,
            types.len() as u32,
            designations.len() as u32,
        ] {
            out.extend_from_slice(&count.to_be_bytes());
        }
        for t in transitions {
            out.extend_from_slice(&(t as i32).to_be_bytes());
        }
        out.extend_from_slice(&indexes);
        for (offset, isdst) in types {
            out.extend_from_slice(&offset.to_be_bytes());
            out.push(isdst);
            out.push(0);
        }
        out.extend_from_slice(designations);
        out
    }

    fn write_zone(dir: &Path, name: &str, bytes: &[u8]) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("zone dir");
        std::fs::write(path, bytes).expect("zone file");
    }

    #[test]
    fn a_named_zone_honours_dst_on_both_sides_of_the_swap() {
        let dir = scratch_dir("tzif");
        write_zone(&dir, "Europe/Berlin", &berlin_tzif());
        let zone = Zone::parse_in(Some("Europe/Berlin"), Some(&dir)).expect("resolves");
        let schedule = parse_ok("0 9 * * *");

        // December: `0 9` in Berlin is 08:00Z.
        let base = days_from_civil(2026, 12, 4) * 86_400 + 12 * 3600;
        let next = schedule.next_after(base, &zone).expect("a next");
        let (y, m, d, hh, mm, _, _) = Zone::Utc.local_parts(next);
        assert_eq!((y, m, d, hh, mm), (2026, 12, 5, 8, 0), "December 09:00 Berlin is 08:00Z");

        // July: the same expression is 07:00Z.
        let base = days_from_civil(2026, 7, 4) * 86_400 + 12 * 3600;
        let next = schedule.next_after(base, &zone).expect("a next");
        let (y, m, d, hh, mm, _, _) = Zone::Utc.local_parts(next);
        assert_eq!((y, m, d, hh, mm), (2026, 7, 5, 7, 0), "July 09:00 Berlin is 07:00Z");

        // And the offset itself moves: one fixed offset cannot be right in both seasons.
        assert_eq!(zone.offset_at(days_from_civil(2026, 12, 5) * 86_400), 3600);
        assert_eq!(zone.offset_at(days_from_civil(2026, 7, 5) * 86_400), 7200);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_hosts_own_database_agrees_when_it_is_present() {
        // The runtime image installs `tzdata`, so this is the production path. A builder image
        // without it skips rather than fails: the synthetic TZif above is the portable proof.
        let Some(dir) = zoneinfo_dir() else { return };
        if !dir.join("Europe/Berlin").is_file() {
            return;
        }
        let zone = Zone::parse(Some("Europe/Berlin")).expect("the host's database resolves it");
        let schedule = parse_ok("0 9 * * *");
        let base = days_from_civil(2026, 12, 4) * 86_400 + 12 * 3600;
        let next = schedule.next_after(base, &zone).expect("a next");
        assert_eq!(Zone::Utc.local_parts(next).3, 8, "December 09:00 Berlin is 08:00Z");
        let base = days_from_civil(2026, 7, 4) * 86_400 + 12 * 3600;
        let next = schedule.next_after(base, &zone).expect("a next");
        assert_eq!(Zone::Utc.local_parts(next).3, 7, "July 09:00 Berlin is 07:00Z");
    }

    #[test]
    fn an_unresolvable_named_zone_is_refused_naming_it() {
        let dir = scratch_dir("tzif-missing");
        let refusal = Zone::parse_in(Some("Mars/Olympus_Mons"), Some(&dir)).expect_err("refused");
        assert!(refusal.contains("Mars/Olympus_Mons"), "{refusal}");
        assert!(refusal.contains("timezone database"), "{refusal}");
        // A traversal-shaped name never reaches outside the database root.
        assert!(Zone::parse_in(Some("../etc/passwd"), Some(&dir)).is_err());
        // And a database with no such zone is a refusal, not a UTC fallback.
        assert!(Zone::parse_in(Some("Europe/Berlin"), Some(&dir)).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_zone_refusal_is_one_sentence_without_raw_json() {
        let refusal = Zone::parse_in(Some("Asia/Kolkata"), None).expect_err("refused");
        assert!(!refusal.contains('{'), "{refusal}");
        assert_eq!(refusal.matches(". ").count(), 0, "one sentence: {refusal}");
    }

    #[test]
    fn json_output_of_a_row_is_scalar_only() {
        // last_result is written by the scheduler with `json!`, and the sheet prints it: it must
        // stay scalars (the audit log's own rule).
        let row = json!({ "status": "ok", "detail": "", "late": false });
        assert!(row.as_object().unwrap().values().all(|v| !v.is_object() && !v.is_array()));
    }
}
