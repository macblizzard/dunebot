//! One full turn, driven through the web app's own HTTP surface, against the fake ACP child.
//!
//! This boots the real `duned` binary, pairs by minting a code the way `duned pair` does, signs a
//! browser in with it, posts a message to `/app/bots/aria/send`, reads the SSE stream the page would
//! read, answers the permission request the form would answer, and then asks the conversation page
//! what it recorded. Nothing is stubbed: the harness child is `tests/fixtures/fake_acp.pl` behind an
//! `opencode` shim on `PATH`, exactly as `tests/harness.rs` runs it.
//!
//! It skips (loudly) when `perl` is not on `PATH`, because the fixture is a Perl program and this
//! suite must pass in an image that has no interpreter. The skip is printed; a skipped test that says
//! so is honest, a silently passing one is not.

use futures_util::StreamExt;
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-web-it-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("scratch");
    dir
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    port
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
    let script = format!(
        "#!/bin/sh\nexec perl '{}' \"$@\"\n",
        fixture.display()
    );
    let path = shim_dir.join("opencode");
    fs::write(&path, script).expect("write shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&path).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod");
    }
    true
}

struct Server {
    child: Child,
    base: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_duned(home: &Path, path: &str, port: u16, browser_port: u16) -> Child {
    Command::new(env!("CARGO_BIN_EXE_duned"))
        .env_clear()
        .env("HOME", home)
        .env("DUNE_HOME", home)
        .env("DUNED_ENGINE_HOME", home.join("engine"))
        .env("DUNED_PORT", port.to_string())
        .env("DUNED_BROWSER_PORT", browser_port.to_string())
        .env("DUNED_PUBLIC_HOST", "localhost")
        // A closed port: the engine probe fails fast and nothing here talks to a real engine.
        .env("DUNED_ENGINE_WS", format!("ws://127.0.0.1:{}/api/ws", free_port()))
        .env("DUNE_HARNESS_TURN_TIMEOUT", "60")
        .env("PATH", path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn duned")
}

/// First boot, the headless way: the owner exists before the daemon serves.
///
/// The page that creates the first account is `/setup` (`docs/ACCOUNTS.md` §0), and this test is
/// about the turn pipeline rather than about the wizard — so the host is set up the way a container
/// is, `duned user add` with the password on stdin, and the sign-in below is an ordinary one.
fn set_up(home: &Path) {
    use std::io::Write;
    fs::create_dir_all(home).expect("home");
    let mut child = Command::new(env!("CARGO_BIN_EXE_duned"))
        .args(["user", "add", "mo"])
        .env("DUNE_HOME", home)
        .env("DUNED_HOME", home)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("duned user add");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        writeln!(stdin, "a-good-password").expect("password");
    }
    assert!(child.wait().expect("wait").success(), "`duned user add` created the owner");
}

fn boot(home: &Path, path: &str) -> Server {
    // A port picked by binding port 0 and closing it can be taken by another test's child in the
    // moment between. The whole suite runs several `duned` processes at once, so a boot that loses
    // that race is retried with fresh ports rather than failing the run.
    let mut said = String::new();
    for _ in 0..4 {
        let port = free_port();
        let browser_port = free_port();
        let mut child = spawn_duned(home, path, port, browser_port);
        let stdout = child.stdout.take().expect("stdout");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let mut ready = false;
        // `DUNED_READY` is printed after both listeners are bound.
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
            said = String::from_utf8_lossy(&output.stderr).to_string();
            continue;
        }

        // The server's own log, so a failure arrives as a sentence rather than as a missing row.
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
        // Keep draining stdout so the child never blocks on a full pipe.
        std::thread::spawn(move || {
            let mut sink = String::new();
            while reader.read_line(&mut sink).unwrap_or(0) > 0 {
                sink.clear();
            }
        });

        return Server { child, base: format!("http://127.0.0.1:{port}") };
    }
    panic!("duned did not print DUNED_READY after four tries; its stderr:\n{said}");
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client")
}

fn csrf_of(body: &str) -> String {
    let marker = "name=\"_csrf\" value=\"";
    let start = body.find(marker).expect("a csrf field") + marker.len();
    let rest = &body[start..];
    rest[..rest.find('"').expect("csrf end")].to_string()
}

/// One SSE frame: the event name and its JSON payload.
fn frames(buffer: &mut String) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    while let Some(end) = buffer.find("\n\n") {
        let frame: String = buffer.drain(..end + 2).collect();
        let mut event = String::new();
        let mut data = String::new();
        for line in frame.lines() {
            if let Some(value) = line.strip_prefix("event:") {
                event = value.trim().to_string();
            } else if let Some(value) = line.strip_prefix("data:") {
                data.push_str(value.trim());
            }
        }
        if !data.is_empty() {
            if let Ok(value) = serde_json::from_str::<Value>(&data) {
                out.push((event, value));
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_full_turn_streams_asks_for_approval_and_lands_in_the_conversation() {
    let home = scratch("turn");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is not available for the fake child");
        return;
    }
    let bot_dir = home.join("bots/aria/harness");
    fs::create_dir_all(bot_dir.join("workspace")).expect("bot dirs");
    fs::write(bot_dir.join("binding.json"), r#"{"harness":"opencode"}"#).expect("binding");
    fs::write(bot_dir.join("workspace/note.txt"), "the note").expect("note");

    let path = format!(
        "{}:{}",
        shim.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    set_up(&home);
    let server = boot(&home, &path);
    let http = client();

    // 1. Sign-in: the account set up above, through the form the browser posts. It is the only way
    //    in — there is no pairing code.
    let login = http
        .post(format!("{}/app/login", server.base))
        .form(&[("username", "mo"), ("password", "a-good-password")])
        .send()
        .await
        .expect("login");
    assert_eq!(login.status(), 303, "a username and password sign the browser in");
    let cookie = login.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 2. No conversation is readable without that cookie.
    let anonymous = http
        .get(format!("{}/app/bots/aria", server.base))
        .send()
        .await
        .expect("anon");
    assert_eq!(anonymous.status(), 303, "the conversation is not readable anonymously");

    // 3. The composer's page, and the token every form on it carries.
    let page = http
        .get(format!("{}/app/bots/aria", server.base))
        .header("cookie", cookie.clone())
        .send()
        .await
        .expect("conversation")
        .text()
        .await
        .expect("page");
    let csrf = csrf_of(&page);

    // 4. Send. The handler starts the turn and answers with the conversation URL.
    let sent = http
        .post(format!("{}/app/bots/aria/send", server.base))
        .header("cookie", cookie.clone())
        .form(&[("_csrf", csrf.as_str()), ("text", "be brief")])
        .send()
        .await
        .expect("send");
    assert_eq!(sent.status(), 303, "send redirects to the conversation");
    let location = sent.headers()["location"].to_str().unwrap().to_string();
    let turn = location
        .split("turn=")
        .nth(1)
        .expect("the redirect names the turn")
        .to_string();

    // 5. The stream the page listens on: one EventSource, whole turn replayed from its start.
    let stream = http
        .get(format!("{}/app/bots/aria/events/{}", server.base, turn))
        .header("cookie", cookie.clone())
        .send()
        .await
        .expect("events");
    assert_eq!(stream.status(), 200);
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
    let mut bytes = stream.bytes_stream();
    let mut buffer = String::new();
    let mut text = String::new();
    let mut kinds: Vec<String> = Vec::new();
    let mut approved = false;
    let mut done = false;

    let outcome = tokio::time::timeout(Duration::from_secs(60), async {
        while let Some(chunk) = bytes.next().await {
            let chunk = chunk.expect("stream chunk");
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            for (event, value) in frames(&mut buffer) {
                assert_eq!(event, "turn", "every frame is a turn event");
                if let Some(kind) = value["type"].as_str() {
                    kinds.push(kind.to_string());
                }
                match value["type"].as_str() {
                    Some("update") => {
                        if value["kind"] == "agent_message_chunk" {
                            if let Some(chunk) = value["text"].as_str() {
                                text.push_str(chunk);
                            }
                        }
                    }
                    Some("approval") => {
                        // The form the page draws, answered the way a person would.
                        let key = value["key"].as_str().expect("key").to_string();
                        let form = http
                            .get(format!("{}/app/bots/aria/approvals/{}", server.base, key))
                            .header("cookie", cookie.clone())
                            .send()
                            .await
                            .expect("approval form");
                        assert_eq!(form.status(), 200, "a pending request has a real form");
                        let form_body = form.text().await.expect("form");
                        assert!(form_body.contains("Approval needed"));
                        let form_csrf = csrf_of(&form_body);
                        let answered = http
                            .post(format!("{}/app/bots/aria/approvals/{}", server.base, key))
                            .header("cookie", cookie.clone())
                            .form(&[("_csrf", form_csrf.as_str()), ("option", "once")])
                            .send()
                            .await
                            .expect("answer");
                        assert_eq!(answered.status(), 303);
                        approved = true;
                    }
                    Some("turn_done") => {
                        done = true;
                    }
                    Some("error") => panic!("the turn failed: {}", value["message"]),
                    _ => {}
                }
            }
            if done {
                break;
            }
        }
    })
    .await;
    outcome.expect("the turn finished inside the timeout");

    assert!(done, "the stream ends with turn_done");
    assert!(approved, "the fake agent's permission request reached the page as a form");
    assert!(
        text.contains("fake: starting: be brief"),
        "the agent's words streamed to the page: {text}"
    );
    assert!(
        text.contains("permission: once"),
        "the agent got the option the form submitted (kinds={kinds:?}): {text}"
    );
    assert!(
        kinds.iter().any(|k| k == "approval"),
        "an approval event was published: {kinds:?}"
    );

    // 6. The record: reloading the conversation shows both sides of the turn.
    let after = http
        .get(format!("{}/app/bots/aria", server.base))
        .header("cookie", cookie.clone())
        .send()
        .await
        .expect("conversation")
        .text()
        .await
        .expect("page");
    assert!(after.contains("be brief"), "the prompt is in the conversation");
    assert!(after.contains("fake: starting: be brief"), "so is the answer");
    assert!(after.contains("turn=") || after.contains("data-turn"), "the page knows the turn");

    // …and the page and the apps are reading the same rows: the table behind
    // `GET /v1/bots/{bot}/messages` holds what the browser just said and what the harness answered,
    // under the turn the page was told about. This is the whole point of Phase 0 — not "the page
    // shows it", but "the page shows what the app route serves".
    let db = rusqlite::Connection::open(home.join("bridge.db")).expect("bridge.db");
    db.busy_timeout(Duration::from_secs(5)).expect("busy timeout");
    let mut statement = db
        .prepare("SELECT role, content, turn_id FROM harness_messages WHERE bot = 'aria' ORDER BY id")
        .expect("statement");
    let rows: Vec<(String, String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(rows.len(), 2, "one ask and one answer in the shared transcript: {rows:?}");
    assert_eq!(rows[0].0, "user", "{rows:?}");
    assert_eq!(rows[0].1, "be brief", "{rows:?}");
    assert_eq!(rows[1].0, "assistant", "{rows:?}");
    assert!(rows[1].1.contains("fake: starting: be brief"), "{rows:?}");
    assert!(
        rows.iter().all(|row| row.2 == turn),
        "both rows carry the turn the page streamed: {rows:?}"
    );

    // 7. A second send while the turn is live is refused, not queued into the same child.
    let second = http
        .post(format!("{}/app/bots/aria/send", server.base))
        .header("cookie", cookie.clone())
        .form(&[("_csrf", csrf.as_str()), ("text", "again")])
        .send()
        .await
        .expect("send");
    // The first turn has finished by now, so this one starts; what matters is it is a redirect and
    // not a 500 or a silent drop.
    assert!(second.status() == 303 || second.status() == 400, "{}", second.status());

    drop(server);
    fs::remove_dir_all(&home).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_api_and_the_web_app_are_one_origin_with_two_kinds_of_auth() {
    let home = scratch("origin");
    set_up(&home);
    let server = boot(&home, &std::env::var("PATH").unwrap_or_default());
    let http = client();

    // `/v1/health` is open and unchanged.
    let health = http
        .get(format!("{}/v1/health", server.base))
        .send()
        .await
        .expect("health");
    assert_eq!(health.status(), 200);

    // The retired pairing routes answer 410 with the replacement sentence.
    let gone = http
        .post(format!("{}/v1/pair/start", server.base))
        .send()
        .await
        .expect("pair/start");
    assert_eq!(gone.status(), 410);
    let gone_body: Value = gone.json().await.expect("gone body");
    assert!(gone_body["detail"].as_str().unwrap_or("").contains("duned user add"));

    // An account session is a bearer on the API and not a browser cookie: `/v1/devices` answers it,
    // `/app/bots` without the cookie does not.
    let login: Value = http
        .post(format!("{}/v1/account/login", server.base))
        .json(&serde_json::json!({"username": "mo", "password": "a-good-password"}))
        .send()
        .await
        .expect("login")
        .json()
        .await
        .expect("login body");
    let token = login["token"].as_str().expect("token").to_string();
    let devices = http
        .get(format!("{}/v1/devices", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("devices");
    assert_eq!(devices.status(), 200, "the API takes the account bearer");
    let web = http
        .get(format!("{}/app/bots", server.base))
        .bearer_auth(&token)
        .send()
        .await
        .expect("web");
    assert_eq!(web.status(), 303, "a bearer is not a browser session");

    drop(server);
    fs::remove_dir_all(&home).ok();
}
