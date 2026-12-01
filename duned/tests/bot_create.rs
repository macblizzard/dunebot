//! Bot creation through the real `duned serve` binary: the routes an operator on a host with **no
//! engine** has to be able to use, and the roster that must show the result.
//!
//! Until `POST /v1/bots` existed, a harness-only host could list bots but never make one — bots came
//! from the engine's profiles, and a container has none, so the list stayed empty forever. What one
//! server run proves here:
//!
//! * `POST /v1/bots` creates a bot, `GET /v1/bots/{bot}` reads its settings, `PATCH` changes them,
//!   `DELETE` removes it — and `GET /v1/bots` shows the bot immediately, with its harness and model,
//!   in the shape the roster already returns;
//! * a duplicate name is a `409`, an unknown driver is a `422` that lists the drivers that exist, and
//!   a name that is a path is refused — each without creating anything;
//! * a create that names no driver picks the first one this host can actually run (the binary is
//!   probed on `PATH`, not guessed from the table);
//! * a delete is refused with `409 turn_running` while a turn is answering, and works once the turn
//!   is cancelled — through the same fake ACP child `tests/harness_turn.rs` uses, so no real harness
//!   is needed.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(60);

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-bot-create-it-{tag}-{}-{nanos}",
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

/// An executable `opencode` on `PATH` that runs the in-repo ACP fixture — the same shim
/// `tests/harness_turn.rs` uses. `false` when this host cannot run the fixture (no `perl`), which
/// is the only case the turn test skips.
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
    let script = format!(
        "#!/bin/sh\n# fake `opencode acp`: the in-repo Perl ACP fixture\nexec perl '{}' \"$@\"\n",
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

/// Boot the real daemon and wait for its READY line (`local.token` written and the socket accepting
/// are two different facts; both are waited on).
fn serve(tag: &str) -> Server {
    let home = scratch(tag);
    // Signed in, so the login gate is not what this suite is testing.
    let auth = home.join("harness/opencode/auth.json");
    std::fs::create_dir_all(auth.parent().expect("harness dir")).expect("harness dir");
    std::fs::write(&auth, r#"{"opencode-go":{"type":"api","key":"sk-test-login"}}"#).expect("auth");
    let shim = home.join("shim");
    std::fs::create_dir_all(home.join("engine")).expect("engine home");
    let port = free_port();
    let browser_port = free_port();
    let inherited = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{}", shim.display(), inherited);
    let child = Command::new(env!("CARGO_BIN_EXE_duned"))
        .env_clear()
        .env("HOME", &home)
        .env("DUNE_HOME", &home)
        .env("DUNED_HOME", &home)
        .env("DUNED_ENGINE_HOME", home.join("engine"))
        .env("DUNED_PORT", port.to_string())
        .env("DUNED_BROWSER_PORT", browser_port.to_string())
        .env("DUNE_HARNESS_TURN_TIMEOUT", "60")
        .env("DUNE_HARNESS_ASK_TIMEOUT", "3")
        .env("FAKE_ACP_MODE", "hang")
        .env("PATH", path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn duned serve");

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
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            accepting = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(accepting, "duned serve never accepted a connection on {port}");
    Server { child, addr: port, token, home }
}

fn runtime() -> &'static tokio::runtime::Runtime {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RT.get_or_init(|| tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap())
}

/// One HTTP request with a bounded wait. Returns `(status, body_json)`.
fn request(server: &Server, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let port = server.addr;
    let token = server.token.clone();
    runtime().block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .expect("http client");
        let mut builder = client
            .request(
                reqwest::Method::from_bytes(method.as_bytes()).expect("method"),
                // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
                format!("http://127.0.0.1:{port}{path}"),
            )
            .header("Authorization", format!("Bearer {token}"));
        if let Some(body) = body {
            builder = builder.header("Content-Type", "application/json").body(body.to_string());
        }
        let response = builder.send().await.expect("request");
        let status = response.status().as_u16();
        let text = response.text().await.expect("body");
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    })
}

fn create(server: &Server, body: Value) -> (u16, Value) {
    request(server, "POST", "/v1/bots", Some(&body))
}

fn roster(server: &Server) -> Vec<String> {
    let (status, body) = request(server, "GET", "/v1/bots", None);
    assert_eq!(status, 200, "the roster answers: {body}");
    body["bots"]
        .as_array()
        .expect("bots array")
        .iter()
        .map(|row| row["bot"].as_str().unwrap_or("").to_string())
        .collect()
}

#[test]
fn created_bot_is_readable_editable_deletable_and_in_the_roster() {
    let server = serve("round-trip");
    assert!(roster(&server).is_empty(), "a fresh host starts with no bots");

    let (status, created) = create(&server, json!({"name": "aria", "harness": "opencode"}));
    assert_eq!(status, 201, "create: {created}");
    assert_eq!(created["bot"], "aria");
    assert_eq!(created["harness"], "opencode");
    assert!(created["model"].is_null(), "no model named means the driver decides: {created}");
    assert_eq!(created["bound"], true);

    // The roster the apps read shows it immediately, with its harness and model.
    let (status, list) = request(&server, "GET", "/v1/bots", None);
    assert_eq!(status, 200);
    assert_eq!(list["count"], 1, "{list}");
    let row = &list["bots"][0];
    assert_eq!(row["bot"], "aria");
    assert_eq!(row["name"], "aria");
    assert_eq!(row["harness"], "opencode");
    assert!(row["model"].is_null(), "{row}");
    assert_eq!(row["bound"], true);
    assert!(row["problem"].is_null(), "{row}");

    // `disabled` is a static sibling of `{profile}`: it must still answer as the disabled list, not
    // be captured as a bot's settings.
    let (status, disabled) = request(&server, "GET", "/v1/bots/disabled", None);
    assert_eq!(status, 200, "{disabled}");
    assert!(disabled["disabled"].is_array(), "{disabled}");

    // One bot's settings.
    let (status, settings) = request(&server, "GET", "/v1/bots/aria", None);
    assert_eq!(status, 200, "{settings}");
    assert_eq!(settings["harness"], "opencode");
    assert!(settings["persona"].is_null());
    assert!(settings["home"].as_str().unwrap_or("").contains("bots/aria/harness"));

    // Edit: the persona lands where the turn pipeline reads it.
    let (status, edited) = request(
        &server,
        "PATCH",
        "/v1/bots/aria",
        Some(&json!({"persona": "You are Aria. Be brief.", "model": "test/model"})),
    );
    assert_eq!(status, 200, "edit: {edited}");
    assert_eq!(edited["persona"], "You are Aria. Be brief.");
    assert_eq!(edited["model"], "test/model");
    let (_, settings) = request(&server, "GET", "/v1/bots/aria", None);
    assert_eq!(settings["persona"], "You are Aria. Be brief.");
    let binding = std::fs::read_to_string(server.home.join("bots/aria/harness/binding.json"))
        .expect("the binding file the turn reads");
    assert!(binding.contains("You are Aria. Be brief."), "{binding}");

    // Delete: the home, the binding and the roster row all go.
    let (status, deleted) = request(&server, "DELETE", "/v1/bots/aria", None);
    assert_eq!(status, 200, "delete: {deleted}");
    assert_eq!(deleted["deleted"], true);
    assert_eq!(deleted["messages_removed"], 0);
    assert!(!server.home.join("bots/aria").exists(), "the bot's home is gone");
    assert!(roster(&server).is_empty(), "the roster no longer lists it");
    let (status, _) = request(&server, "GET", "/v1/bots/aria", None);
    assert_eq!(status, 404, "it is not readable after a delete");
}

#[test]
fn duplicate_unknown_driver_and_path_names_are_refused() {
    let server = serve("refusals");
    let (status, body) = create(&server, json!({"name": "aria", "harness": "opencode"}));
    assert_eq!(status, 201, "{body}");

    let (status, body) = create(&server, json!({"name": "aria", "harness": "opencode"}));
    assert_eq!(status, 409, "a duplicate name: {body}");
    assert!(body["detail"].as_str().unwrap_or("").contains("aria"), "{body}");

    let (status, body) = create(&server, json!({"name": "bruno", "harness": "codex-cli"}));
    assert_eq!(status, 422, "an unknown driver: {body}");
    let detail = body["detail"].as_str().unwrap_or("");
    assert!(detail.contains("codex-cli"), "{detail}");
    assert!(detail.contains("opencode") && detail.contains("omp"), "it lists the drivers that exist: {detail}");

    for bad in ["../etc", "a/b", "", "Aria", "-aria", "a b"] {
        let (status, body) = create(&server, json!({"name": bad, "harness": "opencode"}));
        assert_eq!(status, 422, "`{bad:?}` must be refused: {body}");
    }

    // Every refusal left the roster alone: one create, one bot.
    assert_eq!(roster(&server), vec!["aria".to_string()]);
}

#[test]
fn a_create_with_no_driver_picks_the_one_this_host_can_run() {
    let server = serve("default-driver");
    let shim = server.home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is unavailable for the opencode shim");
        return;
    }
    let (status, body) = create(&server, json!({"name": "auto"}));
    assert_eq!(status, 201, "no driver named: {body}");
    assert_eq!(body["harness"], "opencode", "the one installed on PATH, not the table's first guess");
}

#[test]
fn a_delete_is_refused_while_a_turn_is_running() {
    let server = serve("delete-running");
    let shim = server.home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the ACP fixture) is unavailable for the fake ACP child");
        return;
    }
    let (status, body) = create(&server, json!({"name": "aria", "harness": "opencode"}));
    assert_eq!(status, 201, "{body}");

    // FAKE_ACP_MODE=hang: the turn is accepted and stays in flight until it is cancelled.
    let (status, turn) = request(&server, "POST", "/v1/bots/aria/messages", Some(&json!({"text": "hi"})));
    assert_eq!(status, 200, "the turn starts: {turn}");
    let turn_id = turn["turn_id"].as_str().unwrap_or_default().to_string();
    assert!(!turn_id.is_empty(), "{turn}");

    let (status, body) = request(&server, "DELETE", "/v1/bots/aria", None);
    assert_eq!(status, 409, "a delete while answering: {body}");
    assert_eq!(body["code"], "turn_running", "{body}");
    assert!(body["detail"].as_str().unwrap_or("").contains(&turn_id), "{body}");
    assert!(server.home.join("bots/aria/harness/binding.json").exists(), "nothing was removed");

    // Cancel, wait for the bot to be idle, then the same delete works.
    let (status, _) = request(
        &server,
        "POST",
        &format!("/v1/bots/aria/messages/{turn_id}/cancel"),
        None,
    );
    assert_eq!(status, 200, "the cancel is accepted");
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let (_, state) = request(&server, "GET", "/v1/bots/aria/turn", None);
        if state["running"] == json!(false) {
            break;
        }
        assert!(Instant::now() < deadline, "the turn never became idle: {state}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let (status, body) = request(&server, "DELETE", "/v1/bots/aria", None);
    assert_eq!(status, 200, "a delete once the turn is over: {body}");
    assert!(!server.home.join("bots/aria").exists());
}

/// The pid of the daemon is not the pid of its child, so the only proof the fake child was killed is
/// that the process's stdout closed — reading it would block. This keeps the piped stdout drained
/// instead of leaving the pipe full, which would wedge a chatty child.
#[allow(dead_code)]
fn drain(child: &mut Child) {
    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            for _ in BufReader::new(stdout).lines().map_while(Result::ok) {}
        });
    }
}

// ---------------------------------------------------------------------------------------------
// The model catalogue and the per-bot pin
// ---------------------------------------------------------------------------------------------

/// `GET /v1/models` and the per-driver sibling, in the shape the apps' model sheet reads.
#[test]
fn the_catalogue_names_what_the_driver_can_run_and_which_entry_is_the_default() {
    let server = serve("catalogue");
    let (status, created) = create(&server, json!({"name": "aria", "harness": "opencode"}));
    assert_eq!(status, 201, "create: {created}");

    // A driver that has told the host nothing answers the stub, and says which source won.
    let (status, body) = request(&server, "GET", "/v1/models?bot=aria", None);
    assert_eq!(status, 200, "catalogue: {body}");
    assert_eq!(body["driver"], "opencode");
    assert_eq!(body["bot"], "aria");
    assert_eq!(body["source"], "builtin", "no cache and no config: the stub: {body}");
    assert_eq!(body["authoritative"], false);
    let options = body["options"].as_array().expect("options");
    assert!(!options.is_empty(), "{body}");
    for option in options {
        for key in ["id", "provider", "label", "default"] {
            assert!(option.get(key).is_some(), "every option carries `{key}`: {option}");
        }
        // `id` is what a PATCH writes, `label` is what the sheet prints: `provider/model` and the
        // model alone, never the same string twice.
        let id = option["id"].as_str().expect("id");
        assert!(id.contains('/'), "{id}");
        assert_eq!(id, format!("{}/{}", option["provider"].as_str().unwrap(), option["label"].as_str().unwrap()));
    }
    assert_eq!(
        options.iter().filter(|o| o["default"] == true).count(),
        1,
        "exactly one entry is the default: {body}"
    );
    assert!(body["current"].is_null(), "an unpinned bot runs the driver's default: {body}");

    // A driver the host's table names, asked about directly: same body, no bot in it.
    let (status, by_driver) = request(&server, "GET", "/v1/harness/opencode/models", None);
    assert_eq!(status, 200, "{by_driver}");
    assert_eq!(by_driver["options"], body["options"]);
    assert_eq!(by_driver["source"], body["source"]);
    assert!(by_driver.get("bot").is_none(), "{by_driver}");

    // A driver this host does not have is a 404 that lists the ones it does.
    let (status, unknown) = request(&server, "GET", "/v1/harness/nope/models", None);
    assert_eq!(status, 404, "{unknown}");
    assert!(unknown["detail"].as_str().unwrap_or("").contains("opencode"), "{unknown}");

    // A bot that does not exist is a 404 with a sentence, not another bot's catalogue.
    let (status, missing) = request(&server, "GET", "/v1/models?bot=ghost", None);
    assert_eq!(status, 404, "{missing}");
    assert!(missing["detail"].as_str().unwrap_or("").contains("ghost"), "{missing}");
}

/// A pin written through `PATCH` is the model the *next turn* reads, and reading it back is the
/// roster the apps already fetch — not a second route that could disagree.
#[test]
fn a_patch_pins_the_model_and_the_roster_reads_it_back() {
    let server = serve("pin");
    create(&server, json!({"name": "aria", "harness": "opencode"})).0;
    // The driver's own config, so the catalogue is the driver's answer rather than the stub.
    let dir = server.home.join("harness/opencode/.cache/opencode");
    std::fs::create_dir_all(&dir).expect("driver cache");
    std::fs::write(
        dir.join("models.json"),
        r#"{"opencode-go": {"models": {"deepseek-v4.1-flash": {}, "kimi-k2": {}}}}"#,
    )
    .expect("models");

    let (status, body) = request(&server, "GET", "/v1/models?bot=aria", None);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["source"], "driver-models", "{body}");
    assert_eq!(body["authoritative"], true);

    // The patch: the model and the effort level, both recorded.
    let (status, edited) = request(
        &server,
        "PATCH",
        "/v1/bots/aria",
        Some(&json!({"model": "opencode-go/kimi-k2", "effort": "high"})),
    );
    assert_eq!(status, 200, "edit: {edited}");
    assert_eq!(edited["model"], "opencode-go/kimi-k2");
    assert_eq!(edited["effort"], "high");

    // Read back from the settings route…
    let (_, settings) = request(&server, "GET", "/v1/bots/aria", None);
    assert_eq!(settings["model"], "opencode-go/kimi-k2");
    assert_eq!(settings["effort"], "high");
    // …and from the roster, which is the list the apps already fetch.
    let (_, list) = request(&server, "GET", "/v1/bots", None);
    assert_eq!(list["bots"][0]["model"], "opencode-go/kimi-k2");
    assert_eq!(list["bots"][0]["effort"], "high");

    // The catalogue now names it as `current`, and the driver's own config carries it for the turn.
    let (_, catalog) = request(&server, "GET", "/v1/models?bot=aria", None);
    assert_eq!(catalog["current"]["id"], "opencode-go/kimi-k2");
    assert_eq!(catalog["current"]["provider"], "opencode-go");
    assert_eq!(catalog["current"]["label"], "kimi-k2");
    let config = std::fs::read_to_string(
        server.home.join("bots/aria/harness/.config/opencode/opencode.json"),
    )
    .expect("the config the driver reads its model from");
    assert!(config.contains("opencode-go/kimi-k2"), "{config}");

    // An effort the sheet could not have offered is refused with a sentence naming the levels.
    let (status, refused) = request(&server, "PATCH", "/v1/bots/aria", Some(&json!({"effort": "turbo"})));
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "invalid_effort");
    assert!(refused["detail"].as_str().unwrap_or("").contains("medium"), "{refused}");

    // "Provider default" clears the pin rather than storing a word the driver would read as a level.
    let (status, cleared) = request(&server, "PATCH", "/v1/bots/aria", Some(&json!({"effort": "default"})));
    assert_eq!(status, 200, "{cleared}");
    assert!(cleared["effort"].is_null(), "{cleared}");
}

/// A model naming a provider the host does not know is refused with the host's own sentence, and the
/// pin is untouched.
#[test]
fn an_unknown_provider_is_refused_with_a_sentence_and_changes_nothing() {
    let server = serve("unknown-model");
    create(&server, json!({"name": "aria", "harness": "opencode"})).0;
    let dir = server.home.join("harness/opencode/.cache/opencode");
    std::fs::create_dir_all(&dir).expect("driver cache");
    std::fs::write(
        dir.join("models.json"),
        r#"{"opencode-go": {"models": {"deepseek-v4.1-flash": {}}}}"#,
    )
    .expect("models");
    request(&server, "PATCH", "/v1/bots/aria", Some(&json!({"model": "opencode-go/deepseek-v4.1-flash"})));

    let (status, refused) = request(&server, "PATCH", "/v1/bots/aria", Some(&json!({"model": "nobody/nothing"})));
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unknown_provider");
    let detail = refused["detail"].as_str().expect("a sentence");
    assert!(detail.contains("nobody/nothing"), "the sentence names the model: {detail}");
    assert!(detail.contains("nobody"), "…and the provider: {detail}");
    assert!(detail.contains("opencode"), "…and the driver: {detail}");
    assert!(detail.contains("deepseek-v4.1-flash"), "…and what it could run instead: {detail}");

    // The old pin stands: a refused change is not a cleared one.
    let (_, settings) = request(&server, "GET", "/v1/bots/aria", None);
    assert_eq!(settings["model"], "opencode-go/deepseek-v4.1-flash");

    // A create with the same bad model is refused the same way, and makes nothing.
    let (status, refused) = create(&server, json!({"name": "bruno", "harness": "opencode", "model": "nobody/nothing"}));
    assert_eq!(status, 422, "{refused}");
    assert_eq!(refused["code"], "unknown_provider");
    assert!(!server.home.join("bots/bruno").exists(), "nothing was created");
}

/// `GET /v1/bots/{bot}/usage` and `GET /v1/usage`: the durable totals, for a page opened after the
/// turn's frame was published.
#[test]
fn usage_answers_zeros_before_any_turn_and_totals_what_the_store_holds() {
    let server = serve("usage");
    create(&server, json!({"name": "aria", "harness": "opencode"})).0;

    let (status, body) = request(&server, "GET", "/v1/bots/aria/usage", None);
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["bot"], "aria");
    assert_eq!(body["total"]["turns"], 0);
    assert_eq!(body["total"]["total_tokens"], 0);
    assert!(body["total"]["cost_usd"].is_null(), "nothing priced is not free: {body}");
    assert!(body["last"].is_null(), "{body}");

    let (status, host) = request(&server, "GET", "/v1/usage", None);
    assert_eq!(status, 200, "{host}");
    assert_eq!(host["host"]["turns"], 0);
    assert_eq!(host["count"], 0);

    let (status, missing) = request(&server, "GET", "/v1/bots/ghost/usage", None);
    assert_eq!(status, 404, "{missing}");
}
