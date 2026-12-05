//! The `blocks` card kind, end to end: a card a bot writes comes back through the route the apps
//! already call, a broken one is refused with the sentence that names the block, and the bundled
//! `agent-blocks` skill is listed for a bot this host created.
//!
//! This boots the real `duned` binary on an ephemeral port with its own state directory — the same
//! shape `tests/web.rs` uses — and nothing else: no engine, no harness child. The card route reads a
//! file and validates it, which is exactly the half of the contract a card is.

use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-blocks-it-{tag}-{}-{nanos}",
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

fn set_up(home: &Path) {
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

fn boot(home: &Path) -> Server {
    let mut said = String::new();
    for _ in 0..4 {
        let port = free_port();
        let browser_port = free_port();
        let mut child = Command::new(env!("CARGO_BIN_EXE_duned"))
            .env_clear()
            .env("HOME", home)
            .env("DUNE_HOME", home)
            .env("DUNED_ENGINE_HOME", home.join("engine"))
            .env("DUNED_PORT", port.to_string())
            .env("DUNED_BROWSER_PORT", browser_port.to_string())
            .env("DUNED_PUBLIC_HOST", "localhost")
            // A closed port: the engine probe fails fast and nothing here talks to a real engine.
            .env("DUNED_ENGINE_WS", format!("ws://127.0.0.1:{}/api/ws", free_port()))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn duned");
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
            said = String::from_utf8_lossy(&output.stderr).to_string();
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
        };
    }
    panic!("duned did not print DUNED_READY after four tries; its stderr:\n{said}");
}

/// `profiles/<bot>/state.db` with one session row whose `cwd` is the bot's own home — the shape the
/// engine leaves behind, and what `GET /v1/cards/{id}` resolves a base from.
fn session_row(engine_home: &Path, profile: &str, session: &str, cwd: &Path) {
    let dir = engine_home.join("profiles").join(profile);
    fs::create_dir_all(&dir).expect("profile");
    let conn = rusqlite::Connection::open(dir.join("state.db")).expect("state.db");
    conn.execute_batch("CREATE TABLE sessions (id TEXT PRIMARY KEY, cwd TEXT, profile_name TEXT);")
        .expect("schema");
    conn.execute(
        "INSERT INTO sessions (id, cwd, profile_name) VALUES (?1, ?2, ?3)",
        rusqlite::params![session, cwd.to_string_lossy(), profile],
    )
    .expect("session row");
}

fn local_token(home: &Path) -> String {
    fs::read_to_string(home.join("local.token"))
        .expect("the local token is written at boot")
        .trim()
        .to_string()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .expect("client")
}

const VALID: &str = r#"{
  "kind": "blocks",
  "blocks": [
    {"type": "kpis", "items": [
      {"label": "Spent", "value": 18400, "unit": "₹", "change": 8.2},
      {"label": "Budget", "value": 22000, "unit": "₹"}
    ]},
    {"type": "chart", "kind": "bar", "title": "Spend by week", "unit": "₹",
     "x": ["Week 1", "Week 2"], "series": [{"name": "Spent", "data": [4100, 5230]}]},
    {"type": "table", "columns": ["Category", "Spend"],
     "rows": [["Food", "₹7 200"], ["Travel", "₹2 100"]]}
  ]
}"#;

/// A card file, written where the bot writes it: `cards/<id>.json` in its own home.
fn write_card(base: &Path, id: &str, body: &str) {
    let cards = base.join("cards");
    fs::create_dir_all(&cards).expect("cards dir");
    fs::write(cards.join(format!("{id}.json")), body).expect("card file");
}

#[tokio::test]
async fn a_written_blocks_card_comes_back_and_a_broken_one_is_refused() {
    let home = scratch("route");
    set_up(&home);
    let engine = home.join("engine");
    let profile = engine.join("profiles").join("aria");
    session_row(&engine, "aria", "20261201_090000_abcdef", &profile);
    write_card(&profile, "nov-spend", VALID);

    let server = boot(&home);
    let token = local_token(&home);
    let http = client();

    // 1. The route the apps already call, unchanged: the card, its mtime, and `final`.
    let served = http
        .get(format!(
            "{}/v1/cards/nov-spend?session=20261201_090000_abcdef&message=m-1",
            server.base
        ))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("card");
    assert_eq!(served.status(), 200, "a written block card is served");
    let body: Value = served.json().await.expect("json");
    assert_eq!(body["card"]["kind"], "blocks");
    assert_eq!(body["card"]["blocks"].as_array().expect("blocks").len(), 3);
    assert_eq!(body["card"]["blocks"][0]["type"], "kpis");
    assert_eq!(body["final"], true, "a block list is a still picture");
    assert!(body["mtime"].as_str().unwrap_or_default().ends_with('Z'));

    // 2. The same file, broken. The refusal names the block and the rule, and it is one sentence.
    write_card(&profile, "nov-spend", r#"{"kind":"blocks","blocks":[{"type":"chartt"}]}"#);
    let refused = http
        .get(format!(
            "{}/v1/cards/nov-spend?session=20261201_090000_abcdef&message=m-2",
            server.base
        ))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("card");
    assert_eq!(refused.status(), 422, "a broken block card is refused, not drawn");
    let body: Value = refused.json().await.expect("json");
    assert_eq!(body["error"], "bad_card");
    let detail = body["detail"].as_str().expect("a detail");
    assert!(
        detail.starts_with("block 0 has type `chartt`, which this host does not draw ("),
        "the sentence names the block and every type the host draws: {detail}"
    );
    assert!(!detail.contains("{\""), "one sentence, no JSON dump: {detail}");

    // 3. A card that is gone is `no_such_card`, and an id that could be a path is refused earlier.
    let missing = http
        .get(format!(
            "{}/v1/cards/nothing-here?session=20261201_090000_abcdef",
            server.base
        ))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("card");
    assert_eq!(missing.status(), 404, "no file, no snapshot: not found");
    let traversal = http
        .get(format!("{}/v1/cards/..%2Fstate?session=20261201_090000_abcdef", server.base))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("card");
    assert_eq!(traversal.status(), 400, "an id is never a path");
}

#[tokio::test]
async fn the_agent_blocks_skill_is_listed_for_a_bot_this_host_created() {
    let home = scratch("skills");
    set_up(&home);
    let server = boot(&home);
    let token = local_token(&home);
    let http = client();

    // A bot made through the route, so the bundled skills are installed for its own harness home —
    // the same pass a create performs, and the one the Skills pane reads.
    let created = http
        .post(format!("{}/v1/bots", server.base))
        .header("authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({"name": "aria", "driver": "opencode"}))
        .send()
        .await
        .expect("create");
    assert!(
        created.status().is_success(),
        "a bot is created through the route: {}",
        created.status()
    );

    let listed = http
        .get(format!("{}/v1/bots/aria/skills", server.base))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("skills");
    assert_eq!(listed.status(), 200);
    let body: Value = listed.json().await.expect("json");
    let names: Vec<String> = body["skills"]
        .as_array()
        .expect("skills")
        .iter()
        .filter_map(|one| one["name"].as_str().map(str::to_string))
        .collect();
    assert!(
        names.iter().any(|name| name == "agent-blocks"),
        "the bundled block skill is listed: {names:?}"
    );
    let block = body["skills"]
        .as_array()
        .expect("skills")
        .iter()
        .find(|one| one["name"] == "agent-blocks")
        .expect("agent-blocks");
    let description = block["description"].as_str().unwrap_or_default();
    assert!(
        !description.is_empty(),
        "the pane prints the skill's own line: {block}"
    );
    assert!(
        description.to_ascii_lowercase().contains("block"),
        "the description says what the skill is for: {description}"
    );
}

#[tokio::test]
async fn the_catalogue_the_pre_check_and_the_recipes_are_served() {
    // The three routes an app (or a bot) reads before it writes a card. Each one is behind the
    // device gate, and the pre-check answers with the *same* validator the card route runs.
    let home = scratch("catalogue");
    set_up(&home);
    let server = boot(&home);
    let token = local_token(&home);
    let http = client();

    // 1. No credential, no catalogue: the routes are not open to every process on the host.
    let open = http
        .get(format!("{}/v1/blocks/catalog", server.base))
        .send()
        .await
        .expect("catalogue");
    assert_eq!(open.status(), 401, "the catalogue is behind the device gate");

    // 2. The catalogue: one entry per kind, and every entry the shape it promises.
    let listed = http
        .get(format!("{}/v1/blocks/catalog", server.base))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("catalogue");
    assert_eq!(listed.status(), 200);
    let body: Value = listed.json().await.expect("json");
    let entries = body["blocks"].as_array().expect("blocks");
    // How many kinds there are is the crate's own contract, pinned against `cards::BLOCK_TYPES` by
    // `blocks_check::tests::the_catalogue_parses_and_lists_every_kind_the_host_draws`. What this route
    // must guarantee is that it serves the catalogue whole: every entry, once, each one teachable.
    assert!(!entries.is_empty(), "the catalogue served no entries: {body}");
    let mut seen: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry["kind"].as_str())
        .collect();
    let served = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), served, "a kind is served twice: {body}");
    for entry in entries {
        for field in ["kind", "for", "use_when", "fields", "example"] {
            assert!(
                entry.get(field).is_some_and(|value| !value.is_null()),
                "an entry has no `{field}`: {entry}"
            );
        }
        assert_eq!(
            entry["example"]["type"], entry["kind"],
            "the example is not a block of the kind it teaches"
        );
    }
    assert!(body["icons"].as_array().is_some_and(|icons| icons.len() == 31));

    // 3. The pre-check: the same sentences the card route refuses with, and the field each is about.
    let bad = http
        .post(format!("{}/v1/blocks/validate", server.base))
        .header("authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({"blocks": [{"type": "chartt"}]}))
        .send()
        .await
        .expect("validate");
    assert_eq!(bad.status(), 200, "a pre-check answers, it does not refuse the request");
    let body: Value = bad.json().await.expect("json");
    assert_eq!(body["ok"], false);
    let problem = &body["problems"][0];
    assert_eq!(problem["kind"], "chartt");
    assert_eq!(problem["field"], "type");
    assert!(
        problem["message"]
            .as_str()
            .unwrap_or_default()
            .starts_with("block 0 has type `chartt`, which this host does not draw ("),
        "{problem}"
    );

    let good = http
        .post(format!("{}/v1/blocks/validate", server.base))
        .header("authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({"kind": "blocks", "blocks": [{"type": "text", "text": "hi"}]}))
        .send()
        .await
        .expect("validate");
    let body: Value = good.json().await.expect("json");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["problems"].as_array().expect("problems").len(), 0);

    // 4. The recipes: listed with what they are for, served in full, and the unknown one named back.
    let listed = http
        .get(format!("{}/v1/blocks/recipes", server.base))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("recipes");
    assert_eq!(listed.status(), 200);
    let body: Value = listed.json().await.expect("json");
    let names: Vec<String> = body["recipes"]
        .as_array()
        .expect("recipes")
        .iter()
        .map(|recipe| recipe["name"].as_str().unwrap_or_default().to_string())
        .collect();
    for expected in [
        "monthly-report",
        "dashboard",
        "tracker",
        "checklist-plan",
        "comparison-table",
        "timeline-itinerary",
    ] {
        assert!(names.iter().any(|name| name == expected), "no `{expected}` in {names:?}");
    }

    let one = http
        .get(format!("{}/v1/blocks/recipes/tracker", server.base))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("recipe");
    assert_eq!(one.status(), 200);
    let body: Value = one.json().await.expect("json");
    assert_eq!(body["name"], "tracker");
    assert!(body["for"].as_str().is_some_and(|line| !line.is_empty()));
    let blocks = body["blocks"].as_array().expect("blocks");
    assert!(blocks.len() >= 2, "a recipe is a layout, not one block");
    // The recipe is a card the host would draw: the pre-check agrees.
    let check = http
        .post(format!("{}/v1/blocks/validate", server.base))
        .header("authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({"blocks": blocks}))
        .send()
        .await
        .expect("validate");
    let body: Value = check.json().await.expect("json");
    assert_eq!(body["ok"], true, "a shipped recipe is refused: {body}");

    let unknown = http
        .get(format!("{}/v1/blocks/recipes/nope", server.base))
        .header("authorization", format!("Bearer {token}"))
        .send()
        .await
        .expect("recipe");
    assert_eq!(unknown.status(), 404);
    let body: Value = unknown.json().await.expect("json");
    assert!(
        body["detail"]
            .as_str()
            .unwrap_or_default()
            .contains("there is no recipe called `nope`"),
        "{body}"
    );
}
