//! The two integration keys, through the real `duned serve` binary.
//!
//! Composio and Tailscale are not harness drivers: they are host-level project keys the owner types
//! into the Integrations panel. This file proves the contract of their routes against one server
//! run, because a unit test cannot:
//!
//! * `GET|POST|DELETE /v1/integrations/{composio,tailscale}` are behind the device gate;
//! * a set answers a **mask** (`••••` + the last four) and the source in force — never the value,
//!   in the JSON or anywhere in the bytes;
//! * the file is `0600` in a `0700` folder under the state directory, and a delete removes it;
//! * Composio keeps working from `DUNE_COMPOSIO_API_KEY` when no key was stored, and the answer
//!   says `environment` — the old path still wins for a host that was configured before this route;
//! * a stored key beats the environment, which is what "saved from the app" has to mean;
//! * the audit records the integration's *name* and outcome, and no record carries the key.

use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(90);
const COMPOSIO_KEY: &str = "sk-live-0123456789abcd";
const TAILSCALE_KEY: &str = "tskey-api-0123456789wxyz";
const ENV_COMPOSIO: &str = "sk-env-9876543210mnop";

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-integrations-it-{tag}-{}-{nanos}",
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

/// Boot the real daemon. `env` is applied after `env_clear`, so a test can hand it a legacy key
/// without leaking this process's own environment into the host.
fn serve(tag: &str, env: &[(&str, String)]) -> Server {
    let home = scratch(tag);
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
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    let child = command.spawn().expect("spawn duned serve");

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

/// One request. Returns `(status, body_text)` — the text matters because "the key is not in the
/// answer" is a claim about the bytes on the wire, not about the fields a test chose to read.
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

fn key_path(server: &Server, name: &str) -> PathBuf {
    server.home.join("integrations").join(format!("{name}.key"))
}

#[test]
fn both_key_routes_are_gated_masked_stored_0600_and_audited_by_name() {
    let server = serve("keys", &[]);

    for name in ["composio", "tailscale"] {
        let path = format!("/v1/integrations/{name}");
        // The gate: no bearer, no answer, for all three verbs.
        assert_eq!(send(&server, "GET", &path, None, false).0, 401, "{path} GET is gated");
        assert_eq!(
            send(&server, "POST", &path, Some(r#"{"key":"whatever-long-enough"}"#), false).0,
            401,
            "{path} POST is gated"
        );
        assert_eq!(send(&server, "DELETE", &path, None, false).0, 401, "{path} DELETE is gated");
    }

    // A fresh host: listed, not configured, and the path it will be written to is stated.
    let (status, text) = send(&server, "GET", "/v1/integrations/composio", None, true);
    assert_eq!(status, 200, "{text}");
    let fresh = json_of(&text);
    assert_eq!(fresh["configured"], false);
    assert_eq!(fresh["mask"], Value::Null);
    assert_eq!(fresh["source"], "none");
    assert_eq!(fresh["path"], key_path(&server, "composio").to_string_lossy().as_ref());
    assert!(fresh["purpose"].as_str().unwrap_or("").contains("Composio"));

    // Store one. The answer is a mask and the source, and never the key.
    let body = json!({"key": COMPOSIO_KEY}).to_string();
    let (status, text) = send(&server, "POST", "/v1/integrations/composio", Some(&body), true);
    assert_eq!(status, 200, "{text}");
    let saved = json_of(&text);
    assert_eq!(saved["configured"], true);
    assert_eq!(saved["mask"], "••••abcd");
    assert_eq!(saved["source"], "stored");
    assert!(!text.contains(COMPOSIO_KEY), "the answer must not carry the key: {text}");

    // It is on disk, owner-only, in an owner-only folder, as one line.
    let file = key_path(&server, "composio");
    assert_eq!(mode_of(&file), 0o600, "the key file is owner-only");
    assert_eq!(mode_of(file.parent().expect("parent")), 0o700, "its folder is owner-only");
    assert_eq!(std::fs::read_to_string(&file).expect("read").trim(), COMPOSIO_KEY);

    // A read after the write says the same thing, still without the value.
    let (status, text) = send(&server, "GET", "/v1/integrations/composio", None, true);
    assert_eq!(status, 200);
    assert!(json_of(&text)["configured"].as_bool().unwrap_or(false));
    assert!(!text.contains(COMPOSIO_KEY));

    // Tailscale is a separate store: setting it leaves Composio alone.
    let body = json!({"key": TAILSCALE_KEY}).to_string();
    let (status, text) = send(&server, "POST", "/v1/integrations/tailscale", Some(&body), true);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["mask"], "••••wxyz");
    assert!(!text.contains(TAILSCALE_KEY));
    assert_eq!(std::fs::read_to_string(key_path(&server, "tailscale")).expect("read").trim(),
               TAILSCALE_KEY);

    // A short key is refused, and the refusal does not echo it.
    let body = json!({"key": "zzqqx"}).to_string();
    let (status, text) = send(&server, "POST", "/v1/integrations/composio", Some(&body), true);
    assert_eq!(status, 422, "{text}");
    assert_eq!(json_of(&text)["code"], "invalid_key");
    assert!(!text.contains("zzqqx"), "the refusal must not echo the key: {text}");

    // A body that is not JSON is answered with a fixed sentence, never the parser's quote.
    let (status, text) = send(&server, "POST", "/v1/integrations/composio", Some("not json"), true);
    assert_eq!(status, 422, "{text}");
    assert!(!text.contains("not json"), "the body must not be echoed: {text}");

    // Remove. The answer names the integration and what happened, and the file is gone.
    let (status, text) = send(&server, "DELETE", "/v1/integrations/composio", None, true);
    assert_eq!(status, 200, "{text}");
    let removed = json_of(&text);
    assert_eq!(removed["removed"], true);
    assert_eq!(removed["configured"], false);
    assert!(!file.exists(), "the key file is removed");

    // A second delete is not an error: another device already did it.
    let (status, text) = send(&server, "DELETE", "/v1/integrations/composio", None, true);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["removed"], false);

    // The audit names the integration and the outcome, and carries no key.
    let audit = std::fs::read_to_string(server.home.join("audit.jsonl")).unwrap_or_default();
    assert!(audit.contains("integrations.key_set"), "{audit}");
    assert!(audit.contains("integrations.key_removed"), "{audit}");
    for secret in [COMPOSIO_KEY, TAILSCALE_KEY] {
        assert!(!audit.contains(secret), "the audit must never carry a key: {audit}");
    }
}

#[test]
fn a_host_configured_the_old_way_still_works_and_the_answer_names_the_source() {
    // The environment the host has always accepted. Nothing is stored on this run.
    let server = serve("env", &[("DUNE_COMPOSIO_API_KEY", ENV_COMPOSIO.to_string())]);
    let (status, text) = send(&server, "GET", "/v1/integrations/composio", None, true);
    assert_eq!(status, 200, "{text}");
    let state = json_of(&text);
    assert_eq!(state["configured"], true, "the environment key is in force");
    assert_eq!(state["source"], "environment");
    assert_eq!(state["mask"], "••••mnop");
    assert!(!text.contains(ENV_COMPOSIO), "the environment key is not echoed either");

    // A key saved from an app wins over the environment — that is what "Save" has to mean.
    let body = json!({"key": COMPOSIO_KEY}).to_string();
    let (status, text) = send(&server, "POST", "/v1/integrations/composio", Some(&body), true);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["source"], "stored");
    assert_eq!(json_of(&text)["mask"], "••••abcd");

    // Removing the stored key falls back to the environment rather than to "not configured":
    // the host is still exactly as configured as it was before the app touched it.
    let (status, text) = send(&server, "DELETE", "/v1/integrations/composio", None, true);
    assert_eq!(status, 200, "{text}");
    let after = json_of(&text);
    assert_eq!(after["removed"], true);
    assert_eq!(after["configured"], true);
    assert_eq!(after["source"], "environment");

    // Tailscale has no environment key here, so it stays unset — the two do not share a source.
    let (status, text) = send(&server, "GET", "/v1/integrations/tailscale", None, true);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["configured"], false);
}

#[test]
fn the_providers_row_states_whether_the_driver_can_steer() {
    let server = serve("steer", &[]);
    let (status, text) = send(&server, "GET", "/v1/harness/providers", None, true);
    assert_eq!(status, 200, "{text}");
    let body = json_of(&text);
    let drivers = body["drivers"].as_array().expect("drivers");
    assert!(!drivers.is_empty(), "the driver table is never empty");
    for row in drivers {
        // The field exists on every row, and it agrees with the driver table: OpenCode has no
        // steering notification, so it is `false` rather than absent.
        let steer = row.get("steer").unwrap_or_else(|| panic!("{} has no steer field", row["driver"]));
        assert!(steer.is_boolean(), "{} steer is not a boolean", row["driver"]);
    }
    let opencode = drivers
        .iter()
        .find(|row| row["driver"] == "opencode")
        .expect("opencode row");
    assert_eq!(opencode["steer"], false, "opencode does not queue a second prompt mid-turn");
}
