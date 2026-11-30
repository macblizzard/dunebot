//! First boot: the one screen that creates the owner's account and records how this host is
//! reachable.
//!
//! The daemon used to answer its first boot with one log line telling the operator to run
//! `duned user add` in a shell. That is the right answer for a headless host and a poor one for the
//! box most people have: the slim image has no shell at all, and the person who just ran
//! `docker compose up -d` is sitting at the browser that opened `http://127.0.0.1:8788`. So while the
//! store holds no user, the web app serves this wizard at `/setup` and every `/app` page redirects
//! there; the moment a user exists the wizard answers **404** and is never served again. There is no
//! "re-run setup", no second first user, and no flag that brings it back.
//!
//! ## What it records, and where
//!
//! A `documents` row keyed [`DOCUMENT_KEY`] — the same JSON-document-per-key table every other
//! bridge-owned, engine-independent fact uses (categories, icons, approvals). One row, written once,
//! holding:
//!
//! * the **exposure the owner chose** ([`Exposure::Lan`] or [`Exposure::Tailscale`]),
//! * the **exposure this process could actually see** at the moment setup completed
//!   ([`Record::observed`]) — which is how "chosen Tailscale but the sidecar was not running yet"
//!   stays an honest, checkable statement rather than a claim,
//! * the host's **display name**, and
//! * **when** setup completed.
//!
//! It is a document and not a table because nothing queries it by anything but its key: there is one
//! setup per host, forever.
//!
//! ## Tailscale: what this can and cannot do
//!
//! The daemon cannot join a tailnet. Joining needs `tailscaled`, a socket, and an auth key that this
//! process has no business holding — and a wizard that *pretended* to have done it would be worse
//! than one that says so. So [`Tailnet`] only **reads** what the deployment tells it: whether the
//! `tailscale serve` sidecar is present (`DUNED_TRUST_PROXY`, which the tailnet compose profile sets
//! on this service), whether an auth key is configured (`TS_AUTHKEY`), and — when one of those names
//! really is a DNS name — the address to open. Every sentence the wizard prints about Tailscale is
//! built from that reading, and the copy never says anything was joined.

use crate::accounts;
use crate::store::Store;
use serde_json::{json, Value};

/// The `documents` key this host's setup record lives under.
pub const DOCUMENT_KEY: &str = "setup";

/// The longest display name accepted. Long enough for "studio-mac.tailnet.ts.net", short enough to
/// be a label in the rail rather than a paragraph.
pub const MAX_HOST_NAME_CHARS: usize = 64;

// ---------------------------------------------------------------------------------------------
// Exposure
// ---------------------------------------------------------------------------------------------

/// How a host is reachable. Two choices, because they are the two deployments that exist: a port on
/// a network the owner controls, or a tailnet with `tailscale serve` in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exposure {
    /// Plain HTTP on the published port. The password is the whole perimeter.
    Lan,
    /// Behind the tailnet sidecar / `tailscale serve`: HTTPS, tailnet-only.
    Tailscale,
}

impl Exposure {
    pub fn as_str(self) -> &'static str {
        match self {
            Exposure::Lan => "lan",
            Exposure::Tailscale => "tailscale",
        }
    }

    /// Parse the stored or posted form. Case-insensitive, and `local` is accepted as a synonym for
    /// `lan` because it is what someone typing from memory will write.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "lan" | "local" | "http" => Some(Exposure::Lan),
            "tailscale" | "tailnet" | "ts" | "https" => Some(Exposure::Tailscale),
            _ => None,
        }
    }

    /// The heading the wizard offers, and the same words the settings page repeats.
    pub fn label(self) -> &'static str {
        match self {
            Exposure::Lan => "This computer or my LAN",
            Exposure::Tailscale => "Tailscale",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// What the process can see about Tailscale
// ---------------------------------------------------------------------------------------------

/// The tailnet facts this process is allowed to believe: what the deployment put in the environment.
///
/// Deliberately not a client. Nothing here dials `tailscaled`, mints a certificate or claims a name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tailnet {
    /// The `tailscale serve` sidecar is in front of this process — `DUNED_TRUST_PROXY=tailscale`,
    /// which the tailnet compose profile sets on the `duned` service, or an explicit
    /// `DUNED_TAILSCALE_SIDECAR=1`.
    pub sidecar: bool,
    /// An auth key is configured for the sidecar (`TS_AUTHKEY` / `TS_AUTH_KEY`). Present is not
    /// running: this only changes the sentence the wizard prints, never the state.
    pub authkey: bool,
    /// The name to open, when one of the environment's names really is a DNS name.
    pub dns_name: Option<String>,
}

impl Tailnet {
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// The testable form: every read goes through `lookup`, so a test states the environment it is
    /// describing instead of mutating the process's own (which would race every other test).
    pub fn from_lookup<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let get = |key: &str| {
            lookup(key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let flag = |key: &str| {
            get(key).is_some_and(|value| {
                matches!(
                    value.to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on" | "tailscale" | "tailnet"
                )
            })
        };

        let sidecar =
            flag("DUNED_TRUST_PROXY") || flag("DUNED_TAILSCALE_SIDECAR") || flag("DUNED_TAILNET");
        let authkey = get("TS_AUTHKEY")
            .or_else(|| get("TS_AUTH_KEY"))
            .or_else(|| get("DUNED_TS_AUTHKEY"))
            .is_some();

        // A DNS name, not a container id: `HOSTNAME` in a container is usually twelve hex
        // characters, and printing `https://a1b2c3d4e5f6/` would be an invented address. The
        // validator below is what rejects those, so a plain name simply leaves `dns_name` empty and
        // the wizard points at `tailscale serve status` instead.
        let dns_name = [
            "DUNED_TAILNET_NAME",
            "TS_DNS_NAME",
            "TS_HOSTNAME",
            "DUNED_PUBLIC_HOST",
            "HOSTNAME",
        ]
        .iter()
        .find_map(|key| get(key))
        .and_then(|raw| dns_name(&raw));

        Self { sidecar, authkey, dns_name }
    }

    /// What this process sees. The sidecar is the only thing that makes a host tailnet-reachable;
    /// an auth key that has not been used is a plan, not a state.
    pub fn observed(&self) -> Exposure {
        if self.sidecar {
            Exposure::Tailscale
        } else {
            Exposure::Lan
        }
    }

    /// The address to open, when there is a name to open.
    pub fn https_url(&self) -> Option<String> {
        self.dns_name.as_ref().map(|name| format!("https://{name}/"))
    }
}

/// A string that can be opened as `https://<it>/` — a host name with at least one dot, no scheme, no
/// port, no path. `localhost`, a container id and an IPv4 literal all fail this on purpose.
fn dns_name(raw: &str) -> Option<String> {
    let name = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if name.len() < 4 || name.len() > 253 || !name.contains('.') {
        return None;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    // A bare IPv4 address is not a name: `https://10.0.0.5/` is a certificate error waiting to
    // happen, and it is not what the sidecar's dns name looks like.
    if name.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    Some(name)
}

// ---------------------------------------------------------------------------------------------
// What was recorded
// ---------------------------------------------------------------------------------------------

/// The record `POST /setup` writes, once.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// What the owner chose.
    pub exposure: Exposure,
    /// What this process could see when setup completed. Equal to `exposure` except when the owner
    /// chose Tailscale before the sidecar was up — recorded, never silently corrected.
    pub observed: Exposure,
    pub host_name: String,
    /// The tailnet name the wizard saw, kept so the settings page can say what to open later even
    /// if the environment changes.
    pub tailnet_name: Option<String>,
    pub completed_at: f64,
}

impl Record {
    pub fn to_json(&self) -> Value {
        json!({
            "exposure": self.exposure.as_str(),
            "observed_at_setup": self.observed.as_str(),
            "host_name": self.host_name,
            "tailnet_name": self.tailnet_name,
            "completed_at": self.completed_at,
        })
    }

    /// `None` for a document that is missing a field this build needs: a half-written record is not
    /// a setup, and guessing one would be the "pretend" this module exists to avoid.
    pub fn from_json(value: &Value) -> Option<Self> {
        let host_name = value.get("host_name")?.as_str()?.trim().to_string();
        if !valid_host_name(&host_name) {
            return None;
        }
        Some(Self {
            exposure: Exposure::parse(value.get("exposure")?.as_str()?)?,
            observed: Exposure::parse(value.get("observed_at_setup")?.as_str()?)?,
            host_name,
            tailnet_name: value
                .get("tailnet_name")
                .and_then(Value::as_str)
                .and_then(dns_name),
            completed_at: value.get("completed_at")?.as_f64()?,
        })
    }

    /// Whether the choice the owner recorded is what this process can see now.
    pub fn matches_observation(&self, tailnet: &Tailnet) -> bool {
        self.exposure == tailnet.observed()
    }
}

/// The host's setup record, or `None` on a host that was never set up (or was set up by
/// `duned user add`, which writes a user and no record).
pub fn load(store: &Store) -> Option<Record> {
    let value = store.doc_or(DOCUMENT_KEY, Value::Null);
    if value.is_null() {
        return None;
    }
    Record::from_json(&value)
}

pub fn save(store: &Store, record: &Record) -> bool {
    // `set_doc` swallows a SQLite error; the read-back is what makes `true` mean "it is there".
    store.set_doc(DOCUMENT_KEY, &record.to_json());
    load(store).as_ref() == Some(record)
}

/// Nothing has been set up while the store holds no user. The single definition of "first boot", so
/// the router, the wizard, the boot line and `duned status` cannot disagree about it.
pub fn needs_setup(store: &Store) -> bool {
    store.count_users() == 0
}

// ---------------------------------------------------------------------------------------------
// The host's name
// ---------------------------------------------------------------------------------------------

pub fn valid_host_name(name: &str) -> bool {
    let name = name.trim();
    let chars = name.chars().count();
    chars > 0 && chars <= MAX_HOST_NAME_CHARS && !name.chars().any(|c| c.is_control())
}

/// What to offer as the name before the owner types one.
///
/// An explicit `DUNED_HOST_NAME` wins; then the public host when it is a real DNS name (that is what
/// the owner calls the box when they open it); then the container's `HOSTNAME`, which is the name
/// Docker gave it; then the honest placeholder.
pub fn default_host_name() -> String {
    let from_env = |key: &str| std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    from_env("DUNED_HOST_NAME")
        .filter(|name| valid_host_name(name))
        .or_else(|| from_env("DUNED_PUBLIC_HOST").and_then(|raw| dns_name(&raw)))
        .or_else(|| from_env("HOSTNAME").filter(|name| valid_host_name(name)))
        .unwrap_or_else(|| "this host".to_string())
}

// ---------------------------------------------------------------------------------------------
// Creating the owner
// ---------------------------------------------------------------------------------------------

/// A refusal that names the field it belongs to, so the wizard can put the sentence under the input
/// that caused it — and so the page can be re-rendered with everything except the password.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub field: &'static str,
    pub message: String,
}

impl Refusal {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self { field, message: message.into() }
    }
}

/// Create the first, and only-first, account. The same validation and the same argon2id hashing the
/// CLI `duned user add` and the sign-in bootstrap use (`accounts::valid_username`,
/// `accounts::valid_password`, `accounts::hash_password`, `accounts::params_label`); the difference is
/// only that this one is reached from a form, so the confirmation field is checked here rather than
/// in the markup.
///
/// Returns the new user's id. `Err` means nothing was written.
pub fn create_owner(
    store: &Store,
    username: &str,
    password: &str,
    confirmation: &str,
) -> Result<String, Refusal> {
    let username = username.trim();
    if !accounts::valid_username(username) {
        return Err(Refusal::new(
            "username",
            "The username must be 1-64 characters of letters, digits, '-' '_' or '.'.",
        ));
    }
    if password.is_empty() {
        return Err(Refusal::new("password", "A password is required."));
    }
    if !accounts::valid_password(password) {
        return Err(Refusal::new(
            "password",
            format!(
                "The password must be at least {} characters (and at most {}).",
                accounts::MIN_PASSWORD_CHARS,
                accounts::MAX_PASSWORD_CHARS
            ),
        ));
    }
    if password != confirmation {
        return Err(Refusal::new(
            "confirmation",
            "The two passwords do not match. Nothing was created.",
        ));
    }
    if !needs_setup(store) {
        return Err(Refusal::new(
            "username",
            "This host already has its owner; setup is over.",
        ));
    }
    let hash = accounts::hash_password(password)
        .map_err(|_| Refusal::new("password", "The password could not be hashed."))?;
    let id = crate::auth::random_token(12);
    if !store.create_user(&id, username, &hash, &accounts::params_label()) {
        return Err(Refusal::new("username", "That username is already taken."));
    }
    Ok(id)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("dune-setup-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn store(tag: &str) -> (PathBuf, Store) {
        let dir = scratch(tag);
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        (dir, store)
    }

    fn env(pairs: &[(&str, &str)]) -> Tailnet {
        let map: HashMap<String, String> =
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Tailnet::from_lookup(|key| map.get(key).cloned())
    }

    #[test]
    fn only_a_host_with_no_users_needs_setup() {
        let (dir, store) = store("needs");
        assert!(needs_setup(&store), "a fresh store has no owner");
        let hash = accounts::hash_password("a-long-enough-password").expect("hash");
        assert!(store.create_user("u1", "mo", &hash, &accounts::params_label()));
        assert!(!needs_setup(&store), "one user is a set-up host");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_owner_is_created_with_the_same_hashing_as_the_cli() {
        let (dir, store) = store("owner");
        let id = create_owner(&store, "  mo  ", "a-long-enough-password", "a-long-enough-password")
            .expect("created");
        let user = store.user_by_username("mo").expect("the user exists");
        assert_eq!(user.id, id, "the id the wizard got is the id stored");
        assert_eq!(user.pw_params, accounts::params_label(), "the same parameters as `duned user add`");
        assert!(user.pw_hash.starts_with("$argon2id$"), "an argon2id PHC string, not a plaintext");
        assert!(
            accounts::verify_password(&user.pw_hash, "a-long-enough-password"),
            "the stored hash verifies the password that was typed"
        );
        assert!(
            !user.pw_hash.contains("a-long-enough-password"),
            "the password itself is nowhere in the row"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_short_password_is_refused_and_nothing_is_written() {
        let (dir, store) = store("short");
        let refusal = create_owner(&store, "mo", "short", "short").expect_err("refused");
        assert_eq!(refusal.field, "password");
        assert!(refusal.message.contains("at least 8"), "{}", refusal.message);
        assert_eq!(store.count_users(), 0, "a refused wizard writes no user");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_mismatched_confirmation_is_refused() {
        let (dir, store) = store("confirm");
        let refusal =
            create_owner(&store, "mo", "a-long-enough-password", "a-long-enough-passwerd").expect_err("refused");
        assert_eq!(refusal.field, "confirmation");
        assert_eq!(store.count_users(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_bad_username_is_refused() {
        let (dir, store) = store("username");
        for name in ["", "   ", "mo doe", "mo@example.com", "mo/../root"] {
            let refusal = create_owner(&store, name, "a-long-enough-password", "a-long-enough-password")
                .expect_err(name);
            assert_eq!(refusal.field, "username", "{name:?}");
        }
        assert_eq!(store.count_users(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_second_owner_can_never_be_created_by_the_wizard() {
        let (dir, store) = store("second");
        create_owner(&store, "mo", "a-long-enough-password", "a-long-enough-password").expect("first");
        let refusal = create_owner(&store, "someone", "a-long-enough-password", "a-long-enough-password")
            .expect_err("second");
        assert!(refusal.message.contains("already has its owner"), "{}", refusal.message);
        assert_eq!(store.count_users(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_record_round_trips_through_the_store() {
        let (dir, store) = store("record");
        assert!(load(&store).is_none(), "no record before setup");
        let before = crate::pairing::now().floor();
        let record = Record {
            exposure: Exposure::Tailscale,
            observed: Exposure::Lan,
            host_name: "studio.tail1234.ts.net".to_string(),
            tailnet_name: Some("studio.tail1234.ts.net".to_string()),
            completed_at: crate::pairing::now(),
        };
        assert!(save(&store, &record), "the write is verified by reading it back");
        let read = load(&store).expect("the record is there");
        assert_eq!(read.exposure, Exposure::Tailscale);
        assert_eq!(read.observed, Exposure::Lan, "the observation is stored beside the choice");
        assert_eq!(read.host_name, "studio.tail1234.ts.net");
        assert_eq!(read.tailnet_name.as_deref(), Some("studio.tail1234.ts.net"));
        assert!(read.completed_at >= before);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_or_half_written_record_is_not_a_setup() {
        let (dir, store) = store("half");
        store.set_doc(DOCUMENT_KEY, &json!({ "exposure": "tailscale" }));
        assert!(load(&store).is_none(), "a document without a name and a time is not a record");
        std::fs::remove_dir_all(&dir).ok();
    }

    // ---- what the process is allowed to believe about Tailscale ------------------------------

    #[test]
    fn with_nothing_set_the_host_is_lan_and_no_tailnet_is_claimed() {
        let tailnet = env(&[]);
        assert!(!tailnet.sidecar);
        assert!(!tailnet.authkey);
        assert_eq!(tailnet.observed(), Exposure::Lan);
        assert!(tailnet.https_url().is_none(), "no name, so no address to print");
    }

    #[test]
    fn an_auth_key_alone_does_not_mean_the_sidecar_is_running() {
        let tailnet = env(&[("TS_AUTHKEY", "tskey-auth-abc")]);
        assert!(tailnet.authkey, "the key is configured");
        assert!(!tailnet.sidecar, "configured is not running");
        assert_eq!(
            tailnet.observed(),
            Exposure::Lan,
            "a host with a key and no sidecar is still reachable on its port"
        );
    }

    #[test]
    fn the_sidecar_marks_the_host_as_tailnet_reachable() {
        let tailnet = env(&[("DUNED_TRUST_PROXY", "tailscale")]);
        assert!(tailnet.sidecar);
        assert_eq!(tailnet.observed(), Exposure::Tailscale);
        // And the other spellings the profile may use.
        assert!(env(&[("DUNED_TAILSCALE_SIDECAR", "1")]).sidecar);
        assert!(env(&[("DUNED_TRUST_PROXY", "1")]).sidecar);
        assert!(!env(&[("DUNED_TRUST_PROXY", "off")]).sidecar);
    }

    #[test]
    fn the_dns_name_is_read_only_when_it_really_is_one() {
        let named = env(&[("DUNED_TRUST_PROXY", "tailscale"), ("TS_HOSTNAME", "studio.tail1234.ts.net")]);
        assert_eq!(named.dns_name.as_deref(), Some("studio.tail1234.ts.net"));
        assert_eq!(named.https_url().as_deref(), Some("https://studio.tail1234.ts.net/"));

        // A container id, `localhost` and an address are not names to put in an https:// URL.
        for value in ["a1b2c3d4e5f6", "localhost", "10.0.0.5", "127.0.0.1:8788", "http://x/y"] {
            let tailnet = env(&[("HOSTNAME", value)]);
            assert!(tailnet.dns_name.is_none(), "{value:?} must not become a URL");
        }
    }

    #[test]
    fn the_public_host_is_the_fallback_name() {
        let tailnet = env(&[("DUNED_PUBLIC_HOST", "Studio.Tail1234.ts.net")]);
        assert_eq!(
            tailnet.dns_name.as_deref(),
            Some("studio.tail1234.ts.net"),
            "lower-cased, trailing dot and case removed"
        );
    }

    #[test]
    fn a_recorded_choice_can_be_compared_with_what_is_running() {
        let record = Record {
            exposure: Exposure::Tailscale,
            observed: Exposure::Lan,
            host_name: "host".to_string(),
            tailnet_name: None,
            completed_at: 1.0,
        };
        assert!(!record.matches_observation(&env(&[])), "chosen tailscale, running plain");
        assert!(record.matches_observation(&env(&[("DUNED_TRUST_PROXY", "tailscale")])));
    }

    #[test]
    fn a_control_character_is_not_a_host_name() {
        assert!(valid_host_name("studio"));
        assert!(!valid_host_name(""));
        assert!(!valid_host_name("two\nlines"));
        assert!(!valid_host_name(&"x".repeat(MAX_HOST_NAME_CHARS + 1)));
    }
}
