//! The harness gateway end to end, through the real binary.
//!
//! The first test runs a *full turn* with no harness installed: a fake `opencode` shim on `PATH` execs
//! `tests/fixtures/fake_acp.pl`, which is a real ACP child — it parses newline-delimited JSON-RPC from
//! stdin, answers `initialize`/`session/new`/`session/prompt`, streams `session/update`, asks for
//! permission, and calls the gateway's loopback MCP tools over HTTP with the token from `session/new`.
//! So one command proves the spawn path, the framing, the correlation, the token reaching the child,
//! the tools working, the traversal being refused, and the turn ending.
//!
//! The second test against a *real* `opencode` is skipped unless one is on `PATH`; that keeps this suite
//! honest on a machine with no harness and meaningful on one with.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "duned-harness-it-{tag}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);
    port
}

/// A directory holding an executable `opencode` that runs the Python fixture. This is how a turn is
/// exercised "with no real harness installed" without the gateway knowing anything about tests.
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
    fs::create_dir_all(shim_dir).expect("shim dir");
    let script = format!(
        "#!/bin/sh\n# fake `opencode acp`: the in-repo Perl ACP fixture\nexec perl '{}' \"$@\"\n",
        fixture.display()
    );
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

fn path_with(shim_dir: &Path) -> String {
    let inherited = std::env::var("PATH").unwrap_or_default();
    format!("{}:{}", shim_dir.display(), inherited)
}

/// Everything duned reads is set or cleared here, so a developer's own `DUNE_*` exports cannot make a
/// test pass or fail for the wrong reason.
fn duned(home: &Path, path: &str, args: &[&str]) -> Output {
    duned_env(home, path, args, &[])
}

/// `duned` with extra environment, which reaches the fake ACP child it spawns (the child inherits
/// this process's environment). This is how a test flips what the fake negotiates.
fn duned_env(home: &Path, path: &str, args: &[&str], extra: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_duned"));
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("DUNE_HOME", home)
        .env("DUNED_ENGINE_HOME", home.join("engine"))
        .env("DUNED_PORT", free_port().to_string())
        .env("DUNE_HARNESS_TURN_TIMEOUT", "60")
        .env("PATH", path);
    for (key, value) in extra {
        command.env(key, value);
    }
    command.output().expect("run duned")
}

fn json_lines(stdout: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"))
        })
        .collect()
}

fn of_type<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|e| e["type"] == kind).collect()
}

fn all_update_text(events: &[Value]) -> String {
    of_type(events, "update")
        .iter()
        .filter_map(|e| e["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_binding(home: &Path, bot: &str, json: &str) {
    let dir = home.join("bots").join(bot).join("harness");
    fs::create_dir_all(dir.join("workspace")).expect("bot dirs");
    fs::write(dir.join("binding.json"), json).expect("binding");
}

#[test]
fn a_full_turn_runs_against_a_fake_acp_child_with_host_tools() {
    let home = scratch("turn");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(
        &home,
        "aria",
        r#"{"harness":"opencode","persona":"be brief","model":null}"#,
    );
    // The file the agent is asked to read through the host tool, and the other bot whose workspace it
    // must not reach.
    fs::write(home.join("bots/aria/harness/workspace/note.txt"), "hello from aria").expect("note");
    fs::create_dir_all(home.join("bots/bruno/harness/workspace")).expect("bruno");
    fs::write(home.join("bots/bruno/harness/workspace/secret.txt"), "bruno's secret").expect("secret");

    let out = duned(&home, &path_with(&shim), &["harness", "run", "aria", "--prompt", "do the thing"]);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "stdout:\n{stdout}\nstderr:\n{stderr}");

    let events = json_lines(&out.stdout);
    assert!(!events.is_empty(), "no events at all");

    // Negotiation came first and the agent's real capabilities were reported.
    let initialized = of_type(&events, "initialized");
    assert_eq!(initialized.len(), 1, "{events:?}");
    assert_eq!(initialized[0]["driver"], "opencode");
    assert_eq!(initialized[0]["protocolVersion"], 1);
    assert_eq!(initialized[0]["agent"]["name"], "fake-acp");
    assert_eq!(initialized[0]["capabilities"]["mcp"]["http"], true);

    // One session, on the bot's own workspace.
    let sessions = of_type(&events, "session");
    assert_eq!(sessions.len(), 1, "{events:?}");
    assert_eq!(sessions[0]["sessionId"], "fake-session-1");
    assert_eq!(sessions[0]["bot"], "aria");

    let text = all_update_text(&events);
    // The persona was prepended to the prompt (ACP v1 `systemPrompt` was not advertised), and the
    // prompt itself arrived — so the whole chain carried the message.
    assert!(text.contains("fake: starting: be brief"), "{text}");
    assert!(text.contains("do the thing"), "{text}");
    // Host tools answered with this turn's identity…
    assert!(text.contains("time: ") && text.contains("now_iso8601"), "{text}");
    assert!(text.contains(r#""bot": "aria""#), "bot_state did not name the bound bot:\n{text}");
    // …read a file from this bot's workspace (the tool answers with a JSON object)…
    assert!(
        text.contains("note: {") && text.contains(r#""text": "hello from aria""#),
        "{text}"
    );
    // …refused the escape into the other bot's workspace…
    assert!(text.contains("escape: refused"), "{text}");
    assert!(!text.contains("bruno's secret"), "the gateway leaked another bot's file:\n{text}");
    // …and the permission request was answered with the narrowest allow.
    assert!(text.contains("permission: once"), "{text}");

    // The unmodelled `tool_call` update shape passed through untouched.
    assert!(
        of_type(&events, "update").iter().any(|e| e["kind"] == "tool_call"),
        "no tool_call update survived: {events:?}"
    );
    // And the event the UI layer would answer was surfaced with its own id and decision.
    let permissions = of_type(&events, "permission");
    assert_eq!(permissions.len(), 1, "{events:?}");
    assert_eq!(permissions[0]["toolCallId"], "fake-tool-1");
    assert_eq!(permissions[0]["decision"], "once");

    let done = of_type(&events, "turn_done");
    assert_eq!(done.len(), 1, "{events:?}");
    assert_eq!(done[0]["stopReason"], "end_turn");
    assert!(done[0]["updates"].as_u64().unwrap() >= 6, "{done:?}");
    assert_eq!(done[0]["permissionRequests"], 1);

    // The token is the child's, and it never appears anywhere a log would: not on stdout, not on
    // stderr, and not in an event.
    assert!(!stdout.contains("Bearer "), "a bearer token leaked to stdout:\n{stdout}");
    assert!(!stderr.contains("Bearer "), "a bearer token leaked to stderr:\n{stderr}");

    // The child is gone: nothing holds the bot's harness directory.
    fs::remove_dir_all(&home).ok();
}


/// A minimal *real* PNG (signature + IHDR + IEND), so the gateway's magic check accepts it.
const PNG_BYTES: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
    0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
    0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[test]
fn attachments_become_image_blocks_when_the_agent_negotiates_them() {
    let home = scratch("image-route");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    // The picture the turn carries: outside the workspace, as a host attachment is.
    fs::create_dir_all(home.join("pictures")).expect("pictures");
    fs::write(home.join("pictures/chart.png"), PNG_BYTES).expect("png");
    let png = home.join("pictures/chart.png");
    let expected_b64_len = data_encoding_length(PNG_BYTES.len());

    let out = duned_env(
        &home,
        &path_with(&shim),
        &[
            "harness", "run", "aria", "--prompt", "what is in this chart?", "--attach",
            png.to_str().expect("png path"),
        ],
        &[("FAKE_ACP_IMAGE", "1")],
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "stdout:\n{stdout}\nstderr:\n{stderr}");

    let events = json_lines(&out.stdout);
    let attachments = of_type(&events, "attachments");
    assert_eq!(attachments.len(), 1, "{events:?}");
    assert_eq!(attachments[0]["route"], "image_blocks", "{:?}", attachments[0]);
    assert_eq!(attachments[0]["negotiatedImage"], true);
    assert_eq!(attachments[0]["items"][0]["outcome"], "image_block");
    assert_eq!(attachments[0]["items"][0]["mime"], "image/png");

    // The block actually reached the session/prompt frame: the fake echoes what arrived.
    let text = all_update_text(&events);
    assert!(text.contains("blocks: text,image"), "{text}");
    assert!(
        text.contains(&format!("image: image/png {expected_b64_len} b64chars")),
        "the picture's bytes did not arrive whole: {text}"
    );
    // And the request text is still there, first.
    assert!(text.contains("what is in this chart?"), "{text}");

    fs::remove_dir_all(&home).ok();
}

#[test]
fn attachments_travel_as_text_when_the_agent_did_not_negotiate_images() {
    let home = scratch("fallback-route");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    fs::create_dir_all(home.join("pictures")).expect("pictures");
    fs::write(home.join("pictures/chart.png"), PNG_BYTES).expect("png");
    let png = home.join("pictures/chart.png");
    let missing = home.join("pictures/absent.png");
    let expected_b64_len = data_encoding_length(PNG_BYTES.len());

    let out = duned(
        &home,
        &path_with(&shim),
        &[
            "harness", "run", "aria", "--prompt", "look at this", "--attach",
            png.to_str().expect("png path"), "--attach", missing.to_str().expect("path"),
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "a refused attachment is not a failed turn:\n{stdout}\n{stderr}");

    let events = json_lines(&out.stdout);
    let attachments = of_type(&events, "attachments");
    assert_eq!(attachments.len(), 1, "{events:?}");
    assert_eq!(attachments[0]["route"], "text_fallback");
    assert_eq!(attachments[0]["negotiatedImage"], false);
    let items = attachments[0]["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["outcome"], "text_notice");
    assert_eq!(items[1]["outcome"], "refused");
    assert!(
        items[1]["reason"].as_str().unwrap_or_default().contains("missing"),
        "{items:?}"
    );

    let text = all_update_text(&events);
    // No pretending: the frame carried text only.
    assert!(text.contains("blocks: text,text"), "{text}");
    // The notice names the file and its host path…
    assert!(
        text.contains(&format!("- chart.png at {}", png.display())),
        "{text}"
    );
    assert!(text.contains("did not negotiate image blocks"), "{text}");
    // …and the agent actually pulled the bytes back through fs_read in base64 mode.
    assert!(
        text.contains(&format!("attached: chart.png base64len={expected_b64_len}")),
        "the attachment was not readable through the host tool: {text}"
    );
    // The missing one is named with its reason, and never silently dropped.
    assert!(
        text.contains("absent.png") && text.contains("not sent: missing"),
        "{text}"
    );
    // The request text still ran.
    assert!(text.contains("look at this"), "{text}");

    fs::remove_dir_all(&home).ok();
}

/// The base64 length of `n` bytes, the way the standard alphabet pads it.
fn data_encoding_length(n: usize) -> usize {
    ((n + 2) / 3) * 4
}

#[test]
fn probe_reports_capabilities_and_fails_loudly() {
    let home = scratch("probe");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    let path = path_with(&shim);

    let out = duned(&home, &path, &["harness", "probe", "opencode"]);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "stdout:\n{stdout}\nstderr:\n{stderr}");
    for needle in [
        "harness opencode (OpenCode)",
        "opencode acp",
        "protocol:      1",
        "fake-acp 0.1.0",
        "mcp.http=true",
    ] {
        assert!(stdout.contains(needle), "probe output is missing {needle:?}:\n{stdout}");
    }

    let out = duned(&home, &path, &["harness", "probe", "opencode", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    let report = json_lines(&out.stdout);
    assert_eq!(report.len(), 1, "{:?}", report);
    assert_eq!(report[0]["type"], "probe");
    assert_eq!(report[0]["capabilities"]["mcp"]["http"], true);
    assert_eq!(report[0]["tableClaims"]["permissionRequests"], true);
    assert_eq!(report[0]["agent"]["name"], "fake-acp");

    // An unknown driver is a non-zero exit with the table named — never a silent fallback.
    // `codex` is a real driver now, so the unknown one has to be a name nothing claims.
    let out = duned(&home, &path, &["harness", "probe", "aider-acp"]);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("not in the driver table"), "{stderr}");
    assert!(stderr.contains("opencode"), "{stderr}");

    fs::remove_dir_all(&home).ok();
}

#[test]
fn run_refuses_an_unknown_harness_in_the_binding_and_a_missing_prompt() {
    let home = scratch("refusals");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        fs::remove_dir_all(&home).ok();
        return;
    }
    let path = path_with(&shim);
    write_binding(&home, "aria", r#"{"harness":"codex-cli"}"#);

    let out = duned(&home, &path, &["harness", "run", "aria", "--prompt", "hi"]);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("codex-cli"), "{stderr}");
    assert!(stderr.contains("not in the driver table"), "{stderr}");
    // The machine-readable answer says the same thing.
    let events = json_lines(&out.stdout);
    assert_eq!(events[0]["type"], "error");
    assert_eq!(events[0]["code"], "unknown_harness");

    // Missing --prompt is a usage error (2), and it starts nothing.
    let out = duned(&home, &path, &["harness", "run", "aria"]);
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(stderr.contains("--prompt"), "{stderr}");

    // A bot id that is a path is refused before any directory is made.
    let out = duned(&home, &path, &["harness", "run", "../etc", "--prompt", "hi"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not a bot id"));

    fs::remove_dir_all(&home).ok();
}

#[test]
fn the_existing_help_still_does_not_boot_and_now_names_the_harness() {
    let home = scratch("help");
    let out = duned(&home, "", &["--help"]);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout.contains("duned harness probe"), "{stdout}");
    assert!(!stdout.contains("DUNED_READY"), "help booted the service:\n{stdout}");
    assert!(fs::read_dir(&home).map(|mut d| d.next().is_none()).unwrap_or(true));

    let out = duned(&home, "", &["help", "harness"]);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout.contains("binding.json"), "{stdout}");
    fs::remove_dir_all(&home).ok();
}

/// Only runs where a real `opencode` is installed. Kept separate and skipping, so CI without a harness
/// (and without a login) still gets a green suite instead of a false failure.
#[test]
fn a_real_opencode_negotiates_if_one_is_installed() {
    let installed = Command::new("opencode")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !installed {
        eprintln!("skipping: no `opencode` on PATH (install one to exercise the real driver)");
        return;
    }
    let home = scratch("real");
    let inherited = std::env::var("PATH").unwrap_or_default();
    let out = duned(&home, &inherited, &["harness", "probe", "opencode"]);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(
        out.status.code(),
        Some(0),
        "a real opencode failed to initialize:\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("harness opencode"), "{stdout}");
    assert!(stdout.contains("protocol:      1"), "{stdout}");
    fs::remove_dir_all(&home).ok();
}

/// One error event from a failed CLI turn, by code. Panics with the whole stream if the turn did not
/// fail, which is the interesting case: a `busy` turn that was cancelled would look like a bug here.
fn failed_turn_code(out: &Output) -> (String, String) {
    let events = json_lines(&out.stdout);
    let errors = of_type(&events, "error");
    assert_eq!(errors.len(), 1, "expected one error event, got: {events:?}");
    (
        errors[0]["code"].as_str().unwrap_or_default().to_string(),
        errors[0]["message"].as_str().unwrap_or_default().to_string(),
    )
}

/// **The clock measures silence, not length.** A turn that keeps producing updates runs for as long
/// as it needs, however long that is relative to the silence window: this child says something every
/// 200 ms for 5 s while the window is 1 s, so a whole-turn timer would have cancelled it five times
/// over. (The live shape of the same rule is a 25-minute turn under a 600 s window.)
#[test]
fn a_turn_that_keeps_saying_something_is_never_cancelled() {
    let home = scratch("idle-busy");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    let out = duned_env(
        &home,
        &path_with(&shim),
        &["harness", "run", "aria", "--prompt", "count slowly"],
        &[
            ("FAKE_ACP_MODE", "busy"),
            ("FAKE_ACP_BUSY_SECS", "5"),
            ("FAKE_ACP_TICK", "0.2"),
            // The silence window, an order of magnitude below the turn's length.
            ("DUNE_HARNESS_TURN_TIMEOUT", "1"),
        ],
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "stdout:\n{stdout}\nstderr:\n{stderr}");
    let events = json_lines(&out.stdout);
    assert!(of_type(&events, "error").is_empty(), "a working turn was cancelled: {events:?}");
    let done = of_type(&events, "turn_done");
    assert_eq!(done.len(), 1, "{events:?}");
    let ticks = of_type(&events, "update")
        .iter()
        .filter(|e| e["text"].as_str().is_some_and(|t| t.starts_with("tick ")))
        .count();
    assert!(ticks >= 15, "the child should have spoken throughout the turn, saw {ticks}");
    fs::remove_dir_all(&home).ok();
}

/// A child that goes quiet is cancelled at the window, and the sentence says what happened: **no
/// output for N seconds**, not "the turn did not finish within N seconds".
#[test]
fn a_silent_turn_is_cancelled_and_says_so() {
    let home = scratch("idle-hang");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    let out = duned_env(
        &home,
        &path_with(&shim),
        &["harness", "run", "aria", "--prompt", "this one hangs"],
        &[("FAKE_ACP_MODE", "hang"), ("DUNE_HARNESS_TURN_TIMEOUT", "1")],
    );
    let (code, message) = failed_turn_code(&out);
    assert_eq!(code, "harness_stalled", "{message}");
    assert_eq!(
        message,
        "no output for 1s and no tool call running; sent `session/cancel`",
        "{message}"
    );
    fs::remove_dir_all(&home).ok();
}

/// A turn that never stops talking still ends: the ceiling is the backstop, and its message names it
/// as a ceiling rather than pretending the agent timed out.
#[test]
fn a_turn_that_never_stops_is_ended_by_the_ceiling() {
    let home = scratch("idle-chatty");
    let shim = home.join("shim");
    if !fake_opencode(&shim) {
        eprintln!("skipping: perl (or the fixture) is not available for the fake ACP child");
        fs::remove_dir_all(&home).ok();
        return;
    }
    write_binding(&home, "aria", r#"{"harness":"opencode","model":null}"#);
    let out = duned_env(
        &home,
        &path_with(&shim),
        &["harness", "run", "aria", "--prompt", "never stop"],
        &[
            ("FAKE_ACP_MODE", "chatty"),
            ("FAKE_ACP_TICK", "0.2"),
            // Never silent, so only the ceiling can end it.
            ("DUNE_HARNESS_TURN_TIMEOUT", "1"),
            ("DUNE_HARNESS_TURN_CEILING", "3"),
        ],
    );
    let (code, message) = failed_turn_code(&out);
    assert_eq!(code, "turn_ceiling", "{message}");
    assert!(
        message.contains("3-second whole-turn ceiling") && message.contains("DUNE_HARNESS_TURN_CEILING"),
        "the message must name the ceiling, not a timeout: {message}"
    );
    assert!(!message.contains("did not finish within"), "{message}");
    fs::remove_dir_all(&home).ok();
}
