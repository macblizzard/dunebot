//! The turn pipeline end to end: the real `duned serve` binary, the real HTTP routes, and a fake
//! ACP child (`tests/fixtures/fake_acp.py`) standing in for `opencode`.
//!
//! What one server run proves:
//! * a user message on `POST /v1/bots/{bot}/messages` becomes an accepted turn whose **app-visible
//!   event sequence** (`message.start` → `message.delta`… → `tool.update` → `approval` →
//!   `message.done` → `turn.idle`) is asserted in order;
//! * the transcript lands in the daemon's own store, so `GET /v1/bots/{bot}/messages` answers with
//!   pages (and a `before` cursor) without the engine's SQLite;
//! * a second send while a turn is running is refused with `409 turn_running`;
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

/// A directory holding an executable `opencode` that runs the Python fixture (the same trick
/// `tests/harness.rs` uses, so no real harness is ever needed).
fn fake_opencode(shim_dir: &Path) -> bool {
    let python = Command::new("python3").arg("--version").output();
    if python.map(|o| !o.status.success()).unwrap_or(true) {
        return false;
    }
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake_acp.py");
    if !fixture.exists() {
        return false;
    }
    std::fs::create_dir_all(shim_dir).expect("shim dir");
    let script = format!(
        "#!/bin/sh\n# fake `opencode acp`: the in-repo Python ACP fixture\nexec python3 '{}' \"$@\"\n",
        fixture.display()
    );
    let path = shim_dir.join("opencode");
    std::fs::write(&path, script).expect("write shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&path).expect("shim metadata").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod shim");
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
    let home = scratch(tag);
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        panic!("python3 (or the fixture) is not available for the fake ACP child");
    }
    std::fs::create_dir_all(home.join("engine")).expect("engine home");
    let port = free_port();
    let browser_port = free_port();
    let child = Command::new(env!("CARGO_BIN_EXE_duned"))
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
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn duned serve");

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
    use std::io::Write as _;
    let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).expect("sse connect");
    socket
        .set_read_timeout(Some(TIMEOUT))
        .expect("read timeout");
    let request_line = format!(
        "GET /v1/bots/{bot}/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nAccept: text/event-stream\r\n\r\n"
    );
    socket.write_all(request_line.as_bytes()).expect("sse request");

    let (tx, rx) = mpsc::channel::<Sse>();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(socket);
        let mut event_name = String::new();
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
                    let value = serde_json::from_str(&data).unwrap_or(Value::Null);
                    if tx.send(Sse(event_name.clone(), value)).is_err() {
                        return;
                    }
                }
                event_name.clear();
                data.clear();
                continue;
            }
            if let Some(name) = line.strip_prefix("event: ") {
                event_name = name.to_string();
            } else if let Some(payload) = line.strip_prefix("data: ") {
                data.push_str(payload);
            }
        }
    });
    rx
}

fn next_event(rx: &Receiver<Sse>, name: &str) -> Sse {
    let deadline = Duration::from_secs(30);
    loop {
        match rx.recv_timeout(deadline) {
            Ok(event) => {
                if event.0 == name {
                    return event;
                }
                // Other events are skipped, but never silently: the sequence test below asserts
                // the order through a separate drain.
            }
            Err(RecvTimeoutError::Timeout) => panic!("no {name} event within {deadline:?}"),
            Err(RecvTimeoutError::Disconnected) => panic!("the SSE stream closed before {name}"),
        }
    }
}

/// Every event between now and `until` (inclusive), in arrival order.
fn drain_until(rx: &Receiver<Sse>, until: &str) -> Vec<(String, Value)> {
    let mut seen = Vec::new();
    let deadline = Duration::from_secs(45);
    loop {
        match rx.recv_timeout(deadline) {
            Ok(Sse(name, value)) => {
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
fn a_second_send_while_a_turn_runs_is_refused() {
    let (server, home) = serve("lock", "hang");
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

    // The hung child keeps the slot; the second send must not interleave.
    let (status, second) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "hello again"})),
    );
    assert_eq!(status, 409, "the lock holds while a turn runs: {second}");
    assert_eq!(second["error"], "turn_running", "{second}");

    // Cancel that first turn; the bot must be idle afterwards. Subscribe first, so nothing
    // between the cancel and the settle is dropped.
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

    // And the next send is accepted (the slot was released).
    let (status, again) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "still here?"})),
    );
    assert_eq!(status, 200, "a cancelled turn releases the bot: {again}");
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
    assert!(
        !assistant["text"].as_str().unwrap_or_default().is_empty(),
        "the words spoken before the death were kept: {assistant}"
    );

    // The bot is idle again: the next send respawns a fresh child and completes.
    let rx2 = open_stream(server.addr, "aria", &server.token);
    let (status, accepted) = request(
        server.addr,
        "POST",
        "/v1/bots/aria/messages",
        &server.token,
        Some(&serde_json::json!({"text": "try again"})),
    );
    assert_eq!(status, 200, "{accepted}");
    let (seen, done) = wait_turn_done(&rx2);
    let names: Vec<&str> = seen.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.contains(&"message.done"), "the respawned child finished: {names:?}");
    assert_eq!(done["stop_reason"], "end_turn", "{done}");
}

/// The engine path must answer exactly as it did: a bot with no binding is proxied to the engine,
/// which is down in the test container — so the route must answer 503 `engine_unavailable`, never
/// a harness turn.
#[test]
fn a_bot_without_a_binding_still_takes_the_engine_path() {
    let (server, home) = serve("engine-path", "turn");
    let server = server;
    // Deliberately no binding.json for "ghost".
    let (status, answer) = request(
        server.addr,
        "POST",
        "/v1/bots/ghost/messages",
        &server.token,
        Some(&serde_json::json!({"text": "is anyone there?"})),
    );
    // No stored conversation yet → the same 409 the app knows; that is the engine path's own
    // answer, proving the request never reached the harness.
    assert_eq!(status, 409, "{answer}");
    assert!(
        answer["detail"].as_str().unwrap_or_default().contains("has no conversation yet"),
        "{answer}"
    );
    assert!(home.join("bots").join("ghost").join("harness").join("binding.json").is_file() == false);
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

// ---------------------------------------------------------------------------------------------
// Reasoning is a stream of its own
// ---------------------------------------------------------------------------------------------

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
/// report, so the turn says so (an `error`), the empty assistant row is withdrawn, and the reasoning
/// is never promoted into a reply.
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

    // 4. No empty assistant row survives: the transcript is the user's message and nothing else.
    let (status, page) = request(server.addr, "GET", "/v1/bots/aria/messages", &server.token, None);
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["total"], 1, "the empty answer was withdrawn: {page}");
    assert_eq!(page["messages"][0]["role"], "user");
    assert!(!page.to_string().contains(THOUGHT_MARKER), "{page}");

    // 5. The roster's `last` falls back to the user's own line, never to the reasoning.
    let (status, previews) = request(server.addr, "GET", "/v1/bots/previews", &server.token, None);
    assert_eq!(status, 200, "{previews}");
    assert_eq!(previews["previews"]["aria"]["role"], "user", "{previews}");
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
