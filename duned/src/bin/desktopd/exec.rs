//! `agent-desktop` as a **subprocess**, and the argv mapping that gets it there.
//!
//! The tool is a pinned, checksum-verified release binary of somebody else's project
//! (v1.4.0, `x86_64-unknown-linux-gnu`, sha256 in `deploy/docker/Dockerfile.desktop`). Linking it
//! would mean tracking its Rust ABI, its panic strategy and its exact version inside our build; a
//! subprocess means the pin is a file in the image and the upgrade is a line in the Dockerfile.
//!
//! Everything here that decides *what* runs is a pure function — [`act_argv`], [`snapshot_argv`] —
//! so the mapping is tested without a desktop, a container or the binary itself.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

/// The verbs `POST /act` maps onto. Kept as a list so an unknown action's refusal can name the
/// whole set instead of "invalid action".
pub const ACTIONS: [&str; 4] = ["click", "set-value", "focus", "select"];

/// Which of those need a value. `set-value` and `select` are meaningless without one; sending them
/// without is a caller bug, so it is refused by name rather than run and failed by the CLI.
pub const VALUE_REQUIRED: [&str; 2] = ["set-value", "select"];

/// How long the CLI may spend reading a window, in milliseconds.
///
/// The CLI's default is 3000, and a Chromium window on a loaded host takes longer than that: the
/// snapshot comes back `identity_unproven` ("the whole-window read was cut short") and every `ref_id`
/// in it is then refused by the next call with `AMBIGUOUS_TARGET`. Measured here. The same budget is
/// passed to `act`, because re-identifying a ref re-reads the window and the CLI asks for the two to
/// agree.
pub const READ_TIMEOUT_MS: &str = "8000";

/// The result of one CLI invocation.
#[derive(Debug)]
pub struct Run {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// A refusal with the sentence the caller gets (and the test asserts on).
#[derive(Debug, PartialEq, Eq)]
pub struct ArgvRefusal(pub String);

/// Map `{ref, action, value?}` onto the CLI's own verbs.
///
/// **The action is refused by name, never guessed.** A caller that says `double-click` gets a 400
/// listing the four that exist; mapping it to `click` would be a silent downgrade of a bot's intent
/// against a real screen.
pub fn act_argv(action: &str, reference: &str, value: Option<&str>) -> Result<Vec<String>, ArgvRefusal> {
    let action = action.trim();
    if !ACTIONS.contains(&action) {
        return Err(ArgvRefusal(format!(
            "unknown action {action:?}: this sidecar maps {}",
            ACTIONS.join(", ")
        )));
    }
    if reference.trim().is_empty() {
        return Err(ArgvRefusal(
            "a ref is required: take one from GET /snapshot (`ref_id`)".into(),
        ));
    }
    if VALUE_REQUIRED.contains(&action) && value.is_none() {
        return Err(ArgvRefusal(format!(
            "action {action:?} needs a value (the text to set, or the option to select)"
        )));
    }
    let mut argv = vec![action.to_string(), reference.to_string()];
    // `value` is passed as an argument, not stdin: these are short strings, and an argv keeps the
    // call one hop. The CLI's own `--stdin` path exists for 128 KiB documents, not for a field.
    if let Some(value) = value {
        argv.push(value.to_string());
    }
    // The ref is re-identified by reading the whole window again, so the action carries the same
    // read budget the snapshot was taken with (see `READ_TIMEOUT_MS`).
    argv.push("--timeout-ms".to_string());
    argv.push(READ_TIMEOUT_MS.to_string());
    Ok(argv)
}

/// Map the query string onto `agent-desktop snapshot`'s flags.
///
/// `--interactive-only` is always on: a snapshot exists here to produce `ref_id`s a bot can act on,
/// and the non-interactive half of a Chromium tree is the bulk of its size. `--skeleton` and
/// `--compact` are the caller's choice (overview vs. detail).
pub fn snapshot_argv(app: Option<&str>, skeleton: bool, compact: bool) -> Vec<String> {
    let mut argv = vec![
        "snapshot".to_string(),
        "--interactive-only".to_string(),
        "--timeout-ms".to_string(),
        READ_TIMEOUT_MS.to_string(),
    ];
    if skeleton {
        argv.push("--skeleton".to_string());
    }
    if compact {
        argv.push("--compact".to_string());
    }
    if let Some(app) = app.map(str::trim).filter(|app| !app.is_empty()) {
        argv.push("--app".to_string());
        argv.push(app.to_string());
    }
    argv
}

/// `GET /apps` — the window list the snapshot's `--app` filter takes its names from.
pub fn apps_argv(app: Option<&str>) -> Vec<String> {
    let mut argv = vec!["list-apps".to_string()];
    if let Some(app) = app.map(str::trim).filter(|app| !app.is_empty()) {
        argv.push("--app".to_string());
        argv.push(app.to_string());
    }
    argv
}

/// `GET /screenshot` — the root window, through ImageMagick, to stdout as PNG.
///
/// Not `agent-desktop screenshot`: that needs an app or window and returns a file. The whole screen
/// is what a bot wants when the accessibility tree is thin (a canvas, a video, an error dialog), and
/// `import -window root png:-` writes it to a pipe with no temporary file to clean up.
pub fn screenshot_argv() -> Vec<String> {
    vec![
        "-window".to_string(),
        "root".to_string(),
        "png:-".to_string(),
    ]
}

/// Parse a boolean out of a query string the way an operator would write it.
///
/// Absent means false; `1/true/yes/on` mean true; anything else is false rather than an error — a
/// snapshot is a read, and refusing one over a spelling would be pedantry at the wrong moment.
pub fn query_flag(query: &BTreeMap<String, String>, key: &str) -> bool {
    query
        .get(key)
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// Run one CLI invocation with a deadline.
///
/// A hung `agent-desktop` must not wedge the daemon: every call is spawned, awaited with a timeout,
/// and killed on expiry. `tokio::process::Command::kill_on_drop` covers the timeout path and the
/// dropped-request path, so a bot that disconnects mid-snapshot does not leave a stray process.
pub async fn run(
    bin: &PathBuf,
    env: &[(String, String)],
    argv: &[String],
    timeout: Duration,
) -> Result<Run, String> {
    let mut command = tokio::process::Command::new(bin);
    command
        .args(argv)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = command
        .spawn()
        .map_err(|err| format!("cannot run {}: {err}", bin.display()))?;

    let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => return Err(format!("{} failed to run: {err}", bin.display())),
        Err(_) => {
            return Err(format!(
                "{} did not answer within {}s",
                bin.display(),
                timeout.as_secs()
            ))
        }
    };

    Ok(Run {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Run one CLI invocation whose output is **bytes**, not text.
///
/// `import -window root png:-` writes a PNG to stdout; a `String::from_utf8_lossy` round-trip would
/// turn every byte above 0x7F into `EF BF BD` and the image would decode as garbage. So the
/// screenshot path gets its own function and never touches `String` on the way through.
pub async fn run_bytes(
    bin: &str,
    env: &[(String, String)],
    argv: &[String],
    timeout: Duration,
) -> Result<(bool, Vec<u8>, String), String> {
    let mut command = tokio::process::Command::new(bin);
    command
        .args(argv)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.clone(), v.clone())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = command
        .spawn()
        .map_err(|err| format!("cannot run {bin}: {err}"))?;
    let output = match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => return Err(format!("{bin} failed to run: {err}")),
        Err(_) => {
            return Err(format!(
                "{bin} did not answer within {}s",
                timeout.as_secs()
            ))
        }
    };
    Ok((
        output.status.success(),
        output.stdout,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_verbs_map_onto_the_cli_verbs() {
        // Every action carries the read budget: re-identifying the ref re-reads the window, and the
        // CLI wants the same `--timeout-ms` the snapshot was taken with.
        assert_eq!(
            act_argv("click", "@snap:e3", None).unwrap(),
            ["click", "@snap:e3", "--timeout-ms", READ_TIMEOUT_MS]
        );
        assert_eq!(
            act_argv("focus", "@snap:e3", None).unwrap(),
            ["focus", "@snap:e3", "--timeout-ms", READ_TIMEOUT_MS]
        );
        assert_eq!(
            act_argv("set-value", "@snap:e7", Some("hello")).unwrap(),
            ["set-value", "@snap:e7", "hello", "--timeout-ms", READ_TIMEOUT_MS]
        );
        assert_eq!(
            act_argv("select", "@snap:e9", Some("Europe/Berlin")).unwrap(),
            ["select", "@snap:e9", "Europe/Berlin", "--timeout-ms", READ_TIMEOUT_MS]
        );
    }

    /// The refusal names the action it could not map *and* the four that exist. A bare "invalid
    /// action" is what makes a bot retry the same wrong verb.
    #[test]
    fn an_unknown_action_is_refused_by_name() {
        let err = act_argv("double-click", "@snap:e3", None).unwrap_err();
        assert!(err.0.contains("double-click"), "{}", err.0);
        for action in ACTIONS {
            assert!(err.0.contains(action), "the refusal lists {action}: {}", err.0);
        }
    }

    #[test]
    fn a_value_required_verb_without_a_value_is_refused() {
        assert!(act_argv("set-value", "@snap:e7", None).is_err());
        assert!(act_argv("select", "@snap:e9", None).is_err());
        // …and a verb that takes none is not asked for one: the argv is the verb, the ref and the
        // read budget, so a value would show up as a fourth positional.
        assert_eq!(act_argv("click", "@snap:e3", None).unwrap().len(), 4);
    }

    #[test]
    fn an_empty_ref_is_refused_rather_than_run() {
        assert!(act_argv("click", "  ", None).is_err());
    }

    /// The read budget is not the CLI's three-second default: a Chromium window on a loaded host
    /// comes back `identity_unproven` at 3000 ms, and every ref in that snapshot is then refused
    /// with `AMBIGUOUS_TARGET`. Measured, and the reason this constant exists.
    #[test]
    fn the_read_budget_is_larger_than_the_cli_default() {
        let budget: u64 = READ_TIMEOUT_MS.parse().expect("a number of milliseconds");
        assert!(budget > 3000, "the CLI's default is 3000 ms and too short for Chromium");
    }

    #[test]
    fn snapshot_is_always_interactive_only() {
        assert_eq!(
            snapshot_argv(None, false, false),
            ["snapshot", "--interactive-only", "--timeout-ms", READ_TIMEOUT_MS]
        );
        assert_eq!(
            snapshot_argv(Some("chromium"), true, true),
            [
                "snapshot",
                "--interactive-only",
                "--timeout-ms",
                READ_TIMEOUT_MS,
                "--skeleton",
                "--compact",
                "--app",
                "chromium"
            ]
        );
        // An empty `?app=` is absence, not a window named "".
        assert_eq!(snapshot_argv(Some(""), false, false).len(), 4);
    }

    #[test]
    fn boolean_query_parameters_read_the_way_an_operator_writes_them() {
        let mut query = BTreeMap::new();
        query.insert("compact".to_string(), "1".to_string());
        query.insert("skeleton".to_string(), "TRUE".to_string());
        assert!(query_flag(&query, "compact"));
        assert!(query_flag(&query, "skeleton"));
        assert!(!query_flag(&query, "app"));
        query.insert("compact".to_string(), "0".to_string());
        assert!(!query_flag(&query, "compact"));
    }
}
