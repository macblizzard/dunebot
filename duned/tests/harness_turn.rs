//! The turn pipeline end to end: the real `duned serve` binary, the real HTTP routes, and a fake
//! ACP child (`tests/fixtures/fake_acp.pl`) standing in for `opencode`.
//!
//! What one server run proves:
//! * a user message on `POST /v1/bots/{bot}/messages` becomes an accepted turn whose **app-visible
//!   event sequence** (`message.start` → `message.delta`… → `tool.update` → `approval` →
//!   `message.done` → `turn.idle`) is asserted in order;
//! * the transcript lands in the daemon's own store, so `GET /v1/bots/{bot}/messages` answers with
//!   pages (and a `before` cursor) without the engine's SQLite;
//! * a second send while a turn is running **joins** it (`202`, steered or queued) and a queued
//!   message fires as the next turn when the running one ends, including after a cancel;
//! * `POST …/{turn_id}/cancel` ends a hung turn (`stop_reason: cancelled`), and the bot is idle
//!   again — the next send works;
//! * a child that dies mid-turn surfaces an `error` event, keeps the partial text, marks the bot
//!   idle, and the next send spawns a fresh child that answers.
//!
//! The engine path is untouched by construction; the existing suites (`tests/harness.rs`, the
//! route modules' own tests) prove that.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(60);

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-harness-turn-it-{tag}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    port
}

/// A directory holding executables for `opencode`, `omp` and `dsh` that all run the Perl fixture
/// (the same trick `tests/harness.rs` uses, so no real harness is ever needed).
fn fake_opencode(shim_dir: &Path) -> bool {
    // The fixture is Perl, not Python: this suite has to run in the Rust builder image, which
    // carries /bin/sh, perl and rustc and no python at all. Both modules are core Perl.
    let perl = Command::new("perl")
        .args(["-MJSON::PP", "-MIO::Socket::INET", "-e", "1"])
        .output();
    if perl.map(|o| !o.status.success()).unwrap_or(true) {
        return false;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_acp.pl");
    if !fixture.exists() {
        return false;
    }
    std::fs::create_dir_all(shim_dir).expect("shim dir");
    // The fixture ignores argv, so one script under three names stands in for all three ACP
    // dialects: `opencode acp`, `omp acp` and `dsh --profile acp` are the same child here.
    for name in ["opencode", "omp", "dsh"] {
        let script = format!(
            "#!/bin/sh\n# fake `{name}`: the in-repo Perl ACP fixture\nexec perl '{}' \\\"$@\\\"\n",
            fixture.display()
        );
        let path = shim_dir.join(name);
        std::fs::write(&path, script).expect("write shim");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&path).expect("shim metadata").permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).expect("chmod shim");
        }
    }
    true
}

fn path_with(shim_dir: &Path) -> String {
    let inherited = std::env::var("PATH").unwrap_or_default();
    format!("{}:{}", shim_dir.display(), inherited)
}

struct Server {
    child: Child,
    addr: u16,
    token: String,
    home: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        std::fs::remove_dir_all(&self.home).ok();
    }
}

/// Boot the real daemon and wait for its READY line.
fn serve(tag: &str, mode: &str) -> (Server, PathBuf) {
    serve_with(tag, mode, &[])
}

/// The same, with extra environment: the heartbeat interval and the warm-child idle window are both
/// knobs a test sets so it does not have to wait ten seconds for a comment or a minute for a sweep.
fn serve_with(tag: &str, mode: &str, extra: &[(&str, &str)]) -> (Server, PathBuf) {
    let home = scratch(tag);
    // The host is signed in: a turn on an installed-but-unsigned harness is refused by design, and
    // this suite is about the turn, not the gate. One `auth.json` is the login a real
    // `opencode auth login` writes.
    let auth = home.join("harness/opencode/auth.json");
    std::fs::create_dir_all(auth.parent().expect("harness dir")).expect("harness dir");
    std::fs::write(&auth, r#"{"opencode-go":{"type":"api","key":"sk-test-login"}}"#).expect("auth");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        panic!("perl (or the fixture) is not available for the fake ACP child");
    }
    std::fs::create_dir_all(home.join("engine")).expect("engine home");
    let port = free_port();
    let browser_port = free_port();
    let mut command = Command::new(env!("CARGO_BIN_EXE_duned"));
    command
        .env_clear()
        .env("HOME", &home)
        .env("DUNE_HOME", &home)
        .env("DUNED_HOME", &home)
        .env("DUNED_ENGINE_HOME", home.join("engine"))
        .env("DUNED_PORT", port.to_string())
        .env("DUNED_BROWSER_PORT", browser_port.to_string())
        .env("DUNE_HARNESS_TURN_TIMEOUT", "60")
        // A short owner wait: the timeout test must not spend five minutes proving a bounded wait is
        // bounded. Nothing else here asks the owner.
        .env("DUNE_HARNESS_ASK_TIMEOUT", "3")
        .env("FAKE_ACP_MODE", mode)
        .env("PATH", path_with(&shim))
        .stdout(Stdio::piped())
        // The daemon's own log, per turn: the timing line and the warm-child lines are read back by
        // the tests that assert them. `eprintln!` is this daemon's log, so stderr is the log.
        .stderr(Stdio::from(
            std::fs::File::create(home.join("duned.log")).expect("duned log"),
        ));
    for (key, value) in extra {
        command.env(key, value);
    }
    let child = command.spawn().expect("spawn duned serve");

    // `local.token` is written before the listener binds, so the token existing is *not* the same
    // fact as the server answering. Wait for the socket to accept, and say so plainly if the child
    // died instead of booting — a silent race here shows up later as a bare "connection refused".
    let token_path = home.join("local.token");
    let mut token = String::new();
    for _ in 0..600 {
        if let Ok(text) = std::fs::read_to_string(&token_path) {
            if !text.trim().is_empty() {
                token = text.trim().to_string();
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!token.is_empty(), "local.token was never written");
    let mut accepting = false;
    for _ in 0..600 {
        match std::net::TcpStream::connect(("127.0.0.1", port)) {
            Ok(_) => {
                accepting = true;
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    assert!(accepting, "duned serve never accepted a connection on {port}");
    (
        Server { child, addr: port, token, home: home.clone() },
        home,
    )
}

fn write_binding(home: &Path, bot: &str, json: &str) {
    let dir = home.join("bots").join(bot).join("harness");
    std::fs::create_dir_all(dir.join("workspace")).expect("bot dirs");
    std::fs::write(dir.join("binding.json"), json).expect("binding");
}

fn url(port: u16, path: &str) -> String {
    // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
    format!("http://127.0.0.1:{port}{path}")
}

/// One runtime per process: the tests are plain functions and the daemon is a separate process.
fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap())
}

/// One HTTP request with a bounded wait. Returns `(status, body_json)`.
fn request(
    port: u16,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    runtime().block_on(async {
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .expect("http client");
        let mut builder = client
            .request(
                reqwest::Method::from_bytes(method.as_bytes()).expect("method"),
                url(port, path),
            )
            .header("Authorization", format!("Bearer {token}"));
        if let Some(body) = body {
            builder =
                builder.header("Content-Type", "application/json").body(body.to_string());
        }
        let response = builder.send().await.expect("request");
        let status = response.status().as_u16();
        let text = response.text().await.expect("body");
        let value = serde_json::from_str(&text).unwrap_or(Value::Null);
        (status, value)
    })
}

// ---- reading the SSE stream over a raw socket ----------------------------------------------

/// One parsed `event:`/`data:` pair from the SSE wire.
#[derive(Debug, Clone)]
struct Sse(String, Value);

/// Spawned reader task: lines from the socket arrive on the channel the test polls with a timeout,
/// so a stream that never delivers fails the test instead of hanging it.
fn open_stream(port: u16, bot: &str, token: &str) -> Receiver<Sse> {
    open_stream_from(port, bot, token, None)
}

/// The same, resuming from a `Last-Event-ID` — what the apps send on the dial after a stream ends.
fn open_stream_from(port: u16, bot: &str, token: &str, last_event_id: Option<&str>) -> Receiver<Sse> {
    use std::io::Write as _;
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).expect("sse connect");
    socket
        .set_read_timeout(Some(TIMEOUT))
        .expect("read timeout");
    let resume = match last_event_id {
        Some(id) => format!("Last-Event-ID: {id}\r\n"),
        None => String::new(),
    };
    let request_line = format!(
        "GET /v1/bots/{bot}/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n{resume}Accept: text/event-stream\r\n\r\n"
    );
    socket.write_all(request_line.as_bytes()).expect("sse request");

    let (tx, rx) = mpsc::channel::<Sse>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(socket);
        let mut event_name = String::new();
        let mut frame_id: Option<String> = None;
        let mut data = String::new();
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => return, // stream closed
                Ok(_) => {}
                Err(_) => return,
            }
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() {
                if !event_name.is_empty() {
                    let mut value = serde_json::from_str(&data).unwrap_or(Value::Null);
                    // The frame's `id:` rides inside the payload as `__id`, so a test can assert the
                    // numbering and feed the value straight back as `Last-Event-ID`.
                    if let Some(id) = frame_id.as_deref() {
                        value["__id"] = Value::String(id.to_string());
                    }
                    if tx.send(Sse(event_name.clone(), value)).is_err() {
                        return;
                    }
                }
                event_name.clear();
                frame_id = None;
                data.clear();
                continue;
            }
            // A comment line is the heartbeat: it is not a frame, and the whole point of it is that
            // it arrives as bytes. Surfaced as `:comment` so a test can prove it came.
            if line.starts_with(':') {
                if tx.send(Sse(":comment".to_string(), Value::Null)).is_err() {
                    return;
                }
                continue;
            }
            if let Some(name) = line.strip_prefix("event: ") {
                event_name = name.to_string();
            } else if let Some(id) = line.strip_prefix("id: ") {
                frame_id = Some(id.to_string());
            } else if let Some(payload) = line.strip_prefix("data: ") {
                data.push_str(payload);
            }
        }
    });
    rx
}


/// Every **frame** between now and `until` (inclusive), in arrival order.
///
/// Comments are skipped: an SSE comment is liveness, not an event, and a stream opens with one (so
/// a client's dial has a byte to finish on). `an_idle_stream_carries_a_heartbeat_comment` reads the
/// receiver directly, because that is the test whose subject *is* the comment.
fn drain_until(rx: &Receiver<Sse>, until: &str) -> Vec<(String, Value)> {
    let mut seen = Vec::new();
    let deadline = Duration::from_secs(45);
    loop {
        match rx.recv_timeout(deadline) {
            Ok(Sse(name, value)) => {
                if name == ":comment" {
                    continue;
                }
                seen.push((name.clone(), value.clone()));
                if name == until {
                    return seen;
                }
            }
            Err(RecvTimeoutError::Timeout) => panic!("no {until} event within {deadline:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("stream closed before {until}"),
        }
    }
}

fn wait_turn_done(rx: &Receiver<Sse>) -> (Vec<(String, Value)>, Value) {
    let seen = drain_until(rx, "turn.idle");
    let done = seen
        .iter()
        .find(|(name, _)| name == "message.done" || name == "error")
        .cloned()
        .expect("a turn ends with message.done or error");
    (seen, done.1)
}

// ---------------------------------------------------------------------------------------------

#[test]
fn a_turn_runs_over_http_and_the_transcript_is_ours() {
    let (server, home) = serve("turn", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief","model":null}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "do the thing"})),
    );
    assert_eq!(status, 200, "the send is accepted: {accepted}");
    assert_eq!(accepted["status"], "accepted", "{accepted}");
    assert_eq!(accepted["session_id"], "harness-aria", "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    // The app-visible sequence, in arrival order.
    let (seen, done) = wait_turn_done(&rx);
    let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
    let start = names.iter().position(|n| *n == "message.start").expect("message.start");
    let done_at = names.iter().position(|n| *n == "turn.idle").expect("turn.idle");
    assert!(names[start..=done_at].contains(&"message.delta"), "deltas streamed: {names:?}");
    assert!(
        names[start..=done_at].contains(&"tool.update"),
        "a tool call is an app-visible event: {names:?}"
    );
    assert!(
        names[start..=done_at].contains(&"approval"),
        "an approval decision is app-visible: {names:?}"
    );
    assert_eq!(done["bot"], "aria");
    assert_eq!(done["turn_id"], turn_id);
    assert_eq!(done["stop_reason"], "end_turn");
    assert!(
        done["text"].as_str().unwrap_or_default().contains("fake: starting:"),
        "the assistant's own words are the transcript: {done}"
    );

    // History answers from the daemon's store, paged.
    let (status, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    let messages = page["messages"].as_array().expect("messages");
    assert_eq!(page["total"], 2, "one user row, one assistant row: {page}");
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["text"], "do the thing", "no persona and no label in the transcript");
    assert_eq!(messages[1]["role"], "assistant");
    assert!(!messages[1]["text"].as_str().unwrap_or_default().is_empty());
    let newest = messages[1]["id"].as_i64().expect("id");

    // Paging: `before` returns the rows older than the newest.
    let (status, older) = request(
        server.addr,
        "GET",
        &format!("/v1/bots/aria/messages?before={newest}"),
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{older}");
    assert_eq!(older["messages"].as_array().map(Vec::len), Some(1), "{older}");
    assert_eq!(older["messages"][0]["role"], "user");

    // A second send works — the bot went idle when the turn ended.
    let rx2 = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "again"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let (_, done) = wait_turn_done(&rx2);
    assert_eq!(done["stop_reason"], "end_turn", "{done}");
}

#[test]
fn a_second_send_queues_behind_the_running_turn_and_fires_next() {
    let (server, home) = serve("lock", "hang-until-file");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    let (status, first) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "go"})),
    );
    assert_eq!(status, 200, "{first}");
    let turn_id = first["turn_id"].as_str().expect("turn_id").to_string();

    // The hung child keeps the slot; the second send joins it instead of failing. `opencode` does
    // not steer, so the words are queued behind the turn — with a 202 a client can show as sent.
    let (status, second) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "hello again"})),
    );
    assert_eq!(status, 202, "a send during a turn is accepted: {second}");
    assert_eq!(second["status"], "queued", "{second}");
    assert_eq!(second["steered"], false, "{second}");
    assert_eq!(second["queued"], true, "{second}");
    assert_eq!(second["position"], 1, "{second}");
    assert_eq!(second["turn_id"], turn_id, "the words join the running turn: {second}");
    assert_eq!(second["session_id"], "harness-aria", "{second}");

    // The words are in the transcript the moment they are sent, marked with their place in line.
    let (status, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    // Three rows are drawn: the owner's words, the answer being written (empty until it speaks) and
    // the queued message. `total` is the store's count of rows with words in them, so the open answer
    // is not in it — the array is what the app paints, and that is what this asserts.
    assert_eq!(
        page["messages"].as_array().map(Vec::len),
        Some(3),
        "user row + open answer + queued message: {page}"
    );
    let messages = page["messages"].as_array().expect("messages");
    let queued = messages.last().expect("the queued row");
    assert_eq!(queued["role"], "user", "{page}");
    assert_eq!(queued["text"], "hello again", "{page}");
    assert_eq!(queued["queued"], 1, "the row says it is waiting: {page}");

    // Release the fixture, then cancel the first turn: the queued message must fire as the next
    // turn and answer normally, rather than being swallowed by the turn that did not finish.
    let workspace = home.join("bots").join("aria").join("harness").join("workspace");
    std::fs::create_dir_all(&workspace).ok();
    std::fs::write(workspace.join(".release_hang"), b"go").expect("release the fixture");

    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, cancelled) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/cancel"),
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["cancelled"], true, "{cancelled}");
    let (_, done) = wait_turn_done(&rx);
    assert_eq!(done["stop_reason"], "cancelled", "the agent ended the turn: {done}");

    let (seen, next) = wait_turn_done(&rx);
    assert_eq!(next["stop_reason"], "end_turn", "the queued message answers: {next}");
    assert_ne!(next["turn_id"], turn_id, "it is the next turn, not the cancelled one: {next}");
    let start = seen
        .iter()
        .find(|(name, value)| name == "message.start" && value["turn_id"] == next["turn_id"])
        .expect("the queued message's own message.start");
    assert_eq!(start.1["bot"], "aria");

    // One row per thing said: the queued words were claimed, not written a second time, and the
    // transcript reads ask → interrupted answer → the message → its answer.
    let (_, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(page["total"], 4, "{page}");
    let messages = page["messages"].as_array().expect("messages");
    let said: Vec<&str> = messages
        .iter()
        .filter_map(|row| row["text"].as_str())
        .collect();
    assert_eq!(
        said.iter().filter(|text| **text == "hello again").count(),
        1,
        "the queued words are one row, not two: {said:?}"
    );
    assert!(messages.iter().all(|row| row.get("queued").is_none()), "nothing is still waiting: {page}");
}

/// A bot-to-bot message into a **harness** bot is a real turn in that bot's own conversation, and
/// the words are a structured `bot-message` row on both sides — never a plain owner bubble.
///
/// The shape the apps draw comes from the row's participant columns (`bot_message` in the
/// transcript answer): `in` on the receiver with `from` = the sender, `out` on the sender with the
/// answer it gave. The agent reads the labelled sentence, the chat reads the bare words.
#[test]
fn a_bot_message_to_a_harness_bot_is_structured_on_both_sides() {
    let (server, home) = serve("bot-message", "turn");
    let server = server;
    write_binding(&home, "cody", r#"{"harness":"opencode"}"#);
    write_binding(&home, "atlas", r#"{"harness":"opencode"}"#);

    let (status, answer) = request(
        server.addr,
        "POST",
        "/v1/bots/cody/message",
        &server.token,
        Some(&serde_json::json!({
            "text": "standing change: bounded waits only",
            "from": "assistant",
            "from_profile": "atlas",
        })),
    );
    assert_eq!(status, 200, "a harness bot accepts a bot message: {answer}");
    assert_eq!(answer["delivered"], true, "{answer}");
    let reply = answer["reply"].as_str().unwrap_or_default().to_string();
    assert!(!reply.trim().is_empty(), "the harness answered: {answer}");

    // The receiver's chat: one structured `in` row (the sender's face and words), then its answer.
    let (status, page) = request(server.addr, "GET", "/v1/bots/cody/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    let messages = page["messages"].as_array().expect("messages");
    let incoming = messages
        .iter()
        .find(|row| row["kind"] == "bot-message")
        .expect("a structured bot-message row");
    assert_eq!(incoming["role"], "user", "it arrived as the receiver's user row: {incoming}");
    assert_eq!(incoming["bot_message"]["direction"], "in", "{incoming}");
    assert_eq!(incoming["bot_message"]["from"], "atlas", "{incoming}");
    assert_eq!(incoming["bot_message"]["to"], "cody", "{incoming}");
    assert_eq!(
        incoming["bot_message"]["text"], "standing change: bounded waits only",
        "bot_text is the words only: {incoming}"
    );
    assert!(
        incoming["text"].as_str().unwrap_or_default().starts_with("Assistant (atlas) → Cody: "),
        "the agent still reads the labelled sentence: {incoming}"
    );
    assert_eq!(
        messages.iter().filter(|row| row["role"] == "user" && row["kind"] != "bot-message").count(),
        0,
        "no plain owner bubble was written for the exchange: {page}"
    );
    assert!(
        messages.iter().any(|row| row["role"] == "assistant" && row["text"] == reply.as_str()),
        "the turn's answer is in the receiver's transcript: {page}"
    );

    // The sender's chat: the same exchange as one `out` row carrying the answer.
    let (status, page) = request(server.addr, "GET", "/v1/bots/atlas/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    let outgoing = page["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|row| row["kind"] == "bot-message")
        .expect("the sender's copy")
        .clone();
    assert_eq!(outgoing["role"], "assistant", "{outgoing}");
    assert_eq!(outgoing["bot_message"]["direction"], "out", "{outgoing}");
    assert_eq!(outgoing["bot_message"]["from"], "atlas", "{outgoing}");
    assert_eq!(outgoing["bot_message"]["to"], "cody", "{outgoing}");
    assert_eq!(
        outgoing["bot_message"]["text"], "standing change: bounded waits only",
        "{outgoing}"
    );
    assert_eq!(outgoing["bot_message"]["reply"], reply.as_str(), "{outgoing}");
}

#[test]
fn stop_is_addressed_to_the_bot_and_the_next_turn_spawns_a_fresh_child() {
    let log = scratch("stop-spawn-log").join("spawn.log");
    let log_text = log.to_string_lossy().to_string();
    let (server, home) = serve_with(
        "bot-stop",
        "hang-until-file",
        &[
            ("FAKE_ACP_SPAWN_LOG", log_text.as_str()),
            // No warm pool and no pre-warm: every turn is exactly one child, so the spawn log is
            // a count of turns rather than of pool churn.
            ("DUNE_HARNESS_WARM_IDLE", "0"),
        ],
    );
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "start something long"})),
    );
    assert_eq!(status, 200, "{accepted}");

    // No turn id in the request at all: Stop names the bot and ends whatever is running. This is
    // the exact press that used to 404 when an app had no `message.start` (or a stale one).
    let (status, stopped) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/stop",
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{stopped}");
    assert_eq!(stopped["stopped"], true, "the running turn is stopped: {stopped}");

    let (_, done) = wait_turn_done(&rx);
    assert_eq!(done["stop_reason"], "cancelled", "the turn ends as cancelled: {done}");

    // From here on the fake harness answers normally: the first turn hung because this file did
    // not exist yet, and the test releases it once the stopped turn is over.
    let workspace = home.join("bots").join("aria").join("harness").join("workspace");
    std::fs::create_dir_all(&workspace).ok();
    std::fs::write(workspace.join(".release_hang"), b"go").expect("release the fixture");

    // A cancelled child is never kept: the next message starts a second process, and the cancelled
    // turn was not retried (two spawns, not three).
    let rx2 = open_stream(server.addr, "aria", &server.token);
    let (status, again) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "fresh turn"})),
    );
    assert_eq!(status, 200, "a stopped bot accepts the next message: {again}");
    let (_, done2) = wait_turn_done(&rx2);
    assert_eq!(done2["stop_reason"], "end_turn", "{done2}");
    let spawns = std::fs::read_to_string(&log).unwrap_or_default();
    // The log also records the driver's `--version` / `models` probes; only an `acp` child is a
    // turn. Two of those — one cancelled, one fresh — is the promise.
    let turn_spawns = spawns
        .lines()
        .filter(|line| line.trim_end().ends_with("\"acp\""))
        .count();
    assert_eq!(
        turn_spawns, 2,
        "one child for the cancelled turn, one fresh child after it — no retry:\n{spawns}"
    );

    // And a Stop with nothing running is a 200 with a sentence, not the old 404.
    let (status, idle) = request(server.addr, "POST", "/v1/bots/aria/stop", &server.token, None);
    assert_eq!(status, 200, "{idle}");
    assert_eq!(idle["stopped"], false, "{idle}");
    assert_eq!(idle["reason"], "no_running_turn", "{idle}");
    assert!(idle["message"].as_str().unwrap_or("").contains("nothing to stop"), "{idle}");
}

#[test]
fn a_dead_harness_reports_an_error_and_the_next_send_respawns() {
    let (server, home) = serve("die", "die");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, _) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "this will die"})),
    );
    assert_eq!(status, 200);

    let (seen, done) = wait_turn_done(&rx);
    let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"error"), "a dead child is an error event: {names:?}");
    assert_eq!(done["code"], "harness_closed", "{done}");

    // The partial text the child streamed before dying stays in the transcript.
    let (_, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    let messages = page["messages"].as_array().expect("messages");
    let assistant = messages
        .iter()
        .find(|m| m["role"] == "assistant")
        .expect("the partial answer");
    let kept = assistant["text"].as_str().unwrap_or_default();
    assert!(
        !kept.is_empty(),
        "the words spoken before the death were kept: {assistant}"
    );
    assert!(
        kept.contains("Failed after") && kept.contains("Last seen"),
        "the dead turn's row says why and what it last saw: {assistant}"
    );

    // The bot is idle again: the next send respawns a fresh child and completes. The stream is
    // resumed from the last frame this client saw, exactly as an app's reconnect is — a *fresh*
    // stream with no id would be handed the turn that just ended (the ring's late-arrival window),
    // which is not what this test is about.
    let last_id = seen
        .last()
        .and_then(|(_, data)| data["__id"].as_str())
        .expect("the turn's frames are numbered")
        .to_string();
    // The SSE terminal frame describes the finished turn; the hub settles/releases its slot
    // immediately afterwards. Wait on the authoritative registry before requiring a fresh
    // (unqueued) POST, rather than racing a 202 during that short hand-off.
    wait_registry_idle(server.addr, &server.token, "aria");
    let rx2 = open_stream_from(server.addr, "aria", &server.token, Some(&last_id));
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "try again"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let (after, done) = wait_turn_done(&rx2);
    let names: Vec<&str> = after.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"message.done"), "the respawned child finished: {names:?}");
    assert_eq!(done["stop_reason"], "end_turn", "{done}");
}

/// A silent turn is not a mute spinner: the stream carries `turn.heartbeat` while it waits, and when
/// the idle window ends it the transcript keeps one row that says why and what was last seen.
#[test]
fn a_stalled_turn_heartbeats_then_leaves_one_reason_row() {
    let (server, home) = serve_with(
        "stall-row",
        "hang",
        &[
            ("DUNE_HARNESS_TURN_TIMEOUT", "2"),
            ("DUNE_TURN_HEARTBEAT_SECS", "1"),
        ],
    );
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "this one hangs"})),
    );
    assert_eq!(status, 200, "{accepted}");

    let (seen, done) = wait_turn_done(&rx);
    assert_eq!(done["code"], "harness_stalled", "{done}");
    let beats: Vec<&Value> = seen
        .iter()
        .filter(|(name, _)| name == "turn.heartbeat")
        .map(|(_, value)| value)
        .collect();
    assert!(
        !beats.is_empty(),
        "a two-second quiet turn published a heartbeat: {seen:?}"
    );
    assert_eq!(beats[0]["turn_id"], accepted["turn_id"], "{beats:?}");
    assert!(beats[0]["elapsed"].as_u64().is_some(), "{beats:?}");
    assert!(
        beats[0]["last"].as_str().is_some(),
        "a heartbeat names the last event kind: {beats:?}"
    );

    let (_, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(page["total"], 2, "user row + reason row: {page}");
    let reason = page["messages"][1]["text"].as_str().unwrap_or_default();
    assert!(
        reason.contains("Stopped after")
            && reason.contains("no output")
            && reason.contains("Last seen"),
        "a stalled turn says why in the transcript: {reason}"
    );
}

/// A bot with no binding has nowhere to run a turn. There is no engine to hand it to, so the send
/// is `404 no such bot` — not a proxy that cannot answer.
#[test]
fn a_bot_without_a_binding_is_no_such_bot() {
    let (server, home) = serve("no-binding", "turn");
    let server = server;
    // Deliberately no binding.json for "ghost".
    let (status, answer) = request(
        server.addr,
        "POST",
        "/v1/bots/ghost/messages",
        &server.token,
        Some(&serde_json::json!({"text": "is anyone there?"})),
    );
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["detail"], "no such bot", "{answer}");
    assert!(!home.join("bots").join("ghost").join("harness").join("binding.json").is_file());
    let _ = std::fs::remove_dir_all(&home);
}

/// The owner round trip over HTTP: the fake ACP child asks through `ask_owner` (and asks for a
/// permission), the test plays the owner's app — reading the `server_request` frame the apps
/// already render and posting the answer the apps already send — and the harness reads what the
/// owner said. The one request nobody answers is withdrawn after the bounded wait, and the turn
/// finishes instead of stalling.
#[test]
fn an_owner_request_crosses_http_and_the_answer_reaches_the_harness() {
    let (server, home) = serve("ask-owner", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief","model":null}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({ "text": "ASK_OWNER please" })),
    );
    assert_eq!(status, 200, "the send is accepted: {accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    // What the app answers, keyed by the card's headline — exactly the questions the fixture asks.
    let answers: Vec<(&str, Value)> = vec![
        ("delete the build directory", serde_json::json!({"choice": "once"})),
        ("which database?", serde_json::json!({"choice": "deny"})),
        ("the deploy needs the vault code", serde_json::json!({"answers": {"password": "s3cr3t-HTTP-ONLY"}})),
        // The agent's own permission request becomes the same card; allow-always is the option.
        ("write note.txt", serde_json::json!({"choice": "always"})),
    ];
    // This one is deliberately unanswered: the gateway must refuse after its bounded wait.
    let hangs = "this one hangs";

    let mut text = String::new();
    let mut requests: Vec<(String, String, Value)> = Vec::new();
    let mut cancels: Vec<Value> = Vec::new();
    let mut permission_decision: Option<Value> = None;
    let mut hung_id: Option<String> = None;

    loop {
        let Sse(name, value) = rx.recv_timeout(Duration::from_secs(45)).expect("an event");
        match name.as_str() {
            "message.delta" => {
                if let Some(chunk) = value["text"].as_str() {
                    text.push_str(chunk);
                }
            }
            "server_request" => {
                // The payload is the exact JSON-RPC request frame the apps answer.
                assert_eq!(value["jsonrpc"], "2.0", "a server request is a JSON-RPC request: {value}");
                let id = value["id"].as_str().expect("id").to_string();
                assert!(id.starts_with("srq-"), "the engine's id shape: {id}");
                assert_eq!(id.len(), 16, "{id}");
                let method = value["method"].as_str().expect("method").to_string();
                let prompt = value["params"]["prompt"].as_str().unwrap_or_default().to_string();
                requests.push((id.clone(), method.clone(), value["params"].clone()));

                if prompt == hangs {
                    hung_id = Some(id);
                    continue; // nobody answers this one
                }
                let Some((_, answer)) = answers.iter().find(|(p, _)| *p == prompt) else {
                    panic!("an unexpected owner request: {prompt:?} ({value})");
                };
                let (status, reply) = request(
                    server.addr,
                    "POST",
                    &format!("/v1/bots/aria/messages/{turn_id}/answer"),
                    &server.token,
                    Some(&serde_json::json!({ "id": id, "result": answer })),
                );
                assert_eq!(status, 200, "the app's answer is accepted: {reply}");
                assert_eq!(reply["answered"], true, "{reply}");
            }
            "request.cancel" => cancels.push(value.clone()),
            "approval" => permission_decision = Some(value["decision"].clone()),
            "error" => panic!("the turn failed: {value}"),
            "turn.idle" => break,
            _ => {}
        }
    }

    // 1. Five cards reached the app, each with the question the tool asked and the choices it
    //    offered; the permission card carries the agent's own buttons too.
    assert_eq!(requests.len(), 5, "{requests:?}");
    assert_eq!(requests[0].1, "approval");
    assert_eq!(requests[0].2["prompt"], "delete the build directory");
    assert_eq!(requests[0].2["choices"], serde_json::json!(["once", "deny"]));
    assert_eq!(requests[0].2["allow_permanent"], false, "a per-turn grant cannot honour always");
    assert_eq!(requests[1].1, "clarify");
    assert_eq!(requests[1].2["choices"], serde_json::json!(["staging", "production"]));
    assert_eq!(requests[1].2["detail"], "the deploy is waiting");
    assert_eq!(requests[2].1, "secret");
    assert_eq!(requests[3].1, "approval");
    assert_eq!(requests[3].2["prompt"], hangs);
    assert_eq!(requests[4].1, "approval");
    assert_eq!(requests[4].2["prompt"], "write note.txt");
    assert!(requests[4].2["acp_options"].as_array().is_some_and(|o| !o.is_empty()));

    // 2. The answers reached the harness, each in its own result shape.
    assert!(text.contains(r#""choice": "once"#), "allow-once did not come back: {text}");
    assert!(text.contains(r#""denied": true"#), "the deny was not a delivered answer: {text}");
    assert!(text.contains(r#""handle": "srq-"#), "the secret did not come back as a handle: {text}");
    assert!(!text.contains("s3cr3t-HTTP-ONLY"), "the secret reached the harness: {text}");
    assert!(text.contains("used:[«owner secret»]"), "the value was not redacted: {text}");
    assert!(text.contains("already-spent handle"), "a handle was spent twice: {text}");

    // 3. The permission bridge honoured allow-always with the agent's own option.
    assert_eq!(permission_decision, Some(serde_json::json!("always")), "{permission_decision:?}");
    assert!(text.contains("permission: always"), "{text}");

    // 4. The unanswered request was withdrawn — never a deny — and the turn carried on.
    assert!(text.contains("did not answer"), "the timeout was not reported: {text}");
    let hung_id = hung_id.expect("the unanswered request");
    assert_eq!(cancels.len(), 1, "{cancels:?}");
    assert_eq!(cancels[0]["id"], serde_json::json!(hung_id));
    assert_eq!(cancels[0]["method"], "approval");
    assert!(
        cancels[0]["reason"].as_str().unwrap_or_default().contains("timed out"),
        "{cancels:?}"
    );

    // 5. A late answer to the withdrawn card is refused: a stale card must not look like consent.
    let (status, reply) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/answer"),
        &server.token,
        Some(&serde_json::json!({ "id": hung_id, "result": {"choice": "once"} })),
    );
    assert_eq!(status, 409, "a stale answer is refused: {reply}");
}

// ---------------------------------------------------------------------------------------
// The host's approval setting is one setting for every harness
// ---------------------------------------------------------------------------------------

/// A signed-in harness root for a driver the fixture stands in for. The daemon refuses a turn on a
/// harness with no login, which this suite is not about.
fn sign_in_harness(home: &Path, driver: &str) {
    let root = home.join("harness").join(driver);
    std::fs::create_dir_all(&root).expect("harness dir");
    match driver {
        "omp" => {
            // omp keeps an encrypted agent store; the host's providers index is what says a login
            // exists, so a file that parses and a row are enough here.
            std::fs::write(root.join("agent.db"), "fake omp store").expect("omp store");
            std::fs::write(
                root.join("providers.json"),
                r#"{"providers":{"deepseek":{"mask":"sk-…","updated_at":0.0}}}"#,
            )
            .expect("providers index");
        }
        "dsh" => {
            std::fs::write(
                root.join(".credentials.yaml"),
                "DEEPSEEK_API_KEY: test-only\n",
            )
            .expect("dsh credentials");
        }
        "opencode" => {} // already written by `serve`
        other => panic!("no sign-in shape for {other}"),
    }
}

#[test]
fn allow_always_answers_the_permission_request_itself_on_every_harness() {
    for (driver, dialect, allowed) in [("omp", "omp", "allow-always"), ("dsh", "dsh", "approve-always")] {
        let (server, home) = serve_with(
            &format!("allow-always-{driver}"),
            "turn",
            &[("FAKE_ACP_PERMISSION", dialect)],
        );
        let server = server;
        write_binding(&home, "aria", &format!(r#"{{"harness":"{driver}","persona":"be brief","model":null}}"#));
        sign_in_harness(&home, driver);
        let (status, saved) = request(
            server.addr,
            "PUT",
            "/v1/bots/approvals",
            &server.token,
            Some(&serde_json::json!({"mode": "off"})),
        );
        assert_eq!(status, 200, "{driver}: {saved}");
        let (status, view) = request(server.addr, "GET", "/v1/bots/approvals", &server.token, None);
        assert_eq!(status, 200);
        assert_eq!(view["mode"], "off", "{driver}: {view}");
        assert_eq!(view["profiles"]["aria"], "off", "{driver}: {view}");
        assert_eq!(view["bots"], 1, "{driver}: {view}");

        let rx = open_stream(server.addr, "aria", &server.token);
        let (status, accepted) = request(
            server.addr,
            "POST",
            "/v1/bots/aria/messages",
            &server.token,
            Some(&serde_json::json!({"text": "allow everything please"})),
        );
        assert_eq!(status, 200, "{driver}: {accepted}");
        let mut text = String::new();
        let mut decision: Option<Value> = None;
        loop {
            let Sse(name, value) = rx.recv_timeout(Duration::from_secs(45)).expect("an event");
            match name.as_str() {
                "message.delta" => {
                    if let Some(chunk) = value["text"].as_str() {
                        text.push_str(chunk);
                    }
                }
                "server_request" => {
                    panic!("{driver}: the owner was shown a card with Allow always set: {value}")
                }
                "approval" => decision = Some(value.clone()),
                "error" => panic!("{driver}: the turn failed: {value}"),
                "turn.idle" => break,
                _ => {}
            }
        }
        // The child received the option id its own request advertised — omp's `allow-always`, dsh's
        // `approve-always` — never a token the host guessed, which is what left their prompts up.
        assert!(
            text.contains(&format!("permission: {allowed}")),
            "{driver}: {text}"
        );
        // And the app saw the decision, taken by the setting, with no card to answer.
        let decision = decision.unwrap_or_else(|| panic!("{driver}: the decision is app-visible"));
        assert_eq!(decision["decision"], serde_json::json!(allowed), "{decision}");
        assert_eq!(decision["decidedBy"], serde_json::json!("settings"), "{decision}");
    }
}

#[test]
fn a_mode_of_ask_still_raises_the_card_on_the_harness() {
    let (server, home) = serve_with(
        "ask-omp",
        "turn",
        &[("FAKE_ACP_PERMISSION", "omp")],
    );
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"omp","persona":"be brief","model":null}"#);
    sign_in_harness(&home, "omp");
    let (status, saved) = request(
        server.addr,
        "PUT",
        "/v1/bots/approvals",
        &server.token,
        Some(&serde_json::json!({"mode": "manual"})),
    );
    assert_eq!(status, 200, "{saved}");

    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "ask me please"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    let mut text = String::new();
    let mut card: Option<(String, Value)> = None;
    loop {
        let Sse(name, value) = rx.recv_timeout(Duration::from_secs(45)).expect("an event");
        match name.as_str() {
            "message.delta" => {
                if let Some(chunk) = value["text"].as_str() {
                    text.push_str(chunk);
                }
            }
            "server_request" => {
                let id = value["id"].as_str().expect("id").to_string();
                if value["params"]["prompt"] == serde_json::json!("write note.txt") {
                    card = Some((id.clone(), value["params"].clone()));
                    let (status, reply) = request(
                        server.addr,
                        "POST",
                        &format!("/v1/bots/aria/messages/{turn_id}/answer"),
                        &server.token,
                        Some(&serde_json::json!({"id": id, "result": {"choice": "always"}})),
                    );
                    assert_eq!(status, 200, "{reply}");
                }
            }
            "error" => panic!("the turn failed: {value}"),
            "turn.idle" => break,
            _ => {}
        }
    }
    // The card carried the omp dialect's own buttons, and the owner's `always` was mapped back to
    // the advertised id — not onto a token omp never offered.
    let (id, params) = card.expect("the permission card reached the app in ask mode");
    assert!(id.starts_with("srq-"), "{id}");
    let options = params["acp_options"].as_array().expect("options");
    assert!(options
        .iter()
        .any(|o| o["optionId"] == serde_json::json!("allow-always")), "{params}");
    assert!(text.contains("permission: allow-always"), "{text}");
}

#[test]
fn a_request_with_no_allow_option_falls_back_to_asking_the_owner() {
    let (server, home) = serve_with(
        "allow-fallback",
        "turn",
        &[("FAKE_ACP_PERMISSION", "reject-only")],
    );
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief","model":null}"#);
    let (status, _) = request(
        server.addr,
        "PUT",
        "/v1/bots/approvals",
        &server.token,
        Some(&serde_json::json!({"mode": "off"})),
    );
    assert_eq!(status, 200);

    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "nothing to allow here"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    let mut text = String::new();
    let mut card_seen = false;
    loop {
        let Sse(name, value) = rx.recv_timeout(Duration::from_secs(45)).expect("an event");
        match name.as_str() {
            "message.delta" => {
                if let Some(chunk) = value["text"].as_str() {
                    text.push_str(chunk);
                }
            }
            "server_request" => {
                // The request offered no allowance, so the setting cannot answer it honestly:
                // the owner is asked, and their `deny` is carried to the agent.
                card_seen = true;
                let id = value["id"].as_str().expect("id").to_string();
                let (status, reply) = request(
                    server.addr,
                    "POST",
                    &format!("/v1/bots/aria/messages/{turn_id}/answer"),
                    &server.token,
                    Some(&serde_json::json!({"id": id, "result": {"choice": "deny"}})),
                );
                assert_eq!(status, 200, "{reply}");
            }
            "error" => panic!("the turn failed: {value}"),
            "turn.idle" => break,
            _ => {}
        }
    }
    assert!(card_seen, "a request the setting cannot answer must ask the owner");
    assert!(text.contains("permission: deny"), "{text}");
    let log = std::fs::read_to_string(home.join("duned.log")).expect("duned log");
    assert!(log.contains("offered no allow"), "{log}");
}

// ---------------------------------------------------------------------------------------
// Reasoning is a stream of its own
// ---------------------------------------------------------------------------------------

/// The fake child's own marker for a thought chunk. A reply that contains it is a reply carrying
/// the model's reasoning, which is the leak this suite exists to catch.
const THOUGHT_MARKER: &str = "THOUGHT-";

fn event_text(events: &[(String, Value)], name: &str) -> String {
    events
        .iter()
        .filter(|(event, _)| event == name)
        .map(|(_, value)| value["text"].as_str().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("")
}

/// A driver that interleaves `agent_thought_chunk` with `agent_message_chunk` and `tool_call*`: the
/// reasoning gets its own event, and the answer — the deltas, `message.done`, the stored transcript
/// and the roster preview — is exactly the assistant text, with no reasoning folded in.
#[test]
fn reasoning_streams_beside_the_answer_and_never_into_it() {
    let (server, home) = serve("thought", "thought");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "count to five"})),
    );
    assert_eq!(status, 200, "the send is accepted: {accepted}");

    let (seen, done) = wait_turn_done(&rx);

    // 1. No delta carries reasoning, and the deltas together are the answer the child sent.
    let deltas = event_text(&seen, "message.delta");
    assert!(
        !deltas.contains(THOUGHT_MARKER),
        "reasoning was streamed as the reply: {deltas:?}"
    );
    assert_eq!(deltas, "1, 2, 3, 4, 5", "the answer, chunk for chunk: {seen:?}");

    // 2. The reasoning is still visible — on its own event, not hidden and not the answer.
    let thoughts = event_text(&seen, "message.thought");
    assert!(thoughts.contains("THOUGHT-ONE"), "no reasoning streamed: {seen:?}");
    assert!(thoughts.contains("THOUGHT-TWO"), "{thoughts}");
    assert!(thoughts.contains("THOUGHT-THREE"), "{thoughts}");

    // 2b. Every `tool.update` names the call, including the follow-up ACP sends without a title:
    // a client that attaches mid-call draws a row from it, and an unnamed row is "unknown tool"
    // (the owner's screenshot, 2026-12-06).
    let tool_frames: Vec<&Value> = seen
        .iter()
        .filter(|(name, _)| name == "tool.update")
        .map(|(_, value)| value)
        .collect();
    assert!(tool_frames.len() >= 2, "the open and the close both stream: {seen:?}");
    for frame in &tool_frames {
        assert_eq!(frame["title"], "fake count", "a tool frame lost its title: {frame}");
        assert_eq!(frame["kind"], "read", "a tool frame lost its kind: {frame}");
    }

    // 3. The turn's final text is exactly what the model said, with no coalescing.
    assert_eq!(done["stop_reason"], "end_turn", "{done}");
    assert_eq!(done["text"], "1, 2, 3, 4, 5", "the completion is the answer: {done}");

    // 4. The transcript the apps load holds the user's words and the answer, nothing else.
    let (status, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 2, "one user row, one assistant row: {page}");
    let rows = page["messages"].as_array().expect("messages");
    assert_eq!(rows[0]["role"], "user");
    assert_eq!(rows[0]["text"], "count to five");
    assert_eq!(rows[1]["role"], "assistant");
    assert_eq!(rows[1]["text"], "1, 2, 3, 4, 5", "the stored answer: {page}");
    assert!(
        !page.to_string().contains(THOUGHT_MARKER),
        "reasoning reached the stored transcript: {page}"
    );

    // 5. The roster's `last` line is the answer too — never the reasoning.
    let (status, previews) = request(server.addr, "GET", "/v1/bots/previews", &server.token, None);
    assert_eq!(status, 200, "{previews}");
    let last = &previews["previews"]["aria"];
    assert_eq!(last["role"], "assistant", "{previews}");
    assert_eq!(last["text"], "1, 2, 3, 4, 5", "the roster preview: {previews}");
    assert!(
        !previews.to_string().contains(THOUGHT_MARKER),
        "reasoning reached the roster preview: {previews}"
    );
}

/// A turn that only thinks: no `agent_message_chunk` at all before `end_turn`. There is no answer to
/// report, so the turn says so (an `error`) and leaves a one-line reason row in place of the empty
/// assistant bubble; the reasoning is never promoted into a reply.
#[test]
fn a_thought_only_turn_is_reported_as_no_reply_not_as_an_answer() {
    let (server, home) = serve("thought-only", "thought-only");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "count to five"})),
    );
    assert_eq!(status, 200, "the send is accepted: {accepted}");

    let (seen, done) = wait_turn_done(&rx);
    let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();

    // 1. The child did think, and that reasoning streamed on its own event.
    assert!(event_text(&seen, "message.thought").contains("THOUGHT-ONLY-1"), "{seen:?}");
    // 2. It was never the reply: no delta, and no `message.done` claiming one.
    assert_eq!(event_text(&seen, "message.delta"), "", "no answer was sent: {seen:?}");
    assert!(!names.contains(&"message.done"), "an empty turn has no completion: {names:?}");
    // 3. The turn reported the truth instead.
    assert_eq!(done["code"], "harness_no_reply", "{done}");
    assert!(
        !done.to_string().contains(THOUGHT_MARKER),
        "reasoning was reported as the answer's error text: {done}"
    );

    // 4. The empty assistant bubble is gone, but the turn is not silent: the row that was opened is
    //    finished with a one-line reason, so the transcript says what happened.
    let (status, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 2, "the reason row replaced the empty answer: {page}");
    assert_eq!(page["messages"][0]["role"], "user");
    assert_eq!(page["messages"][1]["role"], "assistant");
    let reason = page["messages"][1]["text"].as_str().unwrap_or_default();
    assert!(
        reason.contains("Failed after") && reason.contains("Last seen"),
        "the no-reply turn says why: {reason}"
    );
    assert!(!page.to_string().contains(THOUGHT_MARKER), "{page}");

    // 5. The roster's `last` is the reason row, never the reasoning.
    let (status, previews) = request(server.addr, "GET", "/v1/bots/previews", &server.token, None);
    assert_eq!(status, 200, "{previews}");
    assert_eq!(previews["previews"]["aria"]["role"], "assistant", "{previews}");
    assert!(
        previews["previews"]["aria"]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("Failed after"),
        "the roster shows the reason, not a silent turn: {previews}"
    );
    assert!(
        !previews.to_string().contains(THOUGHT_MARKER),
        "reasoning reached the roster preview: {previews}"
    );

    // 6. The bot is idle: the refused answer released it, so the next send is accepted.
    let (status, again) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "still there?"})),
    );
    assert_eq!(status, 200, "a no-reply turn releases the bot: {again}");
}

/// The conversation capabilities over the real binary: the persona and a named document reach a turn,
/// a compaction folds the older rows into a summary without losing one, and a reset archives the
/// transcript and leaves the bot with an empty conversation the roster shows.
#[test]
fn the_conversation_capabilities_work_against_a_real_turn() {
    let (server, home) = serve("conversation", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);

    // The instructions panel: a new persona, and a named document behind it.
    let (status, persona) = request(
        server.addr,
        "PUT",
        "/v1/bots/aria/instructions",
        &server.token,
        Some(&serde_json::json!({"text": "You are Nova. Be brief."})),
    );
    assert_eq!(status, 200, "{persona}");
    assert_eq!(persona["persona"]["text"], "You are Nova. Be brief.");
    let (status, document) = request(
        server.addr,
        "PUT",
        "/v1/bots/aria/instructions/house-style",
        &server.token,
        Some(&serde_json::json!({"text": "Always answer in French."})),
    );
    assert_eq!(status, 200, "{document}");
    let (status, listed) = request(
        server.addr,
        "GET",
        "/v1/bots/aria/instructions",
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["persona"]["text"], "You are Nova. Be brief.");
    assert_eq!(listed["count"], 1);

    // A turn reads both: the fake agent echoes what it was prompted with, so the echo is the proof.
    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "what is the plan"})),
    );
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(
        accepted["steerable"], false,
        "opencode has not been seen to queue a mid-turn prompt"
    );
    let (_, done) = wait_turn_done(&rx);
    let reply = done["text"].as_str().unwrap_or_default();
    assert!(reply.contains("You are Nova."), "the persona reached the turn: {reply}");
    assert!(reply.contains("Always answer in French."), "the document reached the turn: {reply}");
    assert!(
        !reply.contains("be brief."),
        "the old persona is gone from what the turn reads: {reply}"
    );

    // A compaction: the driver summarises, the rows stay, the context changes.
    let (status, compressed) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/conversation/compress",
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{compressed}");
    assert_eq!(compressed["total"], 2);
    assert_eq!(compressed["folded"], 1, "the question folded, the answer stayed: {compressed}");
    assert_eq!(compressed["kept"], 1);
    assert!(
        compressed["summary"].as_str().unwrap_or_default().len() > 10,
        "the driver's summary is the new base context: {compressed}"
    );
    let (status, after) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{after}");
    assert_eq!(after["total"], 2, "every original row is still in the transcript: {after}");
    assert_eq!(after["messages"].as_array().map(Vec::len), Some(2), "{after}");

    // A steer mid-turn reaches the running turn, and its refusal names the driver.
    let (status, steered) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages/turn-not-running/steer",
        &server.token,
        Some(&serde_json::json!({"text": "no, the other file"})),
    );
    assert_eq!(status, 404, "no turn is running: {steered}");

    // A rename lives beside the conversation and shows on the roster.
    let (status, renamed) = request(
        server.addr,
        "PATCH",
        "/v1/bots/aria/conversation",
        &server.token,
        Some(&serde_json::json!({"title": "Plan talk", "hidden": false})),
    );
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(renamed["conversation"]["title"], "Plan talk");
    let (status, roster) = request(server.addr, "GET", "/v1/bots", &server.token, None);
    assert_eq!(status, 200, "{roster}");
    let row = roster["bots"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["bot"] == "aria"))
        .expect("aria is on the roster");
    assert_eq!(row["title"], "Plan talk");
    assert_eq!(row["session_id"], renamed["conversation"]["session_id"]);

    // A reset: the transcript is archived (not deleted) and the bot starts empty.
    let (status, reset) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/conversation/reset",
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{reset}");
    assert_eq!(reset["status"], "fresh");
    assert_eq!(reset["archived"]["messages"], 2, "{reset}");
    assert_ne!(reset["session_id"], reset["archived"]["session_id"]);
    assert_eq!(reset["roster"]["last"], Value::Null, "the roster preview follows: {reset}");
    let (status, fresh) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{fresh}");
    assert_eq!(fresh["total"], 0, "the new conversation has no rows: {fresh}");
    assert_eq!(fresh["session_id"], reset["session_id"]);

    let (status, archived) = request(
        server.addr,
        "GET",
        "/v1/bots/aria/conversation/archived",
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{archived}");
    assert_eq!(archived["count"], 1);
    assert_eq!(archived["archived"][0]["messages"], 2);
    assert_eq!(archived["archived"][0]["title"], "Plan talk");
    assert!(archived["archived"][0]["first_at"].as_f64().is_some());
    assert!(archived["archived"][0]["last_at"].as_f64().is_some());
}

// ---------------------------------------------------------------------------------------------
// Latency: a late subscriber, a resume by id, a heartbeat, and the warm child it all rides on
// ---------------------------------------------------------------------------------------------

/// Read the daemon's own log (its stderr), waiting for a line that matches.
fn wait_for_log(home: &Path, needle: &str, within: Duration) -> String {
    let path = home.join("duned.log");
    let deadline = std::time::Instant::now() + within;
    loop {
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        if let Some(line) = text.lines().find(|line| line.contains(needle)) {
            return line.to_string();
        }
        if std::time::Instant::now() > deadline {
            panic!("no log line containing {needle:?} within {within:?}; log was:\n{text}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Every `duned turn …` line the daemon has written so far.
fn turn_lines(home: &Path) -> Vec<String> {
    std::fs::read_to_string(home.join("duned.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with("duned turn "))
        .map(str::to_string)
        .collect()
}

/// A field out of a `key=value` log line.
fn field(line: &str, key: &str) -> String {
    line.split_whitespace()
        .find_map(|part| part.strip_prefix(&format!("{key}=")))
        .unwrap_or_default()
        .to_string()
}

/// The app's 15-second dial, in one test: the turn is sent **before** any stream exists, and the
/// subscriber that arrives mid-turn still gets it — `message.start` and every delta that was
/// published with nobody attached — then the live frames. Before the ring, those frames were dropped
/// and the app waited on nothing at all.
///
/// The child hangs after its first chunk (`FAKE_ACP_MODE=hang`), so "mid-turn" is a fact of the test
/// rather than a race: the turn cannot end before the late subscriber has attached.
#[test]
fn a_subscriber_that_arrives_mid_turn_is_handed_the_turn_it_missed() {
    let (server, home) = serve("replay-mid", "hang");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    // No stream yet: this is the client whose dial takes seconds.
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "late"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();
    // Let the turn run into the daemon's ring with nobody listening.
    std::thread::sleep(Duration::from_millis(400));

    let rx = open_stream(server.addr, "aria", &server.token);
    // The replayed `message.start` and the delta are already on the wire; end the turn so the
    // stream terminates and the assertion below has a stable set of frames.
    let (status, cancelled) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/cancel"),
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{cancelled}");
    let seen = drain_until(&rx, "turn.idle");
    let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names.first(), Some(&"message.start"), "the turn is replayed from its start: {names:?}");
    assert!(names.contains(&"message.delta"), "and the deltas it missed: {names:?}");
    let start = seen.first().expect("a frame").1.clone();
    assert_eq!(start["turn_id"], turn_id, "the replayed start names the running turn: {start}");
    assert!(
        seen.iter().any(|(name, data)| name == "message.done" && data["turn_id"] == turn_id),
        "the turn ends on the stream it was replayed into: {names:?}"
    );
    // Every frame is numbered, and the numbers are dense from 1 — that is what `Last-Event-ID` is.
    let ids: Vec<u64> = seen
        .iter()
        .filter_map(|(_, data)| data["__id"].as_str().and_then(|id| id.parse().ok()))
        .collect();
    assert_eq!(ids.len(), seen.len(), "every frame carries an id: {names:?}");
    assert_eq!(ids.first(), Some(&1), "the replay starts at the turn's first frame");
    for pair in ids.windows(2) {
        assert_eq!(pair[1], pair[0] + 1, "ids are dense and in order: {ids:?}");
    }
}

/// A stream that ends mid-turn is resumed, not restarted: `Last-Event-ID` says where the client
/// stopped, and the dial delivers everything after it — no second `message.start`, no gap.
#[test]
fn a_reconnect_resumes_from_last_event_id() {
    let (server, home) = serve("replay-resume", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, _) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "split"})),
    );
    assert_eq!(status, 200);

    // Read until the first delta, then drop the socket — the stream "closed" mid-turn.
    let mut last_id = String::new();
    let mut first_start = -1i64;
    loop {
        let event = rx.recv_timeout(Duration::from_secs(30)).expect("a frame");
        if event.0 == "message.start" && first_start < 0 {
            first_start = event.1["__id"].as_str().and_then(|id| id.parse().ok()).unwrap_or(-1);
        }
        if let Some(id) = event.1["__id"].as_str() {
            last_id = id.to_string();
        }
        if event.0 == "message.delta" {
            break;
        }
    }
    let resumed_at: u64 = last_id.parse().expect("an id to resume from");
    assert!(first_start == 1, "the turn started at id 1, saw {first_start}");

    let rx2 = open_stream_from(server.addr, "aria", &server.token, Some(&last_id));
    let seen = drain_until(&rx2, "turn.idle");
    let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
    assert!(
        !names.contains(&"message.start"),
        "a resume must not replay the frames the client already has: {names:?}"
    );
    assert!(names.contains(&"message.done"), "and it must carry the rest of the turn: {names:?}");
    let first = seen
        .first()
        .and_then(|(_, data)| data["__id"].as_str())
        .and_then(|id| id.parse::<u64>().ok())
        .expect("an id on the first resumed frame");
    assert_eq!(first, resumed_at + 1, "the resume picks up exactly after the last id seen");
}

/// An idle stream says it is alive: a comment line arrives on the heartbeat interval, so a client
/// can tell "quiet" from "dead" without re-dialling.
#[test]
fn an_idle_stream_carries_a_heartbeat_comment() {
    // One second instead of ten: the contract is the same, the test does not wait for it.
    let (server, home) = serve_with("heartbeat", "turn", &[("DUNE_EVENTS_HEARTBEAT", "1")]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    let rx = open_stream(server.addr, "aria", &server.token);
    // Nothing published, nothing running: the only thing on the stream is the heartbeat. Two of
    // them, so this is a repeating comment and not a one-off from the first flush.
    for n in 0..2 {
        loop {
            match rx.recv_timeout(Duration::from_secs(6)) {
                Ok(event) if event.0 == ":comment" => break,
                Ok(_) => continue,
                Err(error) => panic!("idle stream carried no heartbeat #{n}: {error}"),
            }
        }
    }
}

/// The second message to a bot does not pay for the first message's session: the child stays, the
/// session stays, and the next prompt goes to the one that is open. The fake child reports how many
/// `session/new` calls it has seen, so this is not inferred from a timer — `new#1 prompt#2` is the
/// same session answering twice.
#[test]
fn a_second_turn_reuses_the_warm_child_and_the_live_session() {
    let (server, home) = serve("warm", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (_, first) = send_and_wait(server.addr, &server.token, "alphaword", &rx);
    assert!(first["text"].as_str().unwrap_or_default().contains("session: new#1 prompt#1"),
            "the first turn opened the session: {first}");

    let (_, second) = send_and_wait(server.addr, &server.token, "betaword", &rx);
    assert!(
        second["text"].as_str().unwrap_or_default().contains("session: new#1 prompt#2"),
        "the second turn prompted the session it found, and did not open another: {second}"
    );

    // The line is written when the turn ends; wait for it rather than racing the socket close.
    wait_for_log(&home, "child=warm", Duration::from_secs(5));
    let lines = turn_lines(&home);
    assert_eq!(lines.len(), 2, "one line per turn: {lines:?}");
    // The **first** turn may already be warm: dialling the events stream is what the apps do, and it
    // pre-warms the bot (see `a_used_bot_starts_at_the_prompt…` for the cold path, which is the same
    // daemon with no stream open yet). What this test is about is the second turn.
    assert_eq!(field(&lines[1], "child"), "warm", "{}", lines[1]);
    assert_eq!(field(&lines[1], "session_reuse"), "true", "{}", lines[1]);
    assert_eq!(field(&lines[1], "spawn_ms"), "0", "no process was spawned: {}", lines[1]);
    assert_eq!(field(&lines[1], "initialize_ms"), "0", "no initialize round trip: {}", lines[1]);
    assert_eq!(field(&lines[1], "session_new_ms"), "0", "no session/new: {}", lines[1]);
    // The fixture answers with the prompt it was handed, so the answer *is* what the turn sent. The
    // transcript must not be re-sent, which is what this reads: this turn's words present, the
    // first turn's absent. (The standing block is in neither: it went with the session's first
    // prompt — `prompt_delivery`.)
    let sent = second["text"].as_str().unwrap_or_default();
    assert!(sent.contains("fake: starting:"), "the answer is the fixture's: {second}");
    assert!(sent.contains("betaword"), "this turn's words reached the agent: {second}");
    assert!(
        !sent.contains("alphaword"),
        "the transcript was re-sent into the live session: {second}"
    );
    assert!(
        field(&lines[1], "first_token_ms") != "-",
        "the turn reports when the model first spoke: {}",
        lines[1]
    );
}

/// The standing block — identity, fleet rules, documents, memory — is delivered to a session **once**,
/// and again only when a document changed. Before 0.11.30 it travelled with every turn, so a live
/// session accumulated one 10–15k-character copy per turn, the provider re-read all of them, and one
/// conversation reached 303,853 input tokens for a single turn (measured 2026-12-08).
///
/// The fixture answers with the prompt it was handed, so "was the block in this turn's prompt" is
/// read off the answer rather than inferred from a log.
#[test]
fn the_standing_block_is_delivered_once_and_again_when_a_document_changes() {
    let (server, home) = serve("block", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let instructions = home.join("bots/aria/harness/instructions");
    std::fs::create_dir_all(&instructions).expect("instructions dir");
    std::fs::write(instructions.join("memory.md"), "MEMORY-ONE").expect("memory");
    let rx = open_stream(server.addr, "aria", &server.token);

    let (_, first) = send_and_wait(server.addr, &server.token, "firstword", &rx);
    let sent = first["text"].as_str().unwrap_or_default();
    assert!(sent.contains("## Fleet rules"), "the session's first prompt carries the block: {first}");
    assert!(sent.contains("MEMORY-ONE"), "and the bot's documents with it: {first}");

    let (_, second) = send_and_wait(server.addr, &server.token, "secondword", &rx);
    let sent = second["text"].as_str().unwrap_or_default();
    assert!(sent.contains("secondword"), "the turn's own words still travel: {second}");
    assert!(
        !sent.contains("## Fleet rules") && !sent.contains("MEMORY-ONE"),
        "the block was sent into a session that already holds it: {second}"
    );

    // An edited document is a different block, and the PUT's promise is that the *next* message sees
    // it — not that it waits for a fresh session.
    std::fs::write(instructions.join("memory.md"), "MEMORY-TWO").expect("memory edit");
    let (_, third) = send_and_wait(server.addr, &server.token, "thirdword", &rx);
    let sent = third["text"].as_str().unwrap_or_default();
    assert!(sent.contains("MEMORY-TWO"), "the edit reached the live session: {third}");
    assert!(sent.contains("## Fleet rules"), "the block travels with it, whole: {third}");

    // The record is the bot's own, beside the binding, and holds no prompt text.
    let record = home.join("bots/aria/harness/prompt-delivery.json");
    let text = std::fs::read_to_string(&record).expect("delivery record");
    assert!(text.contains("session"), "one entry per session: {text}");
    assert!(!text.contains("MEMORY-TWO"), "the record names sessions, never documents: {text}");
}

/// With pooling off, every turn is cold and every turn opens its own session — the old behaviour,
/// kept reachable so the saving is a choice rather than a rewrite.
#[test]
fn pooling_off_spawns_a_child_and_a_session_for_every_turn() {
    let (server, home) = serve_with("cold", "turn", &[("DUNE_HARNESS_WARM_IDLE", "0")]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (_, first) = send_and_wait(server.addr, &server.token, "first", &rx);
    let (_, second) = send_and_wait(server.addr, &server.token, "second", &rx);
    assert!(first["text"].as_str().unwrap_or_default().contains("session: new#1 prompt#1"));
    assert!(
        second["text"].as_str().unwrap_or_default().contains("session: new#1 prompt#1"),
        "a fresh child means a fresh session: {second}"
    );

    let lines = turn_lines(&home);
    assert_eq!(lines.len(), 2, "{lines:?}");
    for line in &lines {
        assert_eq!(field(line, "child"), "cold", "{line}");
        assert_eq!(field(line, "session_reuse"), "false", "{line}");
    }
}

/// Every line of the daemon's log that contains `needle`.
fn log_lines(home: &Path, needle: &str) -> Vec<String> {
    std::fs::read_to_string(home.join("duned.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(needle))
        .map(str::to_string)
        .collect()
}

/// `POST /v1/bots/{bot}/prewarm` — no body, the answer names what happened.
fn prewarm(port: u16, token: &str, bot: &str) -> (u16, Value) {
    request(port, "POST", &format!("/v1/bots/{bot}/prewarm"), token, None)
}

/// Every line of the fixture's spawn log — one line per child process the daemon started. The path
/// is relative, so the fixture writes it into the child's own workspace.
fn spawn_lines(home: &Path) -> Vec<String> {
    std::fs::read_to_string(home.join("bots/aria/harness/workspace/spawns.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// `POST …/messages` and wait for the turn to end, without needing an events stream.
fn send_until_idle(port: u16, token: &str, bot: &str, text: &str) {
    let (status, accepted) = request(
        port,
        "POST",
        &format!("/v1/bots/{bot}/messages"),
        token,
        Some(&serde_json::json!({ "text": text })),
    );
    assert_eq!(status, 200, "{accepted}");
    wait_registry_idle(port, token, bot);
}

/// The registry, not the SSE hand-off, tells a test when a new send can claim the slot.
fn wait_registry_idle(port: u16, token: &str, bot: &str) {
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        let (status, turn) = request(port, "GET", &format!("/v1/bots/{bot}/turn"), token, None);
        assert_eq!(status, 200, "{turn}");
        if turn["running"] == false {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the turn never ended: {turn}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// ACP's `session/load` streams the whole conversation back as `session/update` notifications and
/// only then answers. Those frames are history the transcript already holds; the turn that follows
/// must not inherit them as its own words (which would repaint an old answer as the new one, and
/// leave it in the stored row).
#[test]
fn a_loaded_session_replays_history_without_writing_it_into_the_new_answer() {
    // `loadSession` advertised, pooling off: the second turn is a cold child, the only path that
    // calls `session/load`. The fixture replays a conversation first, exactly as ACP requires.
    let (server, home) = serve_with(
        "load-replay",
        "turn",
        &[
            ("FAKE_ACP_LOAD", "1"),
            ("DUNE_HARNESS_WARM_IDLE", "0"),
            ("FAKE_ACP_SPAWN_LOG", "spawns.log"),
        ],
    );
    let server = server;
    // `omp` (not `opencode`): the resume id is only stored for a driver whose table says it can
    // load a session, and opencode's does not — the agent's advertised `loadSession` alone is what
    // `drive` checks before it *asks*, not what the turn stores.
    write_binding(&home, "aria", r#"{"harness":"omp","persona":"be brief"}"#);
    sign_in_harness(&home, "omp");

    send_until_idle(server.addr, &server.token, "aria", "alphaword");
    let rx = open_stream(server.addr, "aria", &server.token);
    send_until_idle(server.addr, &server.token, "aria", "betaword");
    let seen = drain_until(&rx, "turn.idle");

    // The load happened — otherwise the rest of this test proves nothing.
    let spawns = spawn_lines(&home);
    assert!(
        spawns.iter().any(|line| line.contains(" load fake-session-1")),
        "the second turn did not call `session/load`: {spawns:?}"
    );

    // Replayed history is not this turn's answer: neither a delta nor the final text.
    for (name, value) in &seen {
        if name == "message.delta" || name == "message.done" {
            let text = value["text"].as_str().unwrap_or_default();
            assert!(
                !text.contains("REPLAYED-ASSISTANT"),
                "history was painted as the new answer ({name}): {text}"
            );
        }
    }
    let (status, page) = request(
        server.addr,
        "GET",
        "/v1/bots/aria/messages?limit=10",
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{page}");
    let assistants: Vec<&Value> = page["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|row| row["role"] == "assistant")
        .collect();
    assert_eq!(assistants.len(), 2, "{page}");
    let second = assistants[1]["text"].as_str().unwrap_or_default();
    assert!(
        !second.contains("REPLAYED-ASSISTANT"),
        "the new answer carries old words: {second}"
    );
    assert!(
        second.contains("fake: starting:"),
        "the turn's own answer is what the fixture answered: {second}"
    );
    assert!(
        !second.contains("alphaword"),
        "the loaded session's turn carries the transcript as well: {second}"
    );
}

/// Two sends, one child: the second turn is handed the parked child *and its live session*, so the
/// daemon reports `child=warm session_reuse=true` and a `to_prompt_ms` that is the host's own cost
/// only — which is what "the turn starts at the prompt" means.
#[test]
fn a_second_turn_pays_nothing_before_the_prompt_and_no_second_child_is_spawned() {
    let (server, home) = serve_with("warm-path", "turn", &[(
        "FAKE_ACP_SPAWN_LOG",
        "spawns.log",
    )]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);

    send_until_idle(server.addr, &server.token, "aria", "one");
    wait_for_log(&home, "child=cold", Duration::from_secs(10));
    send_until_idle(server.addr, &server.token, "aria", "two");
    wait_for_log(&home, "child=warm", Duration::from_secs(10));

    let turns = turn_lines(&home);
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(field(&turns[0], "child"), "cold", "the first turn had nothing to claim");
    assert_eq!(field(&turns[1], "child"), "warm", "{}", turns[1]);
    assert_eq!(field(&turns[1], "session_reuse"), "true", "{}", turns[1]);
    for stage in ["spawn_ms", "initialize_ms", "session_new_ms"] {
        assert_eq!(field(&turns[1], stage), "0", "a warm turn pays none of it: {}", turns[1]);
    }
    // The number the owner feels: how long the host held the turn before the model had it.
    let to_prompt: u64 = field(&turns[1], "to_prompt_ms").parse().expect("to_prompt_ms");
    assert!(to_prompt <= 50, "a warm turn reaches the prompt at once: {}", turns[1]);

    // One process for two turns — the guard against a pool that would spawn its way to "warm".
    let spawns = spawn_lines(&home);
    assert_eq!(spawns.len(), 1, "one child for the whole conversation: {spawns:?}");
}

/// A send that arrives while a pre-warm is still opening the bot must **wait for it**, not open a
/// second child: the app dials the events stream and then taps send, so this is the common case.
#[test]
fn a_send_during_a_prewarm_waits_for_it_instead_of_spawning_a_second_child() {
    let (server, home) = serve_with("prewarm-race", "turn", &[(
        "FAKE_ACP_SPAWN_LOG",
        "spawns.log",
    )]);
    let addr = server.addr;
    let token = server.token.clone();
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);

    let warming = {
        let token = token.clone();
        std::thread::spawn(move || prewarm(addr, &token, "aria"))
    };
    // Give the pre-warm the head start a stream dial gives it, then send into it.
    std::thread::sleep(Duration::from_millis(40));
    send_until_idle(addr, &token, "aria", "hello");
    let (status, warmed) = warming.join().expect("prewarm thread");
    assert_eq!(status, 200, "{warmed}");

    let spawns = spawn_lines(&home);
    assert_eq!(spawns.len(), 1, "the turn took the pre-warm's child: {spawns:?}");
    let turns = turn_lines(&home);
    assert_eq!(turns.len(), 1, "{turns:?}");
    assert_eq!(field(&turns[0], "child"), "warm", "{}", turns[0]);
}

/// What the app is told while it waits: `queued` → `sent` → `thinking`, before any word of the
/// answer. This is the whole honest-wait contract — the stream used to be `message.start` and then
/// nothing at all until the first delta.
#[test]
fn the_stream_says_what_the_turn_is_waiting_for() {
    let (server, home) = serve("stage", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (seen, done) = send_and_wait(server.addr, &server.token, "hello", &rx);
    assert_eq!(done["stop_reason"], "end_turn", "{done}");

    let stages: Vec<String> = seen
        .iter()
        .filter(|(name, _)| name == "turn.stage")
        .map(|(_, value)| value["stage"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(
        stages,
        vec!["queued", "sent", "thinking"],
        "one frame per stage, in the order they happen: {seen:?}"
    );
    // `queued` carries the fact that decides whether the wait is a second or ten.
    let queued = seen
        .iter()
        .find(|(name, value)| name == "turn.stage" && value["stage"] == "queued")
        .map(|(_, value)| value.clone())
        .expect("a queued frame");
    assert!(
        matches!(
            queued["child"].as_str(),
            Some("warm") | Some("cold") | Some("opening")
        ),
        "a queued turn names what is about to answer it: {queued}"
    );
    assert_eq!(queued["turn_id"], done["turn_id"], "{queued}");

    // The stage the composer needs — "the prompt is with the model" — lands before any answer
    // text, which is the whole point: 28–41 s of silence used to read as a hung app.
    let sent_at = seen
        .iter()
        .position(|(name, value)| name == "turn.stage" && value["stage"] == "sent")
        .expect("a sent frame");
    let first_delta = seen
        .iter()
        .position(|(name, _)| name == "message.delta")
        .expect("a delta");
    assert!(sent_at < first_delta, "`sent` precedes the answer: {seen:?}");
}

// ---------------------------------------------------------------------------------------------
// Pre-warm: the session is opened before the owner types
// ---------------------------------------------------------------------------------------------

/// Opening a conversation (the apps' `POST …/prewarm`) parks a child *and its session*, and the
/// message that follows pays neither: it is the first turn of its conversation and still reports
/// `child=warm session_reuse=true spawn_ms=0 initialize_ms=0 session_new_ms=0`.
///
/// The second call is the idempotence contract: same bot, still parked, nothing spawned — proved by
/// the daemon's own log holding exactly one `warm=warmed` line, not by a timer.
#[test]
fn a_prewarm_opens_the_session_and_the_first_send_pays_nothing_for_it() {
    let (server, home) = serve("prewarm", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);

    let (status, warmed) = prewarm(server.addr, &server.token, "aria");
    assert_eq!(status, 200, "{warmed}");
    assert_eq!(warmed["bot"], "aria", "{warmed}");
    assert_eq!(warmed["status"], "warmed", "{warmed}");
    assert_eq!(warmed["alreadyWarm"], false, "{warmed}");
    assert_eq!(warmed["conversation"], "harness-aria", "{warmed}");
    assert!(
        !warmed["session"].as_str().unwrap_or_default().is_empty(),
        "the session it parked is named in the answer: {warmed}"
    );
    // The three stages a cold turn pays, reported as what the pre-warm cost instead.
    for stage in ["spawnMs", "initializeMs", "sessionNewMs", "totalMs"] {
        assert!(warmed[stage].as_u64().is_some(), "the answer reports {stage}: {warmed}");
    }

    let (status, again) = prewarm(server.addr, &server.token, "aria");
    assert_eq!(status, 200, "an idempotent call is not an error: {again}");
    assert_eq!(again["status"], "already_warm", "{again}");
    assert_eq!(again["alreadyWarm"], true, "{again}");
    // …and it names the session that is already open. A repeat that answers an empty `session`
    // cannot be told from a fresh one, in a log or by a client.
    assert_eq!(
        again["session"], warmed["session"],
        "the repeat answers the session the first call opened: {again}"
    );

    let spawned = log_lines(&home, "duned prewarm ")
        .into_iter()
        .filter(|line| line.contains("warm=warmed"))
        .count();
    assert_eq!(spawned, 1, "two calls, one child: {:?}", log_lines(&home, "duned prewarm "));

    // The first message of the conversation, after the pre-warm: no process, no initialize, no
    // session/new — and it is still the session that was opened, `new#1 prompt#1`.
    let rx = open_stream(server.addr, "aria", &server.token);
    let (_, done) = send_and_wait(server.addr, &server.token, "hello", &rx);
    let text = done["text"].as_str().unwrap_or_default();
    assert!(text.contains("session: new#1 prompt#1"), "{done}");
    assert_eq!(done["stop_reason"], "end_turn", "{done}");

    wait_for_log(&home, "child=warm", Duration::from_secs(10));
    let turns = turn_lines(&home);
    assert_eq!(turns.len(), 1, "one turn, one line: {turns:?}");
    for (key, want) in [
        ("child", "warm"),
        ("session_reuse", "true"),
        ("spawn_ms", "0"),
        ("initialize_ms", "0"),
        ("session_new_ms", "0"),
    ] {
        assert_eq!(field(&turns[0], key), want, "{}", turns[0]);
    }
}

/// Two pre-warm calls that arrive together open **one** session: the second waits on the bot's own
/// slot, finds the pool already holding a child and answers the session the first one opened.
///
/// This is what keeps a storm of opens (every tap, every return to the foreground, a reconnect)
/// from being a process per call, and it is the half a client can rely on: the answer names the
/// session, so "did that open anything?" is a field, not a guess from timing.
#[test]
fn two_prewarms_that_arrive_together_open_one_session() {
    let (server, home) = serve("prewarm-slot", "turn");
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let addr = server.addr;
    let one = server.token.clone();
    let two = server.token.clone();
    let first = std::thread::spawn(move || prewarm(addr, &one, "aria"));
    let second = std::thread::spawn(move || prewarm(addr, &two, "aria"));
    let (status_a, a) = first.join().expect("the first caller");
    let (status_b, b) = second.join().expect("the second caller");
    assert_eq!(status_a, 200, "{a}");
    assert_eq!(status_b, 200, "{b}");

    // Whichever won the race opened it; the other is a no-op that names the same session.
    let statuses = [a["status"].as_str().unwrap_or_default(), b["status"].as_str().unwrap_or_default()];
    assert_eq!(statuses.iter().filter(|s| **s == "warmed").count(), 1, "{a} / {b}");
    assert_eq!(statuses.iter().filter(|s| **s == "already_warm").count(), 1, "{a} / {b}");
    let session_a = a["session"].as_str().unwrap_or_default();
    let session_b = b["session"].as_str().unwrap_or_default();
    assert!(!session_a.is_empty() && !session_b.is_empty(), "{a} / {b}");
    assert_eq!(session_a, session_b, "one session, named twice: {a} / {b}");

    let spawned = log_lines(&home, "duned prewarm ")
        .into_iter()
        .filter(|line| line.contains("warm=warmed"))
        .count();
    assert_eq!(spawned, 1, "two callers, one child: {:?}", log_lines(&home, "duned prewarm "));
}

/// A pre-warm must never queue behind a turn: the route refuses (409) while the bot is answering,
/// and it answers *while the turn is still running* — a hanging harness would otherwise turn
/// "open a conversation" into a wait as long as the turn.
#[test]
fn a_prewarm_is_refused_while_the_bot_is_answering() {
    let (server, home) = serve("prewarm-busy", "hang");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "go"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    let started = std::time::Instant::now();
    let (status, refused) = prewarm(server.addr, &server.token, "aria");
    let took = started.elapsed();
    assert_eq!(status, 409, "a turn in flight is a refusal, not a queue: {refused}");
    assert_eq!(refused["error"], "turn_running", "{refused}");
    assert!(
        took < Duration::from_secs(5),
        "it refused instead of waiting for the turn: {took:?}"
    );

    // Still refused a second later, and still not blocking: the hung child has not moved.
    let (status, still) = prewarm(server.addr, &server.token, "aria");
    assert_eq!(status, 409, "{still}");

    // The turn is untouched by the refusals — cancel it and the bot is idle again.
    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, cancelled) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/cancel"),
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{cancelled}");
    let (_, done) = wait_turn_done(&rx);
    assert_eq!(done["stop_reason"], "cancelled", "{done}");
}

/// One pre-warm per bot per idle window. After a cancelled turn there is nothing parked (a turn that
/// did not finish parks nothing), so the pool is empty — and the second call must still not spawn:
/// the window, not the pool, is what bounds it.
#[test]
fn only_one_prewarm_per_bot_runs_inside_the_idle_window() {
    let (server, home) = serve_with("prewarm-window", "hang", &[("DUNE_HARNESS_WARM_IDLE", "120")]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    let (status, warmed) = prewarm(server.addr, &server.token, "aria");
    assert_eq!(status, 200, "{warmed}");
    assert_eq!(warmed["status"], "warmed", "{warmed}");

    // A turn claims the parked child and is cancelled: nothing is parked afterwards, so the next
    // pre-warm finds an empty pool.
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "go"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();
    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, _) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/cancel"),
        &server.token,
        None,
    );
    assert_eq!(status, 200);
    let (_, done) = wait_turn_done(&rx);
    assert_eq!(done["stop_reason"], "cancelled", "{done}");

    let (status, again) = prewarm(server.addr, &server.token, "aria");
    assert_eq!(status, 200, "{again}");
    assert_eq!(
        again["status"], "recently_warmed",
        "an empty pool inside the window still spawns nothing: {again}"
    );
    let spawned = log_lines(&home, "duned prewarm ")
        .into_iter()
        .filter(|line| line.contains("warm=warmed"))
        .count();
    assert_eq!(spawned, 1, "one pre-warm per window: {:?}", log_lines(&home, "duned prewarm "));
}

/// The honest half of the pool: the session lives at the provider, so it can be *gone* by the time
/// the next message arrives. That must never surface at the owner — the turn falls back to a cold
/// start, says nothing on the wire, and answers normally.
///
/// The fixture refuses the second prompt on any session it already answered (`FAKE_ACP_EXPIRE_REUSED`),
/// which is exactly what a dropped provider session looks like from here.
#[test]
fn a_warm_session_the_provider_dropped_is_retried_cold_and_the_send_still_answers() {
    let (server, home) = serve_with(
        "prewarm-expiry",
        "turn",
        &[("FAKE_ACP_EXPIRE_REUSED", "1"), ("DUNE_HARNESS_WARM_IDLE", "120")],
    );
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let (status, warmed) = prewarm(server.addr, &server.token, "aria");
    assert_eq!(status, 200, "{warmed}");
    assert_eq!(warmed["status"], "warmed", "{warmed}");

    let rx = open_stream(server.addr, "aria", &server.token);
    let (_, first) = send_and_wait(server.addr, &server.token, "first", &rx);
    assert!(
        first["text"].as_str().unwrap_or_default().contains("session: new#1 prompt#1"),
        "{first}"
    );

    // The second message prompts the session the provider has dropped: refused, then retried cold.
    let (seen, second) = send_and_wait(server.addr, &server.token, "second", &rx);
    assert_eq!(second["stop_reason"], "end_turn", "the send answered: {second}");
    let text = second["text"].as_str().unwrap_or_default();
    assert!(
        text.contains("session: new#1 prompt#1"),
        "a fresh child opens a fresh session for the retry: {second}"
    );
    // Nothing failed on the wire: the owner sees one turn, and no error frame at all.
    assert!(
        seen.iter().all(|(name, _)| name != "error"),
        "the fallback is silent to the app: {:?}",
        seen.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>()
    );

    wait_for_log(&home, "was refused", Duration::from_secs(10));
    wait_for_log(&home, "stop=failed", Duration::from_secs(10));
    let turns = turn_lines(&home);
    assert_eq!(
        turns.len(),
        3,
        "the first turn, the refused warm attempt, and the cold retry: {turns:?}"
    );
    assert_eq!(field(&turns[0], "child"), "warm", "{}", turns[0]);
    assert_eq!(field(&turns[0], "stop"), "end_turn", "{}", turns[0]);
    assert_eq!(field(&turns[1], "child"), "warm", "{}", turns[1]);
    assert_eq!(field(&turns[1], "stop"), "failed", "{}", turns[1]);
    assert_eq!(field(&turns[2], "child"), "cold", "{}", turns[2]);
    assert_eq!(field(&turns[2], "session_reuse"), "false", "{}", turns[2]);
    assert_eq!(field(&turns[2], "stop"), "end_turn", "{}", turns[2]);
}

/// One send, then the turn it started, drained until the bot is idle again.
fn send_and_wait(port: u16, token: &str, text: &str, rx: &Receiver<Sse>) -> (Vec<(String, Value)>, Value) {
    let (status, accepted) = request(
        port,
        "POST",
        "/v1/bots/aria/messages",
        token,
        Some(&serde_json::json!({ "text": text })),
    );
    assert_eq!(status, 200, "{accepted}");
    let (seen, done) = wait_turn_done(rx);
    (seen, done)
}

// ---------------------------------------------------------------------------------------------
// What a turn cost
// ---------------------------------------------------------------------------------------------

/// A driver that reports usage puts it on the frame that ends the turn, and the same numbers are
/// the conversation's durable record — reached by a page that was not open when the frame went out.
#[test]
fn a_turn_carries_its_usage_on_the_final_frame_and_in_the_stored_totals() {
    let (server, home) = serve_with("usage", "turn", &[("FAKE_ACP_USAGE", "1")]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode","persona":"be brief"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "what did that cost"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    let (seen, done) = wait_turn_done(&rx);
    // `message.done` is the turn's final frame (before `turn.idle`), and it is where the numbers
    // ride: the same event names the app already finalises a reply on, so nothing new is drawn.
    assert!(
        seen.iter().any(|(name, _)| name == "message.done"),
        "the turn ends with message.done: {:?}",
        seen.iter().map(|(n, _)| n).collect::<Vec<_>>()
    );
    let usage = &done["usage"];
    assert_eq!(usage["input_tokens"], 120, "{done}");
    assert_eq!(usage["output_tokens"], 30, "{done}");
    assert_eq!(usage["total_tokens"], 150, "{done}");
    assert!((usage["cost_usd"].as_f64().unwrap_or(0.0) - 0.00042).abs() < 1e-9, "{done}");
    assert_eq!(usage["source"], "acp", "{done}");
    // The conversation's running total, already including this turn: a client that adds the delta to
    // it would count 150 twice if this were the pre-turn value.
    assert_eq!(usage["session_total_tokens"], 150, "{done}");
    assert_eq!(usage["session_turns"], 1, "{done}");

    // The durable record: the same numbers, for a reader that arrives later.
    let (status, body) = request(server.addr, "GET", "/v1/bots/aria/usage", &server.token, None);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["conversation_id"], "harness-aria", "{body}");
    assert_eq!(body["conversation"]["turns"], 1, "{body}");
    assert_eq!(body["conversation"]["total_tokens"], 150, "{body}");
    assert_eq!(body["total"]["total_tokens"], 150, "{body}");
    assert_eq!(body["last"]["turn_id"], turn_id, "{body}");
    assert_eq!(body["last"]["input_tokens"], 120, "{body}");

    // A second turn adds to the same conversation's total, and the host total sees both.
    let rx2 = open_stream(server.addr, "aria", &server.token);
    let (_, done2) = send_and_wait(server.addr, &server.token, "and again", &rx2);
    assert_eq!(done2["usage"]["session_total_tokens"], 300, "{done2}");
    assert_eq!(done2["usage"]["session_turns"], 2, "{done2}");
    let (_, body) = request(server.addr, "GET", "/v1/bots/aria/usage", &server.token, None);
    assert_eq!(body["total"]["turns"], 2, "{body}");
    assert_eq!(body["total"]["output_tokens"], 60, "{body}");
    let (_, host) = request(server.addr, "GET", "/v1/usage", &server.token, None);
    assert_eq!(host["host"]["turns"], 2, "{host}");
    assert_eq!(host["host"]["total_tokens"], 300, "{host}");
    assert_eq!(host["bots"][0]["bot"], "aria", "{host}");
}

/// A driver that says nothing about cost leaves `usage` null — never a zero someone would trust.
#[test]
fn a_turn_with_no_reported_usage_carries_null_and_records_nothing() {
    let (server, home) = serve("no-usage", "turn");
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);
    let (_, done) = send_and_wait(server.addr, &server.token, "hello", &rx);
    assert!(done["usage"].is_null(), "no report is `null`, not zero: {done}");
    let (_, body) = request(server.addr, "GET", "/v1/bots/aria/usage", &server.token, None);
    assert_eq!(body["total"]["turns"], 0, "{body}");
    assert!(body["total"]["cost_usd"].is_null(), "{body}");
    assert!(body["last"].is_null(), "{body}");
}

/// A steer must reach a turn that is **busy**, not only an idle one.
///
/// The turn's control arm used to be a `sleep(CANCEL_POLL)` built *inside* the `select!`, so every
/// finished branch restarted it: a driver that emits faster than the poll interval kept the timer
/// from ever elapsing, and every check in that arm — Stop, the silence window and the owner's
/// mid-turn correction — was skipped for as long as the stream was chatty. The route then answered
/// `504 steer_timeout` about a turn that was plainly alive, which the app showed as *steer refused*.
///
/// Two facts, because a busy turn reaches the owner two ways. This driver queues a second prompt
/// rather than injecting one (only `omp` sets `session_steer`), so the assertion here is the queue's:
/// a correction sent to a streaming turn is accepted at once. The control tick itself is pinned by
/// `Tests/test_turn_control_tick.py`, which reads this daemon's own source.
///
/// `FAKE_ACP_TICK=0.02` is deliberately faster than the 200 ms poll: with a rebuilt sleep the tick
/// never fires, with one ticker for the whole turn it fires every 200 ms whatever the driver does.
#[test]
fn a_steer_lands_in_a_turn_that_streams_faster_than_the_control_tick() {
    let (server, home) = serve_with("steer-chatty", "chatty", &[("FAKE_ACP_TICK", "0.02")]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "go"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();
    assert_eq!(accepted["status"], "accepted", "{accepted}");

    // Long enough that a starved tick would be several poll intervals behind: 50 chunks at 20 ms.
    std::thread::sleep(Duration::from_millis(1000));

    let started = std::time::Instant::now();
    let (status, steered) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/steer"),
        &server.token,
        Some(&serde_json::json!({"text": "use the other file"})),
    );
    let took = started.elapsed();
    assert_eq!(status, 202, "a streaming turn takes the correction: {steered}");
    assert_eq!(steered["turn_id"], turn_id, "{steered}");
    // Either verb is a landing: injected into the turn, or queued behind it. What must never
    // happen is the timeout this test exists for.
    assert!(
        steered["steered"] == true || steered["queued"] == true,
        "the correction was accepted, not dropped: {steered}"
    );
    assert!(
        took < Duration::from_secs(3),
        "it was taken on the next poll, not after the 5 s timeout: {took:?}"
    );

    // `chatty` never ends on its own, so the turn is stopped rather than waited out.
    let (status, cancelled) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/cancel"),
        &server.token,
        None,
    );
    assert_eq!(status, 200, "{cancelled}");
}

/// A correction on omp **replaces** the prompt it interrupts: the agent answers the interrupted
/// prompt `cancelled` and answers the correction separately. That is not the owner stopping the
/// turn. The correction's own reply is the rest of it, so the turn must end `end_turn` with the
/// correction's words — never as `⚠ Cancelled after …` with the steered work left orphaned.
#[test]
fn a_correction_that_replaces_the_prompt_does_not_report_the_turn_as_cancelled() {
    let (server, home) = serve_with("steer-replaced", "steer", &[]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"omp","persona":"be brief","model":null}"#);
    sign_in_harness(&home, "omp");

    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "start the work"})),
    );
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["steerable"], true, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    // The interrupted prompt's first words: from here the turn is busy and takes a correction.
    loop {
        let Sse(name, value) = rx.recv_timeout(Duration::from_secs(45)).expect("an event");
        match name.as_str() {
            "message.delta" => {
                if value["text"].as_str().unwrap_or_default().contains("before steer") {
                    break;
                }
            }
            "error" => panic!("the turn failed before the correction: {value}"),
            _ => {}
        }
    }

    let (status, steered) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/steer"),
        &server.token,
        Some(&serde_json::json!({"text": "use the other file"})),
    );
    assert_eq!(status, 202, "the correction landed: {steered}");
    assert_eq!(steered["steered"], true, "{steered}");

    let seen = drain_until(&rx, "turn.idle");
    let (name, done) = seen
        .iter()
        .find(|(name, _)| name == "message.done" || name == "error")
        .cloned()
        .expect("the turn ends with message.done or error");
    assert_eq!(name, "message.done", "a correction is not a failure: {done}");
    assert_eq!(done["stop_reason"], "end_turn", "the owner did not cancel: {done}");
    let answer = done["text"].as_str().unwrap_or_default();
    assert!(answer.contains("after steer"), "the correction's answer is the turn: {done}");
    assert!(!answer.contains("Cancelled after"), "no invented cancel row: {done}");

    // The transcript reads ask → partial answer → correction → answer, with the correction's own
    // words as the owner's row and the final segment as the assistant's answer.
    let (status, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    let messages = page["messages"].as_array().expect("messages");
    assert_eq!(page["total"], 4, "two sends and their answers: {page}");
    assert_eq!(messages[1]["role"], "assistant");
    assert!(messages[1]["text"].as_str().unwrap_or_default().contains("before steer"), "{page}");
    assert_eq!(messages[2]["text"], "use the other file", "{page}");
    assert_eq!(messages[3]["role"], "assistant");
    assert!(messages[3]["text"].as_str().unwrap_or_default().contains("after steer"), "{page}");
}

/// A picture the owner sends **while** a turn runs reaches the model as an image block.
///
/// The turn's attachment planner runs on the prompt that opened the turn. A correction is a second
/// prompt on the same session and used to be forwarded verbatim, so a screenshot sent mid-turn
/// arrived as one `@image:` line of text: no image block, no `fs_read` grant, and nothing said about
/// it (2026-12-08 — the picture the owner could see in the app never reached the model). The fixture
/// echoes the kinds of the blocks the correction carried, which is what this reads.
#[test]
fn a_picture_sent_mid_turn_reaches_the_model_as_an_image_block() {
    let (server, home) = serve_with("steer-image", "steer", &[("FAKE_ACP_IMAGE", "1")]);
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"omp","model":null}"#);
    sign_in_harness(&home, "omp");
    // The upload the reference names, where the app stores it: `<data_home>/profiles/<bot>/images`
    // — and `data_home` is `<DUNE_HOME>/data`, which is why the host's uploads sit in
    // `/data/data/profiles` and not `/data/profiles`.
    let images = home.join("data/profiles/aria/images");
    std::fs::create_dir_all(&images).expect("images dir");
    std::fs::write(images.join("upload_steer.jpg"), b"\xff\xd8\xff\xe0\x00\x10JFIFdune")
        .expect("jpeg");

    let rx = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "start the work"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let turn_id = accepted["turn_id"].as_str().expect("turn_id").to_string();

    loop {
        let Sse(name, value) = rx.recv_timeout(Duration::from_secs(45)).expect("an event");
        match name.as_str() {
            "message.delta" => {
                if value["text"].as_str().unwrap_or_default().contains("before steer") {
                    break;
                }
            }
            "error" => panic!("the turn failed before the correction: {value}"),
            _ => {}
        }
    }

    let (status, steered) = request(
        server.addr,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/steer"),
        &server.token,
        Some(&serde_json::json!({
            "text": "@image:profiles/aria/images/upload_steer.jpg\n\nand this one?"
        })),
    );
    assert_eq!(status, 202, "the correction landed: {steered}");
    assert_eq!(steered["steered"], true, "{steered}");

    let seen = drain_until(&rx, "turn.idle");
    let echo = seen
        .iter()
        .filter(|(name, _)| name == "message.delta")
        .filter_map(|(_, value)| value["text"].as_str())
        .collect::<Vec<_>>()
        .join("");
    // Two blocks: the words, and the picture as an image — not `text` alone.
    assert!(
        echo.contains("steer blocks: text,image"),
        "the picture reached the model as an image block: {echo}"
    );
    assert!(
        !echo.contains("@image:profiles/aria"),
        "the reference is host bookkeeping, not prose in the prompt: {echo}"
    );
}

/// A tool call that outlives the silence window is work, not a wedge.
///
/// `last_output` only moves when the child *says* something, and between `tool_call` and its result
/// the child says nothing at all — so a real build or test run inside a turn looked exactly like a
/// wedged harness and was cancelled with `harness_stalled: no output for 600s`. The owner hit it
/// repeatedly at the end of long turns. A call in flight now suppresses the silence window; the
/// whole-turn ceiling still bounds a tool that never returns.
#[test]
fn a_tool_call_that_outlives_the_silence_window_is_work_not_a_stall() {
    let (server, home) = serve_with(
        "slow-tool",
        "slowtool",
        &[
            ("DUNE_HARNESS_TURN_TIMEOUT", "2"),
            ("FAKE_ACP_BUSY_SECS", "6"),
        ],
    );
    let server = server;
    write_binding(&home, "aria", r#"{"harness":"opencode"}"#);
    let rx = open_stream(server.addr, "aria", &server.token);

    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "run the long build"})),
    );
    assert_eq!(status, 200, "{accepted}");

    let (_, done) = wait_turn_done(&rx);
    assert_ne!(
        done["code"], "harness_stalled",
        "a six-second tool under a two-second window is still work: {done}"
    );
    assert_eq!(
        done["stop_reason"], "end_turn",
        "the tool finished and the turn ended normally: {done}"
    );
    let lines = turn_lines(&home);
    assert!(
        !lines.iter().any(|line| line.contains("harness_stalled")),
        "no row may report a stall: {lines:?}"
    );
}
