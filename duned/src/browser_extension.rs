//! The sign-in extension the bot's Chromium loads.
//!
//! The extension (`browser-extension/`) is the browser half of a login card: the host hands it a
//! fill over `DUNED_BROWSER_PORT`, it types the values into the page, and nothing it handles ever
//! comes back to a model. For that to be true, three things have to be true, and each used to be
//! somebody else's job that nobody had done:
//!
//! 1. **it is installed** — the `full` image puts it under [`INSTALL_ROOT`], one directory per
//!    version;
//! 2. **it is loaded** — Chromium started without `--load-extension` has no sign-in ability at all,
//!    however well the extension is installed ([`launch_flags`] is what `bot_browser` adds);
//! 3. **it dials the port this host listens on** — the source shipped pointing at the retired
//!    bridge's 8787, so even a loaded copy talked to nothing. [`stage`] rewrites that one line for
//!    the port the daemon is actually serving.
//!
//! ## Two directories, and why
//!
//! ```text
//! /opt/dune-extension/dune-signin-<version>/          the image's install, read-only
//! <state>/extension/dune-signin-<version>-p<port>/    this module's per-launch copy
//! ```
//!
//! Chrome binds an **unpacked** extension to its path: new files in an old directory are never
//! loaded, which is why an update needs a new directory and a browser restart — not
//! `chrome.runtime.reload()`, which unloads a command-line-loaded extension for good. The port is
//! part of the directory name because a port change is a different set of bytes, and two states
//! sharing one path would be the same stale-directory bug in another form.
//!
//! Staging is idempotent: a directory that already exists is reused, so a restart costs no writes.

use std::path::{Path, PathBuf};

/// Where the `full` image installs the extension ([`crate::browser`]'s counterpart in the image).
pub const INSTALL_ROOT: &str = "/opt/dune-extension";

/// The directory-name prefix the image writes, and the only shape this module looks for.
pub const PREFIX: &str = "dune-signin-";

/// Overrides [`INSTALL_ROOT`] for a test, or for an operator running the extension from a checkout.
pub const ENV_ROOT: &str = "DUNE_EXTENSION_ROOT";

/// The file whose `BRIDGE_URL` line carries the port.
const WORKER: &str = "background.js";

/// One extension found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    pub dir: PathBuf,
}

/// One extension copied under the state directory, ready to be loaded by a browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    pub version: String,
    pub dir: PathBuf,
    pub port: u16,
    /// Whether the dial address in `background.js` was found and rewritten. `false` is not fatal —
    /// the browser still loads the extension — but it means the copy talks to whatever the source
    /// named, which the status route reports rather than hides.
    pub port_written: bool,
}

/// The install root: the image's, unless this host was told otherwise.
pub fn root() -> PathBuf {
    match std::env::var(ENV_ROOT) {
        Ok(value) if !value.trim().is_empty() => PathBuf::from(value.trim()),
        _ => PathBuf::from(INSTALL_ROOT),
    }
}

/// Every installed version, newest first.
///
/// "Newest" is a numeric comparison of dot-separated parts, then the full string, so `1.0.10` beats
/// `1.0.9` (a lexicographic sort does not) and a non-numeric suffix cannot panic the daemon.
pub fn installed(root: &Path) -> Vec<Installed> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<Installed> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let version = name.strip_prefix(PREFIX)?.to_string();
            let dir = entry.path();
            if version.is_empty() || !dir.join("manifest.json").is_file() {
                return None;
            }
            Some(Installed { version, dir })
        })
        .collect();
    found.sort_by(|a, b| version_cmp(&a.version, &b.version));
    found.reverse();
    found
}

/// The newest installed extension, or `None` when the image has none (a host without the `full`
/// image, or a checkout with no install step).
pub fn newest(root: &Path) -> Option<Installed> {
    installed(root).into_iter().next()
}

fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |value: &str| -> Vec<String> { value.split('.').map(str::to_string).collect() };
    let (left, right) = (parts(a), parts(b));
    for index in 0..left.len().max(right.len()) {
        let one = left.get(index).map(String::as_str).unwrap_or("0");
        let two = right.get(index).map(String::as_str).unwrap_or("0");
        let order = match (one.parse::<u64>(), two.parse::<u64>()) {
            (Ok(one), Ok(two)) => one.cmp(&two),
            _ => one.cmp(two),
        };
        if order != std::cmp::Ordering::Equal {
            return order;
        }
    }
    a.cmp(b)
}

/// Where a given version and port are staged, without touching the disk.
pub fn staged_dir(state_home: &Path, version: &str, port: u16) -> PathBuf {
    state_home
        .join("extension")
        .join(format!("{PREFIX}{version}-p{port}"))
}

/// Copy the newest installed extension under `state_home`, with this host's port in its dial line.
///
/// `Ok(None)` is "this host has no extension installed" — an ordinary state for a host without the
/// `full` image, and the reason the status route reports `installed: false` instead of guessing.
pub fn stage(state_home: &Path, port: u16) -> Result<Option<Staged>, String> {
    stage_from(&root(), state_home, port)
}

/// [`stage`] against an explicit install root, so a test states the tree it means instead of
/// mutating an environment variable two tests would share.
pub fn stage_from(root: &Path, state_home: &Path, port: u16) -> Result<Option<Staged>, String> {
    let Some(installed) = newest(root) else {
        return Ok(None);
    };
    let dir = staged_dir(state_home, &installed.version, port);
    // A directory from an earlier launch is reused — unless its dial line is not this port, which is
    // what a staging killed between the copy and the rewrite leaves behind. Trusting the directory
    // name alone would start a mute browser and report it as loaded.
    if dir.join("manifest.json").is_file() && dials(&dir.join(WORKER), port) {
        return Ok(Some(Staged {
            version: installed.version,
            dir,
            port,
            port_written: true,
        }));
    }
    copy_tree(&installed.dir, &dir)?;
    let worker = dir.join(WORKER);
    let source = std::fs::read_to_string(&worker)
        .map_err(|e| format!("cannot read the staged {}: {e}", worker.display()))?;
    let (rewritten, port_written) = rewrite_port(&source, port);
    std::fs::write(&worker, rewritten)
        .map_err(|e| format!("cannot write the staged {}: {e}", worker.display()))?;
    Ok(Some(Staged {
        version: installed.version,
        dir,
        port,
        port_written,
    }))
}

/// What the status route says about the extension: installed, staged, and on which port.
///
/// Read-only on purpose — a `GET` that copied files would make "what is installed" depend on who
/// asked when.
pub fn describe(state_home: &Path, port: u16) -> serde_json::Value {
    describe_from(&root(), state_home, port)
}

/// [`describe`] against an explicit install root, for the same reason [`stage_from`] exists.
pub fn describe_from(root: &Path, state_home: &Path, port: u16) -> serde_json::Value {
    let root = root.to_path_buf();
    let newest = newest(&root);
    let dir = newest
        .as_ref()
        .map(|found| staged_dir(state_home, &found.version, port));
    serde_json::json!({
        "installed": newest.is_some(),
        "root": root.display().to_string(),
        "version": newest.as_ref().map(|found| found.version.clone()),
        "dir": dir.as_ref().map(|path| path.display().to_string()),
        "staged": dir.as_ref().map(|path| path.join("manifest.json").is_file()).unwrap_or(false),
        "port": port,
    })
}

/// The two Chromium flags that load exactly this extension and nothing else.
///
/// `--disable-extensions-except` is not decoration: without it Chromium may load whichever
/// extension it finds else in the user-data-dir, and with it the bot's browser carries the sign-in
/// extension by construction rather than by luck.
pub fn launch_flags(staged: &Staged) -> [String; 2] {
    let dir = staged.dir.display().to_string();
    [
        format!("--load-extension={dir}"),
        format!("--disable-extensions-except={dir}"),
    ]
}

/// Whether a staged worker dials `port` — the check that keeps a half-staged copy from counting as
/// ready.
fn dials(worker: &Path, port: u16) -> bool {
    std::fs::read_to_string(worker)
        .map(|source| source.contains(&format!("ws://127.0.0.1:{port}/v1/browser/ws")))
        .unwrap_or(false)
}

/// Replace the dial address's port, and say whether the line was there to replace.
fn rewrite_port(source: &str, port: u16) -> (String, bool) {
    let Some(start) = source.find("const BRIDGE_URL = \"ws://127.0.0.1:") else {
        return (source.to_string(), false);
    };
    let after = start + "const BRIDGE_URL = \"ws://127.0.0.1:".len();
    let Some(length) = source[after..].find('/') else {
        return (source.to_string(), false);
    };
    let mut out = String::with_capacity(source.len());
    out.push_str(&source[..after]);
    out.push_str(&port.to_string());
    out.push_str(&source[after + length..]);
    (out, true)
}

fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    let entries =
        std::fs::read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let source = entry.path();
        let target = to.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        if kind.is_dir() {
            copy_tree(&source, &target)?;
        } else if kind.is_file() {
            std::fs::copy(&source, &target)
                .map_err(|e| format!("cannot copy {}: {e}", source.display()))?;
        }
        // A symlink in an extension directory is not this module's to follow: the image writes the
        // directory itself, and copying a link would either fail or leave a dangling path behind.
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "duned-extension-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn install(root: &Path, version: &str, worker: &str) {
        let dir = root.join(format!("{PREFIX}{version}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("manifest.json"), format!("{{\"version\":\"{version}\"}}")).unwrap();
        std::fs::write(dir.join("background.js"), worker).unwrap();
    }

    const WORKER_SOURCE: &str =
        "const BRIDGE_URL = \"ws://127.0.0.1:8787/v1/browser/ws\";\nconst RETRY_MIN_MS = 1000;\n";

    #[test]
    fn the_newest_version_wins_numerically() {
        let root = scratch("versions");
        for version in ["1.0.9", "1.0.10", "1.0.2"] {
            install(&root, version, WORKER_SOURCE);
        }
        let newest = newest(&root).expect("an install");
        assert_eq!(newest.version, "1.0.10", "1.0.10 is newer than 1.0.9, not older");
        let versions: Vec<String> = installed(&root).into_iter().map(|i| i.version).collect();
        assert_eq!(versions, vec!["1.0.10", "1.0.9", "1.0.2"]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_directory_without_a_manifest_is_not_an_extension() {
        let root = scratch("no-manifest");
        std::fs::create_dir_all(root.join(format!("{PREFIX}9.9.9"))).unwrap();
        assert!(newest(&root).is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn staging_copies_the_newest_and_dials_this_hosts_port() {
        let root = scratch("stage-root");
        let home = scratch("stage-home");
        install(&root, "1.0.3", WORKER_SOURCE);

        let staged = stage_from(&root, &home, 8791).expect("stage").expect("installed");
        assert_eq!(staged.version, "1.0.3");
        assert!(staged.port_written, "the dial line is in the source, so it is rewritten");
        assert_eq!(staged.dir, staged_dir(&home, "1.0.3", 8791));
        let worker = std::fs::read_to_string(staged.dir.join("background.js")).unwrap();
        assert!(worker.contains("ws://127.0.0.1:8791/v1/browser/ws"), "{worker}");
        assert!(!worker.contains("8787"), "{worker}");
        assert!(worker.contains("const RETRY_MIN_MS = 1000;"), "the rest is untouched: {worker}");

        // Idempotent: the second call reuses the directory rather than rewriting it.
        let again = stage_from(&root, &home, 8791).expect("stage").expect("installed");
        assert_eq!(again.dir, staged.dir);
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_half_staged_copy_is_staged_again() {
        // Killed between the copy and the rewrite: the directory looks ready and is not.
        let root = scratch("half-root");
        let home = scratch("half-home");
        install(&root, "1.0.3", WORKER_SOURCE);
        let dir = staged_dir(&home, "1.0.3", 8790);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("manifest.json"), "{\"version\":\"1.0.3\"}").unwrap();
        std::fs::write(dir.join("background.js"), WORKER_SOURCE).unwrap();

        let staged = stage_from(&root, &home, 8790).expect("stage").expect("installed");
        assert!(staged.port_written);
        let worker = std::fs::read_to_string(staged.dir.join("background.js")).unwrap();
        assert!(worker.contains("ws://127.0.0.1:8790/v1/browser/ws"), "{worker}");
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_port_change_stages_a_new_directory() {
        // Chrome binds an unpacked extension to its path, so two ports cannot share one directory.
        let home = scratch("stage-ports");
        assert_ne!(staged_dir(&home, "1.0.3", 8790), staged_dir(&home, "1.0.3", 8787));
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_missing_install_is_a_state_not_a_failure() {
        let root = scratch("absent");
        let home = scratch("absent-home");
        assert!(stage_from(&root, &home, 8790).expect("no error").is_none());
        assert_eq!(describe_from(&root, &home, 8790)["installed"], false);
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn both_flags_point_at_one_directory() {
        let staged = Staged {
            version: "1.0.3".to_string(),
            dir: PathBuf::from("/tmp/x/dune-signin-1.0.3-p8790"),
            port: 8790,
            port_written: true,
        };
        assert_eq!(launch_flags(&staged), [
            "--load-extension=/tmp/x/dune-signin-1.0.3-p8790".to_string(),
            "--disable-extensions-except=/tmp/x/dune-signin-1.0.3-p8790".to_string(),
        ]);
    }

    #[test]
    fn a_source_with_no_dial_line_still_stages_and_says_so() {
        let (rewritten, written) = rewrite_port("const OTHER = 1;\n", 8790);
        assert!(!written);
        assert_eq!(rewritten, "const OTHER = 1;\n");
    }

    /// The end-to-end proof, run on a machine with Chromium: the staged copy, loaded by a real
    /// browser, dials the port it was staged for and says hello.
    ///
    /// Ignored by default because it spawns a browser (CI runners for this repo do not carry one);
    /// run it with
    /// `cargo test --bins -- --ignored the_staged_extension_dials_the_hosts_port`.
    #[tokio::test]
    #[ignore = "spawns a real Chromium; needs `chromium` on PATH"]
    async fn the_staged_extension_dials_the_hosts_port() {
        use futures_util::StreamExt as _;

        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../browser-extension");
        assert!(source.join("manifest.json").is_file(), "{}", source.display());
        let root = scratch("live-root");
        let home = scratch("live-home");
        let version = "1.0.3";
        copy_tree(&source, &root.join(format!("{PREFIX}{version}"))).expect("install");

        // A port nobody holds: bind it, read it, let it go, then let the server claim it.
        let port = {
            let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("probe");
            probe.local_addr().expect("addr").port()
        };
        let staged = stage_from(&root, &home, port)
            .expect("stage")
            .expect("an extension");
        assert!(staged.port_written);

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .expect("the extension's port");
        let (tx, rx) = tokio::sync::oneshot::channel::<String>();
        tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else { return };
            let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else { return };
            while let Some(Ok(message)) = socket.next().await {
                if let tokio_tungstenite::tungstenite::Message::Text(text) = message {
                    let _ = tx.send(text.to_string());
                    return;
                }
            }
        });

        let profile = scratch("live-chrome");
        let child = std::process::Command::new("chromium")
            .args([
                "--headless=new",
                "--no-first-run",
                "--no-default-browser-check",
                "--no-sandbox",
                "--disable-gpu",
                "--disable-dev-shm-usage",
            ])
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(launch_flags(&staged))
            .arg("about:blank")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("chromium");

        let hello = tokio::time::timeout(std::time::Duration::from_secs(40), rx).await;
        let _ = std::process::Command::new("kill").arg(child.id().to_string()).output();
        let hello = hello
            .expect("the extension dialed the staged port within 40 s")
            .expect("a first frame");
        assert!(hello.contains("hello"), "the first frame is the hello: {hello}");
        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&home).ok();
        std::fs::remove_dir_all(&profile).ok();
    }
}
