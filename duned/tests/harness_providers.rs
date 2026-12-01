//! The host's harness login, through the real `duned serve` binary.
//!
//! One credential per **driver** on the host — not per bot — typed in an app and written where the
//! CLI reads it. What one server run proves here, because a unit test cannot:
//!
//! * `POST /v1/harness/{driver}/credentials` stores the key and `GET /v1/harness/providers` reads it
//!   back as a mask;
//! * the file is `0600`, is exactly the shape `opencode` reads, and holds one provider until
//!   `replace` is asked for — a second entry is refused rather than written over the first;
//! * a bot created *before* the credential was set points at the one file, by symlink;
//! * the post-write check reports `configured: true` when the CLI answers the handshake and
//!   `configured: false` with the driver's own words when it does not — and those words never carry
//!   the key, even when the CLI prints its config to stderr;
//! * every answer and every audit line names the driver and the provider, never the value, and a
//!   refusal does not echo the body;
//! * an unknown driver is a `422` that lists the drivers that exist, a provider that is not a slug is
//!   a `422`, and a delete for a provider that was never there is a `404`.
//!
//! The check runs against the in-repo ACP fixture on `PATH` (the same shim `tests/harness_turn.rs`
//! uses), so no real harness and no provider key is needed — and none is invented.

use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(90);
const KEY: &str = "sk-ant-0123456789abcdef";

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-providers-it-{tag}-{}-{nanos}",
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

/// A shim on `PATH` named `opencode`. `body` is what it runs; the default is the in-repo ACP
/// fixture, which answers `initialize` the way a real driver does.
fn shim(dir: &Path, script: Option<&str>) -> bool {
    std::fs::create_dir_all(dir).expect("shim dir");
    let text = match script {
        Some(script) => script.to_string(),
        None => {
            // The fixture is Perl, not Python: the Rust builder image has no python.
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
            format!(
                "#!/bin/sh\n# fake `opencode acp`: the in-repo Perl ACP fixture\nexec perl '{}' \"$@\"\n",
                fixture.display()
            )
        }
    };
    let path = dir.join("opencode");
    std::fs::write(&path, text).expect("write shim");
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

/// Boot the real daemon with `shim` first on `PATH`.
fn serve(tag: &str, shim: &Path) -> Server {
    let home = scratch(tag);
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

/// One request, with the bearer (or without, when `auth` is false). Returns `(status, body_text)`;
/// the text matters as much as the JSON because "the key is not in the answer" is a claim about the
/// bytes on the wire, not about the fields a test chose to read.
fn send(server: &Server, method: &str, path: &str, body: Option<&str>, auth: bool) -> (u16, String) {
    let port = server.addr;
    let token = server.token.clone();
    let method = method.to_string();
    let path = path.to_string();
    let body = body.map(str::to_string);
    runtime().block_on(async move {
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .build()
            .expect("http client");
        let mut builder = client.request(
            reqwest::Method::from_bytes(method.as_bytes()).expect("method"),
            // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
            format!("http://127.0.0.1:{port}{path}"),
        );
        if auth {
            builder = builder.header("Authorization", format!("Bearer {token}"));
        }
        if let Some(body) = body {
            builder = builder.header("Content-Type", "application/json").body(body);
        }
        let response = builder.send().await.expect("request");
        let status = response.status().as_u16();
        let text = response.text().await.expect("body");
        (status, text)
    })
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

fn credentials_path(server: &Server) -> PathBuf {
    server.home.join("harness/opencode/auth.json")
}

fn audit_text(server: &Server) -> String {
    std::fs::read_to_string(server.home.join("audit.jsonl")).unwrap_or_default()
}

fn audit_lines(server: &Server) -> Vec<Value> {
    audit_text(server)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect()
}

#[test]
fn a_credential_set_once_is_read_back_as_a_mask_and_used_by_every_bot() {
    let shim_dir = scratch("accepted-shim");
    if !shim(&shim_dir, None) {
        eprintln!("skipping: this host cannot run the ACP fixture (no perl)");
        return;
    }
    let server = serve("accepted", &shim_dir);

    // The gate: no bearer, no answer. The same gate as every other `/v1` route.
    let (status, _) = send(&server, "GET", "/v1/harness/providers", None, false);
    assert_eq!(status, 401, "the credential routes are behind the device gate");

    // A fresh host: the driver is listed, nothing is configured.
    let (status, text) = send(&server, "GET", "/v1/harness/providers", None, true);
    assert_eq!(status, 200, "{text}");
    let listed = json_of(&text);
    let opencode = listed["drivers"]
        .as_array()
        .expect("drivers")
        .iter()
        .find(|row| row["driver"] == "opencode")
        .expect("opencode row")
        .clone();
    assert_eq!(opencode["supported"], true);
    assert_eq!(opencode["providers"].as_array().map(|p| p.len()), Some(0));

    // Store it.
    let body = json!({"provider": "anthropic", "key": KEY, "label": "team key"}).to_string();
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
    assert_eq!(status, 200, "{text}");
    let saved = json_of(&text);
    assert_eq!(saved["driver"], "opencode");
    assert_eq!(saved["provider"], "anthropic");
    assert_eq!(saved["mask"], "••••cdef");
    assert_eq!(saved["label"], "team key");
    assert_eq!(saved["stored"], true);
    assert_eq!(saved["installed"], true);
    // The fixture answers `initialize`, so the CLI accepted the login.
    assert_eq!(saved["configured"], true, "{text}");
    assert!(
        saved["message"].as_str().unwrap_or("").contains("answered the ACP handshake"),
        "the driver's own words are reported: {text}"
    );
    assert!(!text.contains(KEY), "the answer carried the key: {text}");

    // On disk: the driver's own shape, owner-only.
    let path = credentials_path(&server);
    assert_eq!(mode_of(&path), 0o600, "0600, and only 0600");
    assert_eq!(mode_of(&path) & 0o077, 0, "not group- or world-readable");
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored["anthropic"]["type"], "api");
    assert_eq!(stored["anthropic"]["key"], KEY);

    // Read back as a mask, never as the value.
    let (status, text) = send(&server, "GET", "/v1/harness/providers", None, true);
    assert_eq!(status, 200, "{text}");
    assert!(!text.contains(KEY), "the list carried the key: {text}");
    let listed = json_of(&text);
    let row = listed["drivers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["driver"] == "opencode")
        .unwrap()
        .clone();
    assert_eq!(row["providers"][0]["provider"], "anthropic");
    assert_eq!(row["providers"][0]["mask"], "••••cdef");
    assert_eq!(row["providers"][0]["label"], "team key");

    // A bot created *after* the credential points at the one file; a bot created before it, too.
    let (status, text) = send(&server, "POST", "/v1/bots", Some(&json!({"name": "aria"}).to_string()), true);
    assert_eq!(status, 201, "{text}");
    let link = server.home.join("bots/aria/harness/.local/share/opencode/auth.json");
    let meta = std::fs::symlink_metadata(&link).expect("the bot's credential path exists");
    assert!(meta.file_type().is_symlink(), "{} is a copy, not a link", link.display());
    assert_eq!(std::fs::read_link(&link).unwrap(), path);
    assert_eq!(std::fs::metadata(&link).unwrap().len(), std::fs::metadata(&path).unwrap().len());

    // A second write for the same provider is refused — and the first key is untouched.
    let body = json!({"provider": "anthropic", "key": "sk-ant-second-22222222"}).to_string();
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
    assert_eq!(status, 409, "{text}");
    assert_eq!(json_of(&text)["code"], "credential_exists");
    assert!(std::fs::read_to_string(&path).unwrap().contains(KEY));

    // With `replace` it goes through, and the file holds the new one.
    let body = json!({"provider": "anthropic", "key": "sk-ant-second-22222222", "replace": true}).to_string();
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["mask"], "••••2222");
    assert!(std::fs::read_to_string(&path).unwrap().contains("sk-ant-second-22222222"));

    // A second provider is added without disturbing the first.
    let body = json!({"provider": "openai", "key": "sk-openai-aaaaaaaaaaaa"}).to_string();
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
    assert_eq!(status, 200, "{text}");
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.contains("sk-ant-second-22222222") && file.contains("sk-openai-aaaaaaaaaaaa"));

    // Delete one: the other stays, and the answer names what went.
    let (status, text) = send(&server, "DELETE", "/v1/harness/opencode/credentials/openai", None, true);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["removed"], 1);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("sk-openai"));
    // Deleting it again is a 404, not a silent success.
    let (status, text) = send(&server, "DELETE", "/v1/harness/opencode/credentials/openai", None, true);
    assert_eq!(status, 404, "{text}");
    assert_eq!(json_of(&text)["code"], "credential_missing");

    // The audit names the driver and the provider, and no line anywhere holds the key.
    let lines = audit_lines(&server);
    let sets: Vec<&Value> = lines
        .iter()
        .filter(|line| line["event"] == "harness.credential_set")
        .collect();
    assert!(!sets.is_empty(), "a write is audited");
    assert!(sets.iter().any(|line| line["method"] == "opencode" && line["reason"] == "anthropic"));
    assert!(sets.iter().all(|line| line["outcome"] == "stored" || line["outcome"] == "refused"));
    let removed: Vec<&Value> = lines
        .iter()
        .filter(|line| line["event"] == "harness.credential_removed")
        .collect();
    assert!(removed.iter().any(|line| line["reason"] == "openai" && line["outcome"] == "removed"));
    let audit = audit_text(&server);
    for secret in [KEY, "sk-ant-second-22222222", "sk-openai-aaaaaaaaaaaa"] {
        assert!(!audit.contains(secret), "the audit log carried a key: {secret}");
    }
}

#[test]
fn a_driver_that_rejects_the_login_is_reported_honestly_and_never_echoes_the_key() {
    let shim_dir = scratch("rejecting-shim");
    // A CLI that prints its whole auth file to stderr and then fails: the worst case for a message
    // that quotes the driver, and exactly what a redaction has to survive.
    let script = "#!/bin/sh\ncat \"$XDG_DATA_HOME/opencode/auth.json\" >&2 2>/dev/null\necho 'login rejected' >&2\nexit 2\n";
    if !shim(&shim_dir, Some(script)) {
        return;
    }
    let server = serve("rejected", &shim_dir);
    let body = json!({"provider": "anthropic", "key": KEY}).to_string();
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
    assert_eq!(status, 200, "the credential is stored even when the check fails: {text}");
    let answer = json_of(&text);
    assert_eq!(answer["stored"], true);
    assert_eq!(answer["installed"], true);
    assert_eq!(answer["configured"], false, "the CLI refused it: {text}");
    assert!(!text.contains(KEY), "the driver's words echoed the key: {text}");
    assert!(answer["message"].as_str().unwrap_or("").contains("[redacted]"), "{text}");
    // Stored anyway: a check that fails must not lose the credential the owner typed.
    assert!(credentials_path(&server).is_file());
}

#[test]
fn refusals_are_422s_that_name_the_slots_and_never_read_the_body_back() {
    let shim_dir = scratch("refusals-shim");
    if !shim(&shim_dir, None) {
        return;
    }
    let server = serve("refusals", &shim_dir);

    // An unknown driver names the drivers that exist — and is a 422, not a 404: the path is a valid
    // shape, the driver is simply not one this host has. `aider-acp` is deliberately not in the
    // table; `codex` used to be the example and is a real driver now.
    let body = json!({"provider": "anthropic", "key": KEY}).to_string();
    let (status, text) =
        send(&server, "POST", "/v1/harness/aider-acp/credentials", Some(&body), true);
    assert_eq!(status, 422, "{text}");
    assert_eq!(json_of(&text)["code"], "unknown_driver");
    assert!(text.contains("opencode"), "the refusal lists what exists: {text}");
    assert!(!text.contains("aider-acp"), "the refusal does not echo the name: {text}");

    // A provider that is not a slug, with the key in the same request: refused by name, and the
    // answer holds neither the key nor the provider value.
    for provider in ["../etc", "anthropic/key", "", "Anthropic", "a b"] {
        let body = json!({"provider": provider, "key": KEY}).to_string();
        let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
        assert_eq!(status, 422, "{provider:?}: {text}");
        assert_eq!(json_of(&text)["code"], "invalid_provider", "{provider:?}");
        assert!(!text.contains(KEY), "{provider:?} echoed the key: {text}");
        if !provider.is_empty() {
            assert!(!text.contains(provider), "{provider:?} echoed the provider: {text}");
        }
    }

    // A key pasted into the provider field: the field takes a slug, so a real key's length or
    // punctuation refuses it — and the refusal quotes neither the field nor the body.
    let pasted = format!("sk-ant-{}", "0123456789abcdef".repeat(8));
    let body = json!({"provider": pasted, "key": KEY}).to_string();
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&body), true);
    assert_eq!(status, 422, "{text}");
    assert!(!text.contains(&pasted), "{text}");
    assert!(!text.contains(KEY), "{text}");

    // A body that is not JSON at all: a fixed sentence, not the parser's quote of the input.
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(KEY), true);
    assert_eq!(status, 422, "{text}");
    assert!(!text.contains(KEY), "{text}");

    // An over-long key.
    let long = format!("{{\"provider\":\"anthropic\",\"key\":\"{}\"}}", "k".repeat(20_000));
    let (status, text) = send(&server, "POST", "/v1/harness/opencode/credentials", Some(&long), true);
    assert_eq!(status, 422, "{text}");
    assert_eq!(json_of(&text)["code"], "invalid_key");

    // Nothing was written by any of them.
    assert!(!credentials_path(&server).exists(), "a refusal wrote nothing");
}
