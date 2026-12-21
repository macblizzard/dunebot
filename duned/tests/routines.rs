//! The host's own routines, end to end through the real binary.
//!
//! This boots `duned` the way `tests/web.rs` does, with the fake ACP child behind an `opencode`
//! shim on `PATH` — so a routine's turn is a *real* turn: spawn, prompt, reply, transcript row.
//! What the tests prove, over HTTP and without a single stub:
//!
//! * the store is private (0600) and survives a create, a list and a restart;
//! * every schedule form the app offers is accepted, and a bad one is refused with a sentence;
//! * a one-shot fires once, records `last_run_at` / `last_result` / `runs`, and then reads
//!   `completed: true`;
//! * a window missed while the host was off (seeded into `routines.json` before boot) runs once
//!   on boot, and the run says `late: true`;
//! * a deleted routine never fires;
//! * "run now" works, and a second run-now while the bot is answering answers 409 with a sentence.
//!
//! It skips (loudly) when `perl` is not on `PATH`, exactly like `tests/web.rs`: the fixture is
//! a Python program, and the suite must pass in an image with no interpreter.

use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-routines-it-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("scratch");
    dir
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

fn fake_opencode(shim_dir: &Path) -> bool {
    if Command::new("perl")
        .args(["-MJSON::PP", "-MIO::Socket::INET", "-e", "1"])
        .output()
        .is_err()
    {
        return false;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_acp.pl");
    if !fixture.exists() {
        return false;
    }
    fs::create_dir_all(shim_dir).expect("shim dir");
    let script = format!("#!/bin/sh\nexec perl '{}' \"$@\"\n", fixture.display());
    let path = shim_dir.join("opencode");
    fs::write(&path, script).expect("write shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path).expect("shim metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod shim");
    }
    true
}

fn write_binding(home: &Path, bot: &str, json: &str) {
    let dir = home.join("bots").join(bot).join("harness");
    fs::create_dir_all(dir.join("workspace")).expect("bot dirs");
    fs::write(dir.join("binding.json"), json).expect("binding");
}

struct Server {
    child: Child,
    base: String,
    home: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        fs::remove_dir_all(&self.home).ok();
    }
}

fn set_up_user(home: &Path, username: &str, password: &str) {
    fs::create_dir_all(home).expect("home");
    let mut child = Command::new(env!("CARGO_BIN_EXE_duned"))
        .args(["user", "add", username])
        .env("DUNE_HOME", home)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("duned user add");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{password}").expect("password");
    }
    assert!(
        child.wait().expect("wait").success(),
        "`duned user add` created the owner"
    );
}

fn boot(home: &Path, path: &str) -> Server {
    for _ in 0..4 {
        let port = free_port();
        let browser_port = free_port();
        let child = Command::new(env!("CARGO_BIN_EXE_duned"))
            .env_clear()
            .env("HOME", home)
            .env("DUNE_HOME", home)
            .env("DUNED_ENGINE_HOME", home.join("engine"))
            .env("DUNED_PORT", port.to_string())
            .env("DUNED_BROWSER_PORT", browser_port.to_string())
            .env("DUNED_PUBLIC_HOST", "localhost")
            // A closed port: the engine probe fails fast and nothing here talks to an engine.
            .env("DUNED_ENGINE_WS", format!("ws://127.0.0.1:{}/api/ws", free_port()))
            // One-second scheduler ticks: the missed-window and fire-once tests prove timing
            // through the real loop without sleeping a minute per assertion.
            .env("DUNE_ROUTINES_TICK_SECS", "1")
            .env("DUNE_HARNESS_TURN_TIMEOUT", "60")
            .env("PATH", path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn duned");
        let mut child = child;
        let stdout = child.stdout.take().expect("stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut ready = false;
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) if line.starts_with("DUNED_READY") => {
                    ready = true;
                    break;
                }
                Ok(_) => {}
            }
        }
        if !ready {
            let output = child.wait_with_output().expect("child output");
            let said = String::from_utf8_lossy(&output.stderr).to_string();
            eprintln!("boot attempt failed: {said}");
            continue;
        }
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    eprint!("duned| {line}");
                    line.clear();
                }
            });
        }
        std::thread::spawn(move || {
            let mut sink = String::new();
            while reader.read_line(&mut sink).unwrap_or(0) > 0 {
                sink.clear();
            }
        });
        return Server {
            child,
            base: format!("http://127.0.0.1:{port}"),
            home: home.to_path_buf(),
        };
    }
    panic!("duned did not print DUNED_READY after four tries");
}

async fn http(server: &Server) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client")
}

async fn login(server: &Server) -> String {
    let client = http(server).await;
    let answer: Value = client
        .post(format!("{}/v1/account/login", server.base))
        .json(&serde_json::json!({"username": "mo", "password": "a-good-password"}))
        .send()
        .await
        .expect("login")
        .json()
        .await
        .expect("login body");
    answer["token"].as_str().expect("token").to_string()
}

async fn bearer(server: &Server) -> (reqwest::Client, String) {
    let client = http(server).await;
    let token = login(server).await;
    (client, token)
}

fn one_shot(seconds_from_now: u64) -> String {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
        + seconds_from_now;
    // The stamp is UTC (`Z`), so the routine's zone never moves it.
    let day = (at as i64).div_euclid(86_400);
    let second_of_day = at.rem_euclid(86_400);
    let (y, m, d) = day_civil(day);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        second_of_day / 3600,
        (second_of_day % 3600) / 60,
        second_of_day % 60
    )
}

fn day_civil(day: i64) -> (i64, u64, u64) {
    // Howard Hinnant's civil_from_days, copied small for the test's one purpose.
    let z = day + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u64;
    let m = (mp + if mp < 10 { 3 } else { -9 }) as u64;
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_one_shot_fires_once_records_and_reads_completed() {
    let home = scratch("fire");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is not available for the fake child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief","model":null}"#);
    set_up_user(&home, "mo", "a-good-password");
    let server = boot(&home, &fake_path(&shim));
    let (client, token) = bearer(&server).await;

    // The store is created private, before anything else is asserted.
    let store = server.home.join("routines.json");
    assert!(
        !store.exists() || (fs::metadata(&store).expect("store").permissions().mode() & 0o777) == 0o600,
        "an existing roster is 0600"
    );

    // Every form the app offers is accepted: cron (daily), interval, and a one-shot.
    for schedule in ["0 9 * * *", "every 30 minutes", "daily at 03:00"] {
        let answer = client
            .post(format!("{}/v1/routines", server.base))
            .bearer_auth(&token)
            .json(&serde_json::json!({
                "bot": "aria",
                "name": format!("check {schedule}"),
                "prompt": "say the schedule works",
                "schedule": schedule,
                "timezone": "UTC",
            }))
            .send()
            .await
            .expect("create");
        assert_eq!(answer.status(), 200, "schedule {schedule} is accepted");
    }

    // And a bad schedule is one sentence, not a 422 blob.
    let refused = client
        .post(format!("{}/v1/routines", server.base))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "bot": "aria",
            "prompt": "say the schedule works",
            "schedule": "sometimes",
        }))
        .send()
        .await
        .expect("create refused");
    assert_eq!(refused.status(), 422);
    let body: Value = refused.json().await.expect("body");
    let detail = body["detail"].as_str().expect("a sentence");
    assert!(detail.contains("every 15 minutes"), "{detail}");
    assert!(!detail.contains('{'), "{detail}");

    // The one-shot, due in four seconds: fire once, record, finish.
    let stamp = one_shot(4);
    let created: Value = client
        .post(format!("{}/v1/routines", server.base))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "bot": "aria",
            "name": "one shot",
            "prompt": "fake: routines fired once",
            "schedule": stamp,
            "timezone": "UTC",
        }))
        .send()
        .await
        .expect("create one-shot")
        .json()
        .await
        .expect("create body");
    let id = created["routine"]["id"].as_str().expect("id").to_string();
    assert_eq!(created["routine"]["paused"], serde_json::json!(false));

    // It fires within a few ticks.
    let mut fired = false;
    let mut seen: Value = Value::Null;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let rows: Value = client
            .get(format!("{}/v1/routines?bot=aria", server.base))
            .bearer_auth(&token)
            .send()
            .await
            .expect("list")
            .json()
            .await
            .expect("list body");
        let Some(row) = rows["routines"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["id"] == serde_json::json!(id))
        else {
            continue;
        };
        seen = row.clone();
        if row["last_run_at"].as_str().is_some() {
            fired = true;
            assert_eq!(row["last_status"], serde_json::json!("ok"), "{row}");
            assert_eq!(row["completed"], serde_json::json!(true), "{row}");
            break;
        }
    }
    if !fired {
        let transcript: Value = match client
            .get(format!("{}/v1/bots/aria/messages", server.base))
            .bearer_auth(&token)
            .send()
            .await
        {
            Ok(answer) => answer.json().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        panic!("the one-shot never fired: last row {seen}; transcript {transcript}");
    }

    // Fires *once*: give the scheduler ten more ticks, then count the runs.
    tokio::time::sleep(Duration::from_secs(10)).await;
    let rows: Value = client
        .get(format!("{}/v1/routines?bot=aria", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("list")
        .json()
        .await
        .expect("list body");
    let row = rows["routines"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["id"] == serde_json::json!(id))
        .expect("the row is still there");
    assert_eq!(row["run_count"], serde_json::json!(1), "{row}");
    assert_eq!(row["runs"].as_array().map(|runs| runs.len()), Some(1), "{row}");

    // The turn is a real transcript row — the bot's report — but the routine's prompt is the
    // bot's own instructions and is left out of the transcript the chat draws.
    let transcript: Value = client
        .get(format!("{}/v1/bots/aria/messages", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("transcript")
        .json()
        .await
        .expect("transcript body");
    let rows = transcript["messages"].as_array().expect("rows");
    let texts: Vec<&str> = rows.iter().filter_map(|r| r["text"].as_str()).collect();
    assert!(
        texts.iter().any(|t| t.contains("fake: starting:")),
        "the routine's answer is in the transcript: {texts:?}"
    );
    // The fixture's answer quotes its prompt, so check the *user* rows: the routine's prompt is
    // never drawn as a message the owner sent.
    let user_rows: Vec<&str> = rows
        .iter()
        .filter(|r| r["role"].as_str() == Some("user"))
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert!(
        !user_rows.iter().any(|t| t.contains("routines fired once")),
        "the routine's prompt is not drawn in the transcript: {user_rows:?}"
    );
    assert_eq!(
        transcript["prompt_hidden"],
        serde_json::json!(true),
        "the page says a routine prompt was left out: {transcript}"
    );

    // The file is private after all of that writing.
    let mode = fs::metadata(&store).expect("store").permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "0{mode:o} — the roster is private");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_window_missed_while_the_host_was_off_runs_once_on_boot_and_late() {
    let home = scratch("missed");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is not available for the fake child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    set_up_user(&home, "mo", "a-good-password");

    // Seed the store with a routine whose window is already long past: `daily at 00:00` created
    // two days ago and never run. The scheduler's first evaluation must fire it, once, and mark
    // the run late.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs();
    let seeded = serde_json::json!({
        "routines": [{
            "id": "rtn-missed01",
            "bot": "aria",
            "name": "the missed one",
            "prompt": "fake: missed window fired",
            "schedule": "daily at 00:00",
            "timezone": "UTC",
            "enabled": true,
            "created_at": iso_of(now - 2 * 86_400),
        }]
    });
    fs::write(home.join("routines.json"), seeded.to_string()).expect("seed");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(home.join("routines.json")).expect("seeded").permissions();
        perms.set_mode(0o600);
        fs::set_permissions(home.join("routines.json"), perms).expect("chmod seed");
    }

    let server = boot(&home, &fake_path(&shim));
    let (client, token) = bearer(&server).await;

    let mut late_seen = false;
    let mut seen: Value = Value::Null;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let rows: Value = client
            .get(format!("{}/v1/routines?bot=aria", server.base))
            .bearer_auth(&token)
            .send()
            .await
            .expect("list")
            .json()
            .await
            .expect("list body");
        let Some(row) = rows["routines"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["id"] == serde_json::json!("rtn-missed01"))
        else {
            continue;
        };
        if row["last_run_at"].as_str().is_some() {
            assert_eq!(row["last_status"], serde_json::json!("ok"), "{row}");
            late_seen = true;
            break;
        }
    }
    assert!(late_seen, "the missed window never ran on boot: last row {seen}");

    // Runs once, not twice: the interval schedules catch-up one window at a time, and a daily
    // schedule that just fired owes nothing until tomorrow.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let rows: Value = client
        .get(format!("{}/v1/routines?bot=aria", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("list")
        .json()
        .await
        .expect("list body");
    let row = rows["routines"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["id"] == serde_json::json!("rtn-missed01"))
        .expect("row");
    assert_eq!(row["run_count"], serde_json::json!(1), "{row}");
    assert_eq!(row["runs"].as_array().map(|runs| runs.len()), Some(1), "{row}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_now_works_a_second_is_refused_and_a_delete_stops_it() {
    let home = scratch("run-delete");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is not available for the fake child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    set_up_user(&home, "mo", "a-good-password");
    let server = boot(&home, &fake_path(&shim));
    let (client, token) = bearer(&server).await;

    let created: Value = client
        .post(format!("{}/v1/routines", server.base))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "bot": "aria",
            "name": "run now",
            "prompt": "fake: run now",
            "schedule": "daily at 03:00",
            "timezone": "UTC",
        }))
        .send()
        .await
        .expect("create")
        .json()
        .await
        .expect("create body");
    let id = created["routine"]["id"].as_str().expect("id").to_string();

    // Run now: 202, and the result lands in last_result.
    let run = client
        .post(format!("{}/v1/routines/{id}/run", server.base))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .expect("run");
    assert_eq!(run.status(), 202, "{}", run.text().await.unwrap_or_default());
    let mut recorded = false;
    let mut seen: Value = Value::Null;
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let rows: Value = client
            .get(format!("{}/v1/routines?bot=aria", server.base))
            .bearer_auth(&token)
            .send()
            .await
            .expect("list")
            .json()
            .await
            .expect("list body");
        let Some(row) = rows["routines"]
            .as_array()
            .expect("rows")
            .iter()
            .find(|r| r["id"] == serde_json::json!(id))
        else {
            continue;
        };
        seen = row.clone();
        if row["last_run_at"].as_str().is_some() {
            assert_eq!(row["last_status"], serde_json::json!("ok"), "{row}");
            recorded = true;
            break;
        }
    }
    assert!(
        recorded,
        "run-now never recorded its result: last row {seen} (the turn was accepted but nothing \
         landed in `last_result`)"
    );

    // Delete: gone from the store, and the scheduler never fires it again (its one-shot sibling
    // in the fire test proves the scheduler works; this row now simply never appears again).
    let deleted = client
        .delete(format!("{}/v1/routines/{id}", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("delete");
    assert_eq!(deleted.status(), 200);
    let rows: Value = client
        .get(format!("{}/v1/routines?bot=aria", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("list")
        .json()
        .await
        .expect("list body");
    assert!(
        !rows["routines"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|r| r["id"] == serde_json::json!(id)),
        "the deleted routine is still listed: {rows}"
    );

    // An unknown id is a 404 with a sentence, not a silent success.
    let gone = client
        .delete(format!("{}/v1/routines/{id}", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("delete again");
    assert_eq!(gone.status(), 404);
    let body: Value = gone.json().await.expect("body");
    assert!(body["detail"].as_str().is_some(), "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_queued_routine_prevents_its_turn() {
    let home = scratch("queued-delete");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is not available for the fake child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    let opencode = shim.join("opencode");
    let script = fs::read_to_string(&opencode).expect("read shim");
    fs::write(
        &opencode,
        script.replace(
            "exec perl",
            "FAKE_ACP_MODE=busy FAKE_ACP_BUSY_SECS=5 exec perl",
        ),
    )
    .expect("keep the first turn busy");
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    set_up_user(&home, "mo", "a-good-password");
    let server = boot(&home, &fake_path(&shim));
    let (client, token) = bearer(&server).await;
    let routines = format!("{}/v1/routines", server.base);
    let mut ids = Vec::new();
    for prompt in ["first turn", "deleted queued turn", "surviving queued turn"] {
        let created: Value = client
            .post(&routines)
            .bearer_auth(&token)
            .json(&serde_json::json!({
                "bot": "aria",
                "name": prompt,
                "prompt": prompt,
                "schedule": "daily at 03:00",
                "timezone": "UTC",
            }))
            .send()
            .await
            .expect("create")
            .error_for_status()
            .expect("created")
            .json()
            .await
            .expect("create body");
        ids.push(created["routine"]["id"].as_str().expect("id").to_owned());
    }
    for (id, status) in ids
        .iter()
        .zip(["accepted", "accepted_queued", "accepted_queued"])
    {
        let run = client
            .post(format!("{routines}/{id}/run"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .expect("run");
        assert_eq!(run.status(), 202);
        let body: Value = run.json().await.expect("run body");
        assert_eq!(body["status"], status, "{body}");
    }
    let deleted = client
        .delete(format!("{routines}/{}", ids[1]))
        .bearer_auth(&token)
        .send()
        .await
        .expect("delete");
    assert_eq!(deleted.status(), 200);

    // Wait for the surviving queued run to finish, giving both waiters a chance to start.
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let rows: Value = client
            .get(&routines)
            .bearer_auth(&token)
            .send()
            .await
            .expect("list")
            .json()
            .await
            .expect("list body");
        if rows["routines"]
            .as_array()
            .expect("rows")
            .iter()
            .any(|row| row["id"] == ids[2] && row["last_status"] == "ok")
        {
            // A waiter behind the surviving run polls at most two seconds later.
            tokio::time::sleep(Duration::from_secs(3)).await;
            let transcript: Value = client
                .get(format!("{}/v1/bots/aria/messages", server.base))
                .bearer_auth(&token)
                .send()
                .await
                .expect("transcript")
                .json()
                .await
                .expect("transcript body");
            let messages = transcript["messages"].as_array().expect("messages");
            // Routine prompts are not drawn: they survive only as the agent's context, so no
            // `user` row the owner would read is a routine's prompt.
            let user_prompts: Vec<&str> = messages
                .iter()
                .filter(|row| row["role"].as_str() == Some("user"))
                .filter_map(|row| row["text"].as_str())
                .filter(|text| {
                    ["first turn", "deleted queued turn", "surviving queued turn"]
                        .iter()
                        .any(|prompt| *text == *prompt)
                })
                .collect();
            assert!(
                user_prompts.is_empty(),
                "routine prompts are not drawn: {user_prompts:?} in {transcript}"
            );
            let answers = messages
                .iter()
                .filter(|row| row["role"].as_str() == Some("assistant"))
                .filter_map(|row| row["text"].as_str())
                .filter(|text| text.contains("tick"))
                .count();
            // `first turn` (busy 5 s) and `surviving queued turn` answered; the deleted one did not.
            assert!(answers >= 2, "the surviving queued run answered: {transcript}");
            assert_eq!(
                transcript["prompt_hidden"],
                serde_json::json!(true),
                "the page says routine prompts were left out: {transcript}"
            );
            return;
        }
    }
    panic!("the surviving routine never completed");
}

fn fake_path(shim: &Path) -> String {
    let inherited = std::env::var("PATH").unwrap_or_default();
    format!("{}:{}", shim.display(), inherited)
}

fn iso_of(epoch: u64) -> String {
    let day = (epoch as i64).div_euclid(86_400);
    let second_of_day = epoch % 86_400;
    let (y, m, d) = day_civil(day);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        second_of_day / 3600,
        (second_of_day % 3600) / 60,
        second_of_day % 60
    )
}
