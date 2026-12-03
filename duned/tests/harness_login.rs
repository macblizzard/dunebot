//! The three-harness Providers panel, through the real `duned serve` binary.
//!
//! What one server run proves here, because a unit test cannot:
//!
//! * `GET /v1/providers` answers exactly three drivers, in table order (opencode, `omp`, codex), each
//!   with install state, version, transport and a login object whose setup names its kind;
//! * a Codex login start answers 202 with the link **and** the device code its CLI printed, the poll
//!   reports `pending` until `auth.json` appears, and then reports `ready` with the account that file
//!   names;
//! * a Codex whose CLI prints no link is refused in one sentence that offers the key path;
//! * a key written for opencode and for `omp` comes back as a mask, never a value, with the file at
//!   `0600` (opencode's `auth.json`) or through the CLI's own importer (`omp auth import`);
//! * one bot per harness can be created, and `GET /v1/models?bot=` answers each bot's own driver;
//! * a turn on an installed-but-unsigned harness is refused with the sentence naming the login;
//! * refusals (unknown harness, unknown login id, unknown provider) are 4xx with one sentence.
//!
//! Every CLI is a shell shim on `PATH`, so no real harness and no provider key is needed — and none is
//! invented.

use serde_json::{json, Value};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TIMEOUT: Duration = Duration::from_secs(120);
const OPENCODE_KEY: &str = "sk-ant-api03-testopencodekey0001";
const OMP_KEY: &str = "sk-ant-api03-testompkey00000001";

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-login-it-{tag}-{}-{nanos}",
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

fn write_shim(dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).expect("write shim");
    let mut perms = std::fs::metadata(&path).expect("metadata").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).expect("chmod shim");
}

/// The three CLIs plus Codex's ACP adapter, as shims that answer the way the real ones do for the
/// facts this suite reads: versions, a codex device flow that prints a link and a code, and an omp
/// importer that records what it was given instead of encrypting it.
fn shims(dir: &Path, codex_prints_a_link: bool) {
    std::fs::create_dir_all(dir).expect("shim dir");
    let codex_login = if codex_prints_a_link {
        r#"  login)
    if [ "$2" = "status" ]; then echo "Logged in using ChatGPT"; exit 0; fi
    echo "Starting local login server..."
    echo "Open https://chatgpt.example/device and enter code: WDJB-MJHT"
    sleep 25
    ;;
"#
    } else {
        r#"  login)
    if [ "$2" = "status" ]; then echo "Not logged in"; exit 1; fi
    echo "device code authentication is disabled for this account" >&2
    exit 1
    ;;
"#
    };
    write_shim(
        dir,
        "codex",
        &format!(
            r#"#!/bin/sh
case "$1" in
  --version) echo "codex-cli 0.172.0" ;;
{codex_login}  debug) printf '%s\n' '{{"models":[{{"slug":"gpt-5.4-codex","display":"GPT-5.4 Codex"}},{{"slug":"gpt-5-mini","display":"GPT-5 mini"}}]}}' ;;
  *) echo "codex shim: $*" ;;
esac
"#
        ),
    );
    write_shim(
        dir,
        "codex-acp",
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"codex-acp 2.12.1\"; exit 0; fi\nsleep 25\n",
    );
    write_shim(
        dir,
        "omp",
        r#"#!/bin/sh
case "$1" in
  --version) echo "omp/19.4.0" ;;
  auth)
    case "$2" in
      import)
        payload=$(cat)
        printf '%s' "$payload" > "$HOME/omp-import.json"
        mkdir -p "$PI_CODING_AGENT_DIR"
        : > "$PI_CODING_AGENT_DIR/agent.db"
        echo "Imported 1 credential(s)."
        ;;
      export) echo '{"version":1,"credentials":[]}' ;;
    esac ;;
  acp) sleep 25 ;;
  models)
    # `omp models --json` — its own machine-readable registry (`{"models":[…]}`), which is what the
    # catalogue parses for `omp`. One chat model is enough for the sheet to have an answer.
    printf '%s\n' '{"models":[{"provider":"anthropic","id":"claude-haiku-4-5","kind":"chat","selector":"anthropic/claude-haiku-4-5","contextWindow":200000}]}'
    ;;
  *) echo "omp shim: $*" ;;
esac
"#,
    );
    write_shim(
        dir,
        "dsh",
        "#!/bin/sh\ncase \"$1\" in\n  --version) echo \"0.2.2-rc.5\" ;;\n  --profile) sleep 25 ;;\nesac\n",
    );
    write_shim(
        dir,
        "opencode",
        "#!/bin/sh\ncase \"$1\" in\n  --version) echo \"2.4.3\" ;;\n  models) printf '%s\\n' 'opencode-go/deepseek-v4.1-flash' ;;\n  acp) sleep 25 ;;\nesac\n",
    );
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

/// One request with the device bearer. Returns `(status, body_text)` — the text matters because "no
/// key came back" is a claim about the bytes on the wire.
fn send(server: &Server, method: &str, path: &str, body: Option<&str>) -> (u16, String) {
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
        builder = builder.header("Authorization", format!("Bearer {token}"));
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

#[test]
fn the_panel_answers_four_harnesses_in_order_with_a_login_each() {
    let shim_dir = scratch("panel-shim");
    shims(&shim_dir, true);
    let server = serve("panel", &shim_dir);

    let (status, text) = send(&server, "GET", "/v1/providers", None);
    assert_eq!(status, 200, "{text}");
    let body = json_of(&text);
    let drivers = body["drivers"].as_array().expect("drivers array");
    assert_eq!(body["count"], json!(4));
    let ids: Vec<&str> = drivers.iter().filter_map(|d| d["id"].as_str()).collect();
    assert_eq!(ids, vec!["opencode", "omp", "codex", "dsh"], "{text}");

    for driver in drivers {
        let id = driver["id"].as_str().expect("id");
        assert!(driver["label"].as_str().map(str::is_empty) == Some(false), "{id}");
        assert_eq!(driver["installed"], json!(true), "{id}: {text}");
        assert!(driver["version"].as_str().is_some(), "{id}: {text}");
        assert!(["acp", "acp-adapter"].contains(&driver["transport"].as_str().unwrap()), "{id}");
        let login = &driver["login"];
        assert!(["none", "pending", "ready"].contains(&login["state"].as_str().unwrap()), "{id}");
        let setup = &login["setup"];
        assert!(
            ["chatgpt", "provider-picker", "config-file"].contains(&setup["kind"].as_str().unwrap()),
            "{id}"
        );
        assert!(setup["instructions"].as_str().map(str::is_empty) == Some(false), "{id}");
        assert!(setup.get("url").is_some(), "{id}");
        assert!(setup.get("code").is_some(), "{id}");
        if setup["kind"] == json!("provider-picker") {
            let providers = setup["providers"].as_array().expect("providers array");
            assert!(!providers.is_empty(), "{id} offers no providers");
            for entry in providers {
                assert!(entry["id"].as_str().is_some(), "{id}");
                assert!(entry["label"].as_str().is_some(), "{id}");
                assert!(entry["has_key"].is_boolean(), "{id}");
            }
        }
    }
    // The transports are the ones the table names: opencode and omp speak ACP themselves, Codex goes
    // through its adapter.
    assert_eq!(drivers[0]["transport"], json!("acp"));
    assert_eq!(drivers[1]["transport"], json!("acp"));
    assert_eq!(drivers[2]["transport"], json!("acp-adapter"));
    assert_eq!(drivers[2]["version"], json!("0.172.0"));
    assert_eq!(drivers[2]["login"]["setup"]["kind"], json!("chatgpt"));
    assert_eq!(drivers[3]["transport"], json!("acp"));
    assert_eq!(drivers[3]["login"]["setup"]["kind"], json!("provider-picker"));
    assert_eq!(drivers[0]["login"]["state"], json!("none"));
}

#[test]
fn a_codex_login_answers_a_link_and_a_code_and_then_ready_with_the_account() {
    let shim_dir = scratch("codex-login-shim");
    shims(&shim_dir, true);
    let server = serve("codex-login", &shim_dir);

    let (status, text) = send(&server, "POST", "/v1/providers/codex/login", None);
    assert_eq!(status, 202, "{text}");
    let body = json_of(&text);
    let login_id = body["login_id"].as_str().expect("login_id").to_string();
    assert!(login_id.starts_with("lgn_"), "{text}");
    assert_eq!(body["url"], json!("https://chatgpt.example/device"), "{text}");
    assert_eq!(body["code"], json!("WDJB-MJHT"), "{text}");
    assert!(body["instructions"].as_str().unwrap().contains("enter the code"), "{text}");

    // Pending until the CLI writes the file.
    let (status, text) =
        send(&server, "GET", &format!("/v1/providers/codex/login/{login_id}"), None);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["state"], json!("pending"), "{text}");

    // The login is the file `codex login` writes: harness/codex/auth.json, because CODEX_HOME is the
    // driver directory.
    let payload = base64url(br#"{"email":"owner@example.com"}"#);
    let auth = json!({
        "tokens": {"id_token": format!("header.{payload}.sig"), "account_id": "acct_1"},
        "last_refresh": "2026-11-30T00:00:00Z"
    });
    let auth_path = server.home.join("harness/codex/auth.json");
    std::fs::create_dir_all(auth_path.parent().unwrap()).expect("codex home");
    std::fs::write(&auth_path, auth.to_string()).expect("auth.json");

    let (status, text) =
        send(&server, "GET", &format!("/v1/providers/codex/login/{login_id}"), None);
    assert_eq!(status, 200, "{text}");
    let polled = json_of(&text);
    assert_eq!(polled["state"], json!("ready"), "{text}");
    assert_eq!(polled["account"], json!("owner@example.com"), "{text}");

    // …and the panel now reports it ready.
    let (_, text) = send(&server, "GET", "/v1/providers", None);
    let body = json_of(&text);
    let codex = body["drivers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["id"] == json!("codex"))
        .expect("codex row");
    assert_eq!(codex["login"]["state"], json!("ready"), "{text}");
    assert_eq!(codex["login"]["account"], json!("owner@example.com"), "{text}");
}

#[test]
fn a_codex_login_that_prints_no_link_is_refused_in_one_sentence_and_offers_the_key() {
    let shim_dir = scratch("codex-blocked-shim");
    shims(&shim_dir, false);
    let server = serve("codex-blocked", &shim_dir);

    let (status, text) = send(&server, "POST", "/v1/providers/codex/login", None);
    assert_eq!(status, 409, "{text}");
    let body = json_of(&text);
    assert_eq!(body["error"], json!("login_unavailable"), "{text}");
    let detail = body["detail"].as_str().expect("detail");
    assert!(detail.ends_with('.'), "one sentence: {detail}");
    assert!(!detail.contains(". "), "one sentence: {detail}");
    assert!(detail.contains("API key"), "{detail}");
    assert!(detail.contains("https://platform.openai.com/api-keys"), "{detail}");
    // The child's own words are not repeated as the answer.
    assert!(!detail.contains("device code authentication is disabled"), "{detail}");
}

// omp's own importer takes the Go key under the provider id omp knows, and the picker says so.
//
// The row exists because the owner hit its absence, and the *shape* is the point: the key goes to
// `omp auth import -` under `opencode-go` — the id omp's built-in Go provider is registered as, whose
// base URL (`https://opencode.ai/inference/go/v1`) omp carries itself. Nothing is written to
// `models.yml`: a hand-written provider entry there would shadow the built-in one with a definition
// that has no model list, which is a login nothing can select.
#[test]
fn omp_hands_the_opencode_go_key_to_its_own_importer_under_the_id_it_knows() {
    let shim_dir = scratch("omp-go-shim");
    shims(&shim_dir, true);
    let server = serve("omp-go", &shim_dir);

    // The panel's answer names the row, so a phone can draw it without a second request.
    let (status, text) = send(&server, "GET", "/v1/providers", None);
    assert_eq!(status, 200, "{text}");
    let listed = json_of(&text);
    let omp = listed["drivers"]
        .as_array()
        .expect("drivers")
        .iter()
        .find(|row| row["id"] == json!("omp"))
        .expect("omp row");
    let picker = omp["login"]["setup"]["providers"].as_array().expect("setup providers");
    let row = picker
        .iter()
        .find(|entry| entry["id"] == json!("opencode-go"))
        .unwrap_or_else(|| panic!("omp offers no opencode-go: {omp}"));
    assert_eq!(row["label"], json!("OpenCode Go"), "{omp}");
    assert!(
        !picker.iter().any(|entry| entry["id"] == json!("opencode")),
        "`opencode` is not an omp provider id: {omp}"
    );

    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/omp/providers/opencode-go",
        Some(&json!({"key": OMP_KEY}).to_string()),
    );
    assert_eq!(status, 200, "{text}");
    assert!(!text.contains(OMP_KEY), "the key must not come back: {text}");
    assert_eq!(json_of(&text)["provider"], json!("opencode-go"), "{text}");

    // What the CLI was handed: the provider id omp knows, an api_key credential, the pasted key.
    let handed: Value = serde_json::from_str(
        &std::fs::read_to_string(server.home.join("harness/omp/omp-import.json")).expect("import file"),
    )
    .expect("import json");
    assert_eq!(handed["credentials"][0]["provider"], json!("opencode-go"), "{handed}");
    assert_eq!(handed["credentials"][0]["credential"]["type"], json!("api_key"));
    assert_eq!(handed["credentials"][0]["credential"]["key"], json!(OMP_KEY));
    assert!(server.home.join("harness/omp/agent.db").is_file(), "omp store was not created");

    // An id omp does not have is refused *here*, in one sentence, instead of being imported into a
    // store omp ignores: `omp auth import` accepts any string.
    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/omp/providers/not-a-provider",
        Some(&json!({"key": OMP_KEY}).to_string()),
    );
    assert_eq!(status, 422, "{text}");
    assert_eq!(json_of(&text)["error"], json!("unknown_provider"), "{text}");
    assert!(text.contains("opencode-go"), "the refusal names what it does know: {text}");
}

#[test]
fn a_key_for_opencode_and_for_omp_comes_back_masked_and_nothing_reads_it_back() {
    let shim_dir = scratch("keys-shim");
    shims(&shim_dir, true);
    let server = serve("keys", &shim_dir);

    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/opencode/providers/anthropic",
        Some(&json!({"key": OPENCODE_KEY}).to_string()),
    );
    assert_eq!(status, 200, "{text}");
    let body = json_of(&text);
    assert_eq!(body["provider"], json!("anthropic"), "{text}");
    assert!(body["mask"].as_str().map(|m| !m.is_empty()) == Some(true), "{text}");
    assert!(!text.contains(OPENCODE_KEY), "the key must not come back: {text}");

    // opencode's own file, 0600, in the shape opencode reads.
    let path = server.home.join("harness/opencode/auth.json");
    assert_eq!(mode_of(&path), 0o600, "{}", path.display());
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(stored["anthropic"]["key"], json!(OPENCODE_KEY));
    assert_eq!(stored["anthropic"]["type"], json!("api"));

    // omp has no plain file: the key goes through `omp auth import -`, and the shim records what it
    // was handed so the test can prove the shape reached the CLI's own importer.
    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/omp/providers/anthropic",
        Some(&json!({"key": OMP_KEY}).to_string()),
    );
    assert_eq!(status, 200, "{text}");
    assert!(!text.contains(OMP_KEY), "the key must not come back: {text}");
    assert!(json_of(&text)["mask"].as_str().map(str::is_empty) == Some(false), "{text}");
    let handed: Value = serde_json::from_str(
        &std::fs::read_to_string(server.home.join("harness/omp/omp-import.json")).expect("import file"),
    )
    .expect("import json");
    assert_eq!(handed["credentials"][0]["provider"], json!("anthropic"));
    assert_eq!(handed["credentials"][0]["credential"]["type"], json!("api_key"));
    assert_eq!(handed["credentials"][0]["credential"]["key"], json!(OMP_KEY));
    assert!(server.home.join("harness/omp/agent.db").is_file(), "omp store was not created");

    // Codex takes the same route with its own file shape: an API key in the auth.json it reads.
    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/codex/providers/openai",
        Some(&json!({"key": "sk-proj-testcodexkey0000001"}).to_string()),
    );
    assert_eq!(status, 200, "{text}");
    assert!(!text.contains("sk-proj-testcodexkey0000001"), "{text}");
    let codex_auth = server.home.join("harness/codex/auth.json");
    assert_eq!(mode_of(&codex_auth), 0o600, "{}", codex_auth.display());
    let codex_stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&codex_auth).unwrap()).unwrap();
    assert_eq!(codex_stored["OPENAI_API_KEY"], json!("sk-proj-testcodexkey0000001"));


    // The panel draws both as held, and never shows a value.
    let (_, text) = send(&server, "GET", "/v1/providers", None);
    assert!(!text.contains(OPENCODE_KEY) && !text.contains(OMP_KEY), "{text}");
    let body = json_of(&text);
    let rows = body["drivers"].as_array().unwrap();
    let opencode = rows.iter().find(|d| d["id"] == json!("opencode")).unwrap();
    let anthropic = opencode["login"]["setup"]["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == json!("anthropic"))
        .unwrap();
    assert_eq!(anthropic["has_key"], json!(true));

    // Deleting clears it, for both sinks.
    let (status, text) = send(&server, "DELETE", "/v1/providers/opencode/providers/anthropic", None);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["deleted"], json!(true));
    assert!(!server.home.join("harness/opencode/auth.json").exists());
    let (status, text) = send(&server, "DELETE", "/v1/providers/omp/providers/anthropic", None);
    assert_eq!(status, 200, "{text}");
    assert!(!server.home.join("harness/omp/agent.db").exists());
    let (status, text) = send(&server, "DELETE", "/v1/providers/codex/providers/openai", None);
    assert_eq!(status, 200, "{text}");
    assert!(!server.home.join("harness/codex/auth.json").exists());

    // A second delete is a 404, not a silent success.
    let (status, text) = send(&server, "DELETE", "/v1/providers/opencode/providers/anthropic", None);
    assert_eq!(status, 404, "{text}");
}

#[test]
fn one_bot_per_harness_and_each_answers_its_own_catalogue() {
    let shim_dir = scratch("bots-shim");
    shims(&shim_dir, true);
    let server = serve("bots", &shim_dir);
    // Codex can only run once it is signed in; the bot below is created before that on purpose.
    let payload = base64url(br#"{"email":"owner@example.com"}"#);
    let auth = json!({"tokens": {"id_token": format!("header.{payload}.sig")}});
    let auth_path = server.home.join("harness/codex/auth.json");
    std::fs::create_dir_all(auth_path.parent().unwrap()).unwrap();
    std::fs::write(&auth_path, auth.to_string()).unwrap();
    // opencode is signed in too, so its own `models` command is the catalogue's source.
    let open_auth = server.home.join("harness/opencode/auth.json");
    std::fs::create_dir_all(open_auth.parent().unwrap()).unwrap();
    std::fs::write(&open_auth, json!({"opencode-go": {"type": "api", "key": "sk-test-0001"}}).to_string()).unwrap();
    // omp is signed in through its own importer, as the key route does it.
    std::fs::create_dir_all(server.home.join("harness/omp")).unwrap();
    std::fs::write(server.home.join("harness/omp/agent.db"), b"store").unwrap();
    std::fs::write(
        server.home.join("harness/omp/providers.json"),
        json!({"providers": {"anthropic": {"mask": "sk-a…0001", "updated_at": 1.0}}}).to_string(),
    )
    .unwrap();

    for (bot, harness) in [("openc", "opencode"), ("ompy", "omp"), ("codexy", "codex")] {
        let (status, text) = send(
            &server,
            "POST",
            "/v1/bots",
            Some(&json!({"name": bot, "harness": harness}).to_string()),
        );
        assert_eq!(status, 201, "{harness}: {text}");
        assert_eq!(json_of(&text)["harness"], json!(harness), "{text}");
    }

    for (bot, harness) in [("openc", "opencode"), ("ompy", "omp"), ("codexy", "codex")] {
        let (status, text) = send(&server, "GET", &format!("/v1/models?bot={bot}"), None);
        assert_eq!(status, 200, "{harness}: {text}");
        let body = json_of(&text);
        assert_eq!(body["driver"], json!(harness), "{bot} answered another driver: {text}");
        assert!(
            body["options"].as_array().map(|m| !m.is_empty()) == Some(true),
            "{bot} has no models: {text}"
        );
    }

    // Codex's list is Codex's own: `codex debug models --bundled`, parsed as `provider/model`.
    let (_, text) = send(&server, "GET", "/v1/models?bot=codexy", None);
    let body = json_of(&text);
    assert_eq!(body["driver"], json!("codex"));
    let ids: Vec<String> = body["options"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    assert!(
        ids.iter().any(|id| id == "openai/gpt-5.4-codex"),
        "codex catalogue: {ids:?} in {text}"
    );

    // The per-driver models route answers the same catalogue without a bot in it.
    let (status, text) = send(&server, "GET", "/v1/providers/codex/models", None);
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["driver"], json!("codex"), "{text}");
    let (status, text) = send(&server, "GET", "/v1/providers/aider/models", None);
    assert_eq!(status, 422, "{text}");
}

#[test]
fn a_turn_on_an_installed_but_unsigned_harness_names_the_missing_login() {
    let shim_dir = scratch("gate-shim");
    shims(&shim_dir, true);
    let server = serve("gate", &shim_dir);

    // A bot bound to omp, which is installed here and has no key: the bot exists, its turn refuses.
    let (status, text) = send(
        &server,
        "POST",
        "/v1/bots",
        Some(&json!({"name": "unsigned", "harness": "omp"}).to_string()),
    );
    assert_eq!(status, 201, "{text}");

    let (status, text) = send(
        &server,
        "POST",
        "/v1/bots/unsigned/messages",
        Some(&json!({"text": "hello"}).to_string()),
    );
    assert_eq!(status, 409, "{text}");
    let body = json_of(&text);
    assert_eq!(body["error"], json!("harness_not_signed_in"), "{text}");
    let detail = body["detail"].as_str().expect("detail");
    assert!(detail.ends_with('.'), "one sentence: {detail}");
    assert!(!detail.contains(". "), "one sentence: {detail}");
    assert!(detail.contains("no login"), "{detail}");
    assert!(detail.contains("omp"), "{detail}");
    assert!(detail.contains("Providers"), "{detail}");

    // Signing it in makes the same send reach the harness (the shim's ACP child never answers, so the
    // send is accepted rather than refused — that is the difference the gate makes).
    std::fs::create_dir_all(server.home.join("harness/omp")).unwrap();
    std::fs::write(server.home.join("harness/omp/agent.db"), b"store").unwrap();
    std::fs::write(
        server.home.join("harness/omp/providers.json"),
        json!({"providers": {"anthropic": {"mask": "sk-a…0001", "updated_at": 1.0}}}).to_string(),
    )
    .unwrap();
    let (status, text) = send(
        &server,
        "POST",
        "/v1/bots/unsigned/messages",
        Some(&json!({"text": "hello again"}).to_string()),
    );
    assert_eq!(status, 200, "{text}");
    assert_eq!(json_of(&text)["status"], json!("accepted"), "{text}");
}

#[test]
fn refusals_are_one_sentence_and_name_what_exists() {
    let shim_dir = scratch("refusal-shim");
    shims(&shim_dir, true);
    let server = serve("refusal", &shim_dir);

    let (status, text) = send(&server, "POST", "/v1/providers/aider/login", None);
    assert_eq!(status, 422, "{text}");
    let detail = json_of(&text)["detail"].as_str().unwrap().to_string();
    assert!(detail.contains("opencode, omp, codex"), "{detail}");
    assert!(detail.ends_with('.'), "{detail}");

    let (status, text) = send(&server, "GET", "/v1/providers/codex/login/lgn_00000000", None);
    assert_eq!(status, 404, "{text}");

    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/codex/providers/anthropic",
        Some(&json!({"key": OPENCODE_KEY}).to_string()),
    );
    assert_eq!(status, 422, "{text}");
    let detail = json_of(&text)["detail"].as_str().unwrap().to_string();
    assert!(detail.contains("openai"), "{detail}");

    let (status, text) = send(
        &server,
        "PUT",
        "/v1/providers/opencode/providers/anthropic",
        Some("not json"),
    );
    assert_eq!(status, 422, "{text}");
    assert!(!text.contains(OPENCODE_KEY), "{text}");
}

fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[n as usize & 63] as char);
        }
    }
    out
}
