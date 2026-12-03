//! Accounts: a username and a password, on top of the pairing path — for the case a QR code cannot
//! serve, a person typing on a phone or opening a browser bookmark from anywhere.
//!
//! ## What this file owns
//!
//! * **Hashing.** argon2id at 64 MiB, t=3, p=1 (`argon2` 0.5, RustCrypto — pure Rust, already in the
//!   lockfile's family via `blake2`/`password-hash`, no C and no interpreter).
//! * **Session tokens.** 256 random bits, handed to the caller once; only the SHA-256 of the token is
//!   stored (`store::sessions.token_hash`). A bearer this file never minted cannot be reversed out
//!   of the database.
//! * **Expiry.** 30 days absolute, 7 days idle, checked on *every* authenticated request — inside
//!   `routes::require_device`, the same gate a legacy device ticket passes through. One gate, not two.
//! * **Throttling.** 5 failures / 15 min per username, 10 attempts / min per IP. Both are windows,
//!   never bans: a locked-out owner waits, or resets the password on the host. No administrator.
//!
//! ## What this file deliberately does not own
//!
//! Pairing. It was removed: no route mints or redeems a code. `record_paired_session` stays only for a
//! `sessions` row an old pairing code wrote, so that row still lists and revokes like a sign-in.
//!
//! The threat model — public port, no MFA, no mailer — is written down in `docs/ACCOUNTS.md` rather
//! than implied by this code.

use crate::auth::{random_token, sha256_hex};
use crate::pairing::now;
use crate::routes::AppState;
use crate::store::{SessionRow, Store};
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, SaltString};
use argon2::{Algorithm, Argon2, Params, PasswordVerifier, Version};
use axum::extract::{ConnectInfo, Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

/// argon2id memory cost in KiB. OWASP's minimum for argon2id is 19 MiB at t=2; 64 MiB at t=3 is the
/// setting the owner asked for and what this host can afford (one verify at a time per sign-in).
pub const M_COST: u32 = 64 * 1024;
pub const T_COST: u32 = 3;
pub const P_COST: u32 = 1;

/// How long a session can live at all. Absolute: signing in again is the only way past it.
pub const SESSION_ABSOLUTE_SECONDS: f64 = 30.0 * 86_400.0;
/// How long a session may sit unused. Touched on every authenticated request, so a phone that opens
/// the app weekly never notices; a token left in an abandoned browser does.
pub const SESSION_IDLE_SECONDS: f64 = 7.0 * 86_400.0;

/// Refused before hashing. Length only — no composition rule, because composition rules push people
/// towards `Password1!` and are not a strength measure (NIST SP 800-63B says the same).
pub const MIN_PASSWORD_CHARS: usize = 8;
pub const MAX_PASSWORD_CHARS: usize = 1024;
pub const MAX_USERNAME_CHARS: usize = 64;

/// One named account. A window, not a ban: after `USER_WINDOW_SECONDS` the counter is empty again
/// with no operator involved.
pub const USER_FAILURES: u32 = 5;
pub const USER_WINDOW_SECONDS: f64 = 15.0 * 60.0;
/// One client address. Attempts, not failures: this is the knob that costs an attacker something
/// even when it guesses right, and it bounds argon2 work per source.
pub const IP_ATTEMPTS: u32 = 10;
pub const IP_WINDOW_SECONDS: f64 = 60.0;

/// The one sentence a failed sign-in answers. Wrong user and wrong password must be the same answer:
/// a different sentence tells an attacker which half to keep.
pub const LOGIN_FAILED: &str = "incorrect username or password";
pub const LOGIN_THROTTLED: &str = "too many sign-in attempts";

/// Parameters in a readable form, beside the PHC string. The PHC string already carries them; this
/// column exists so an operator (and a future migration) can see which rows predate a parameter
/// change without parsing every hash.
pub fn params_label() -> String {
    format!("argon2id,m={M_COST},t={T_COST},p={P_COST},v=19")
}

pub fn argon2() -> Argon2<'static> {
    let params = Params::new(M_COST, T_COST, P_COST, None).expect("argon2 params are constants");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// A fresh PHC string (salt included, generated from the OS RNG). `Err` is a programming error, not
/// a user error: the parameters above are valid, so the only way here is a broken build.
pub fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    argon2()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|e| e.to_string())
}

/// One verify, no early exit: argon2 itself does the constant-time comparison.
pub fn verify_password(phc: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc) else {
        return false;
    };
    argon2().verify_password(password.as_bytes(), &parsed).is_ok()
}

/// The hash an unknown (or disabled) user is verified against, computed once per process at the same
/// parameters as a real one. Its purpose is timing, not authentication: the login path then spends
/// the same ~100 ms whether or not the username exists, so a response time cannot be used to
/// enumerate accounts. Never matches, because nobody knows its plaintext.
fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        hash_password(&format!("dunebot-dummy-{}", random_token(24)))
            .expect("argon2id with constant parameters")
    })
}

/// The bearer token's stored form. 256 bits of entropy means an unsalted, fast hash is the right
/// primitive (this is a bearer secret, not a human password) — and it must be a plain hash, because
/// the lookup is by hash: the row is found without comparing a secret per row.
pub fn token_hash(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

/// The shape a username may have. Deliberately permissive (letters, digits, `-`, `_`, `.`): the
/// point is to keep it printable and unambiguous in a log line, not to impose a naming scheme.
pub fn valid_username(name: &str) -> bool {
    let chars = name.chars().count();
    chars > 0
        && chars <= MAX_USERNAME_CHARS
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub fn valid_password(password: &str) -> bool {
    let chars = password.chars().count();
    chars >= MIN_PASSWORD_CHARS && chars <= MAX_PASSWORD_CHARS
}

// ---------------------------------------------------------------------------------------------
// Throttling
// ---------------------------------------------------------------------------------------------

/// A fixed window that counts *failures* and can be cleared by a success.
///
/// `gate()` is a read: it never increments, so checking before verifying cannot let a caller burn
/// its own allowance by trying. `fail()` is the only thing that consumes it, and `clear()` on a good
/// password means a person who mistypes twice and then succeeds starts the next window clean.
pub struct FailureWindow {
    hits: Mutex<HashMap<String, (u32, f64)>>,
    max: u32,
    window: f64,
}

impl FailureWindow {
    pub fn new(max: u32, window_secs: f64) -> Self {
        Self { hits: Mutex::new(HashMap::new()), max, window: window_secs }
    }

    /// `Err(retry_after_secs)` when this key has used up its window.
    pub fn gate(&self, key: &str) -> Result<(), u64> {
        let mut hits = self.hits.lock().unwrap();
        let ts = now();
        // One sweep per call keeps the map bounded by "keys seen in the last window" — a public
        // port sees churn in usernames, and an unbounded map would be its own denial of service.
        hits.retain(|_, (_, until)| *until > ts);
        match hits.get(key) {
            Some((count, until)) if *count >= self.max => Err(((*until - ts).max(1.0)) as u64),
            _ => Ok(()),
        }
    }

    pub fn fail(&self, key: &str) {
        let mut hits = self.hits.lock().unwrap();
        let ts = now();
        let entry = hits.entry(key.to_string()).or_insert((0, ts + self.window));
        if ts >= entry.1 {
            *entry = (0, ts + self.window);
        }
        entry.0 += 1;
    }

    pub fn clear(&self, key: &str) {
        self.hits.lock().unwrap().remove(key);
    }
}

/// The per-host counters. Held on `AppState` (not in the database) on purpose: they are a rate, not
/// a fact worth surviving a restart, and an attacker restarting the daemon is not in the model.
pub struct Accounts {
    failures: FailureWindow,
    attempts: FailureWindow,
}

impl Accounts {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            failures: FailureWindow::new(USER_FAILURES, USER_WINDOW_SECONDS),
            attempts: FailureWindow::new(IP_ATTEMPTS, IP_WINDOW_SECONDS),
        })
    }

    /// Per-username failure gate. Keyed on the lowercased name, because `Mo` and `mo` are the same
    /// account (the column is `COLLATE NOCASE`) and must share one counter.
    pub fn user_gate(&self, username: &str) -> Result<(), u64> {
        self.failures.gate(&username.to_lowercase())
    }

    pub fn note_failure(&self, username: &str) {
        self.failures.fail(&username.to_lowercase());
    }

    pub fn clear_failures(&self, username: &str) {
        self.failures.clear(&username.to_lowercase());
    }

    /// Per-IP attempt gate: every login attempt, right or wrong, consumes one.
    pub fn ip_gate(&self, ip: &str) -> Result<(), u64> {
        self.attempts.gate(ip)?;
        self.attempts.fail(ip);
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------------------------

/// What a successful sign-in hands back. The token is returned to the caller and then forgotten by
/// this process: only its hash was ever stored.
pub struct Issued {
    pub token: String,
    pub session_id: String,
    pub expires_at: f64,
}

#[derive(Debug)]
pub enum LoginError {
    /// Wrong user, wrong password, disabled account, or a bootstrap that was not permitted. One
    /// variant on purpose: the handler has no way to answer them differently.
    Credentials,
    Throttled(u64),
    BadRequest(&'static str),
}

/// Mint one session. The id is public (it is what the device list shows and revokes); the token is
/// the credential.
pub fn issue(store: &Store, user_id: Option<&str>, label: &str) -> Issued {
    let token = random_token(32);
    let session_id = random_token(12);
    let expires_at = now() + SESSION_ABSOLUTE_SECONDS;
    store.add_session(
        &session_id,
        user_id,
        &token_hash(&token),
        if label.trim().is_empty() { "sign-in" } else { label.trim() },
        expires_at,
    );
    Issued { token, session_id, expires_at }
}

/// Resolve a bearer to a live session, applying both expiries and moving the idle clock.
///
/// This is the function `require_device` calls, so a browser session and a pairing ticket are
/// checked in one place. An expired session is revoked on the spot rather than merely refused, so
/// the device list says what happened instead of showing a session that silently stopped working.
pub fn authenticate_at(store: &Store, token: &str, at: f64) -> Option<SessionRow> {
    let session = store.session_by_token_hash(&token_hash(token))?;
    let session = live(store, session, at)?;
    store.touch_session(&session.id, at);
    Some(session)
}

/// Both expiries, and nothing about the clock. `Some` means the row may act; an expired or idle row
/// is revoked here so the device list cannot disagree with the gate.
fn live(store: &Store, session: SessionRow, at: f64) -> Option<SessionRow> {
    if session.revoked_at.is_some() {
        return None;
    }
    if at >= session.expires_at {
        store.revoke_session(&session.id, at);
        return None;
    }
    if at - session.last_used_at >= SESSION_IDLE_SECONDS {
        store.revoke_session(&session.id, at);
        return None;
    }
    Some(SessionRow { last_used_at: at, ..session })
}

pub fn authenticate(store: &Store, token: &str) -> Option<SessionRow> {
    authenticate_at(store, token, now())
}

/// Is `id` a session that may still act? `id` is a **principal** (the id a ticket was minted for),
/// not a token, so this is the check a socket makes after redeeming a ticket: a device row is not
/// the only principal a ticket can name any more, and `devices` has no row for a password sign-in.
pub fn session_is_live(store: &Store, id: &str) -> bool {
    store
        .session_by_id(id)
        .and_then(|session| live(store, session, now()))
        .is_some()
}

/// May this principal hold the app socket (`routes::ws_upgrade`)?
///
/// A device row decides for itself, as it always has. A **password** session (one no `devices` row
/// stands behind) decides for itself too, because that is the credential a sign-in produces. A
/// *paired* session never bypasses its device row: a revoked device must not re-enter through the
/// session row that was written beside it, which is exactly the hole `device_active` closed.
pub fn socket_principal_allowed(store: &Store, id: &str) -> bool {
    if store.device_active(id) {
        return true;
    }
    match store.session_by_id(id) {
        Some(session) if !session.paired => live(store, session, now()).is_some(),
        _ => false,
    }
}

/// Give a device that arrived by pairing code its `sessions` row. The hash is derived from the
/// refresh token but is not the refresh token's own hash: the token stored in `devices` stays the
/// only credential for `/v1/token`, and a refresh token still cannot be used as a bearer token.
pub fn record_paired_session(store: &Store, device_id: &str, name: &str, platform: &str, refresh: &str) {
    store.add_session(
        device_id,
        store.sole_user_id().as_deref(),
        &token_hash(&format!("pair:{refresh}")),
        &format!("{name} ({platform})"),
        now() + SESSION_ABSOLUTE_SECONDS,
    );
}

/// Verify a username and password and issue a session — or refuse identically.
///
/// `may_create` is the first-run branch: with zero users in the database, a caller allowed to
/// bootstrap becomes the first account. `routes::login` passes `true` only for a loopback peer that
/// did not arrive through a proxy (or when `DUNED_ACCOUNT_BOOTSTRAP=1` is set explicitly), so a
/// public port can never be claimed by whoever connects first; and `duned user add` remains the
/// documented way in.
pub fn create_or_login(
    store: &Store,
    throttles: &Accounts,
    username: &str,
    password: &str,
    label: &str,
    may_create: bool,
) -> Result<Issued, LoginError> {
    let username = username.trim();
    if !valid_username(username) {
        return Err(LoginError::BadRequest(
            "username must be 1-64 characters of letters, digits, '-' '_' or '.'",
        ));
    }
    if password.is_empty() || password.chars().count() > MAX_PASSWORD_CHARS {
        return Err(LoginError::BadRequest("a password is required"));
    }
    if let Err(retry_after) = throttles.user_gate(username) {
        return Err(LoginError::Throttled(retry_after));
    }

    // First run: no user exists yet. Creating one here is *not* a default account — the name and
    // password are the caller's — but it is a claim, so it is gated by `may_create`.
    if store.count_users() == 0 {
        if !may_create {
            return Err(LoginError::Credentials);
        }
        if !valid_password(password) {
            return Err(LoginError::BadRequest("password must be at least 8 characters"));
        }
        let hash = hash_password(password).map_err(|_| LoginError::Credentials)?;
        if store.create_user(&random_token(12), username, &hash, &params_label()) {
            if let Some(user) = store.user_by_username(username) {
                throttles.clear_failures(username);
                return Ok(issue(store, Some(&user.id), label));
            }
        }
        // Lost a race with another first-run caller: fall through and sign in normally.
    }

    // Exactly one argon2 verify on every path below, including the two that cannot succeed. The
    // cost is the answer: a caller cannot tell "no such user" from "wrong password" by timing it.
    let user = store.user_by_username(username).filter(|u| u.disabled_at.is_none());
    let (phc, stored) = match user.as_ref() {
        Some(user) => (user.pw_hash.as_str(), true),
        None => (dummy_hash(), false),
    };
    let matched = verify_password(phc, password) && stored;

    if !matched {
        throttles.note_failure(username);
        return Err(LoginError::Credentials);
    }
    let user = user.expect("matched implies a live user");
    throttles.clear_failures(username);
    Ok(issue(store, Some(&user.id), label))
}

// ---------------------------------------------------------------------------------------------
// Routes — `/v1/account/*`, the same prefix and error shape as the rest of `/v1`
// ---------------------------------------------------------------------------------------------

fn error(status: StatusCode, detail: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "detail": detail })))
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    /// Shown in the device list. Optional: an app that does not name itself is still a session.
    #[serde(default)]
    pub label: Option<String>,
}

/// POST /v1/account/login — create-or-login. Answers a token and its expiry; a failure is the same
/// 401 for every cause that could reveal whether an account exists.
pub async fn login(
    State(st): State<Arc<AppState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    // The client address, which behind the tailscale sidecar is the one the sidecar forwarded —
    // otherwise every tailnet device would share one password-guessing budget (`routes::client_key`).
    if let Err(retry_after) = st.accounts.ip_gate(&crate::routes::client_key(&peer, &headers)) {
        return Err(throttled(retry_after));
    }
    let may_create = crate::routes::is_loopback(&peer) && !crate::routes::proxied(&headers)
        || std::env::var("DUNED_ACCOUNT_BOOTSTRAP").is_ok_and(|v| v == "1");

    match create_or_login(
        &st.store,
        &st.accounts,
        &body.username,
        &body.password,
        body.label.as_deref().unwrap_or("password sign-in"),
        may_create,
    ) {
        Ok(issued) => {
            // The username is safe in a log line; a password, a hash and a token are not, and none of
            // them is ever formatted into one.
            eprintln!("account/login: signed in as {:?}", body.username.trim());
            let session = st.store.session_by_id(&issued.session_id);
            Ok(Json(json!({
                "token": issued.token,
                "session_id": issued.session_id,
                "expires_at": issued.expires_at,
                "idle_expires_at": issued.expires_at.min(now() + SESSION_IDLE_SECONDS),
                "absolute_ttl": SESSION_ABSOLUTE_SECONDS,
                "idle_ttl": SESSION_IDLE_SECONDS,
                "user": session.as_ref().and_then(|s| s.username.clone()),
                "protocol_version": crate::routes::PROTOCOL_VERSION,
            })))
        }
        Err(LoginError::Credentials) => {
            eprintln!("account/login: refused (credentials)");
            Err(error(StatusCode::UNAUTHORIZED, LOGIN_FAILED))
        }
        Err(LoginError::Throttled(retry_after)) => Err(throttled(retry_after)),
        Err(LoginError::BadRequest(detail)) => Err(error(StatusCode::BAD_REQUEST, detail)),
    }
}

fn throttled(retry_after: u64) -> (StatusCode, Json<Value>) {
    eprintln!("account/login: throttled (retry {retry_after}s)");
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "detail": LOGIN_THROTTLED, "retry_after": retry_after })),
    )
}

/// The bearer this request presented. `require_device` answers *who*; this answers *with what*,
/// which is what logout needs in order to revoke the exact session that called it.
fn presented(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// POST /v1/account/logout — revoke the calling session. Answers 200 even for a bearer that has
/// already expired: "sign out" must not fail at the one moment it is being used.
pub async fn logout(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let token = presented(&headers).ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    let session = st
        .store
        .session_by_token_hash(&token_hash(&token))
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unknown session"))?;
    let revoked = st.store.revoke_session(&session.id, now());
    // A paired session and a device are the same row id: revoking one must stop the other.
    if session.paired {
        st.store.revoke(&session.id);
    }
    // A password session can hold the relay socket too (`routes::ws_upgrade`), so the close is not
    // the paired case's alone: signing out ends the conversation as well as the session.
    st.relay_sockets.close_device(&session.id);
    Ok(Json(json!({ "revoked": revoked, "session_id": session.id })))
}

/// GET /v1/account/session — what this bearer is, and when it dies.
pub async fn session_info(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let token = presented(&headers).ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    let session = authenticate(&st.store, &token)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unknown, expired or revoked session"))?;
    Ok(Json(json!({
        "session_id": session.id,
        "user": session.username,
        "label": session.label,
        "paired": session.paired,
        "created_at": session.created_at,
        "last_used_at": session.last_used_at,
        "expires_at": session.expires_at,
        "idle_expires_at": (session.last_used_at + SESSION_IDLE_SECONDS).min(session.expires_at),
    })))
}

/// GET /v1/account/sessions — the device list: every session, paired or password, live or revoked.
pub async fn list_sessions(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let token = presented(&headers).ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    let me = authenticate(&st.store, &token)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unknown, expired or revoked session"))?;
    let sessions: Vec<Value> = st
        .store
        .list_sessions()
        .into_iter()
        .map(|s| {
            let live = s.revoked_at.is_none() && now() < s.expires_at;
            json!({
                "session_id": s.id,
                "user": s.username,
                "label": s.label,
                "paired": s.paired,
                "created_at": s.created_at,
                "last_used_at": s.last_used_at,
                "expires_at": s.expires_at,
                "revoked_at": s.revoked_at,
                "live": live,
                "current": s.id == me.id,
            })
        })
        .collect();
    Ok(Json(json!({ "sessions": sessions })))
}

/// DELETE /v1/account/sessions/{session_id} — revoke one device. A session minted by a pairing code
/// carries the device id, so this revokes the device too: one action, both tables, and its open
/// relay socket is closed rather than waiting for the next ticket to expire.
pub async fn revoke_session(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    UrlPath(session_id): UrlPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let token = presented(&headers).ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    authenticate(&st.store, &token)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unknown, expired or revoked session"))?;
    let target = st
        .store
        .session_by_id(&session_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "unknown session"))?;
    let revoked = st.store.revoke_session(&target.id, now());
    if target.paired {
        st.store.revoke(&target.id);
    }
    // Any session can hold a relay socket now, so the close is unconditional: a revoke must end the
    // conversation it was watching, not wait for the next ticket to expire.
    let sockets_closed = st.relay_sockets.close_device(&target.id);
    eprintln!(
        "account/sessions: revoked {:?} (paired={}, by_bearer)",
        target.label, target.paired
    );
    Ok(Json(json!({
        "revoked": revoked,
        "session_id": target.id,
        "paired": target.paired,
        "sockets_closed": sockets_closed,
        "revoked_at": now(),
    })))
}

/// DELETE /v1/account/sessions/{session_id}/revoked — forget a session that is *already* revoked.
///
/// The device list is the sessions list (`docs/ACCOUNTS.md` §2), so a signed-in phone that pressed
/// Remove holds a session id and there is no `devices` row behind it. Without this route the phone
/// could revoke a row and never clear it: eleven tombstones, most of them long dead, and a Remove
/// button whose only possible answer was "there is nothing to remove". A live session is refused
/// with the sentence that names the revoke, and an unknown id is a 404 — the same three answers,
/// in the same words, as `DELETE /v1/devices/{id}/revoked`.
pub async fn purge_session(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    UrlPath(session_id): UrlPath<String>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let token = presented(&headers).ok_or_else(|| error(StatusCode::UNAUTHORIZED, "missing bearer token"))?;
    authenticate(&st.store, &token)
        .ok_or_else(|| error(StatusCode::UNAUTHORIZED, "unknown, expired or revoked session"))?;
    crate::routes::purge_id(&st, &session_id, "session")
}

// ---------------------------------------------------------------------------------------------
// `duned user add|reset|list` — the operator's side, on the state database directly
// ---------------------------------------------------------------------------------------------

/// Read a secret from the terminal with echo off, or from stdin when the command is piped.
///
/// Two modes, one rule: the password is never an argument. An argument is in `ps` for every process
/// on the box and in the shell's history file; a pipe is what a container's first boot uses
/// (`printf '%s\n' "$PW" | duned user add mo`), and a TTY is what a person uses.
pub(crate) fn read_secret(prompt: &str) -> std::io::Result<String> {
    use std::io::{BufRead, Write};
    let mut line = String::new();
    if stdin_is_tty() {
        eprint!("{prompt}");
        let _ = std::io::stderr().flush();
        let guard = EchoOff::engage();
        let read = std::io::stdin().lock().read_line(&mut line);
        drop(guard);
        eprintln!();
        read?;
    } else {
        std::io::stdin().lock().read_line(&mut line)?;
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg(unix)]
fn stdin_is_tty() -> bool {
    // SAFETY: `isatty` is a pure query on a file descriptor the process already owns.
    unsafe { libc::isatty(libc::STDIN_FILENO) == 1 }
}

#[cfg(not(unix))]
fn stdin_is_tty() -> bool {
    false
}

/// Echo off while it is alive, restored on drop — including on the error path, so a failed read
/// cannot leave a terminal that prints every key.
#[cfg(unix)]
struct EchoOff {
    saved: Option<libc::termios>,
}

#[cfg(unix)]
impl EchoOff {
    fn engage() -> Self {
        // SAFETY: tcgetattr/tcsetattr on fd 0 with a `termios` this frame owns; the saved value is
        // restored in `drop`. Nothing here is shared across threads — the CLI is single-threaded.
        unsafe {
            let mut term: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(libc::STDIN_FILENO, &mut term) != 0 {
                return Self { saved: None };
            }
            let saved = term;
            term.c_lflag &= !libc::ECHO;
            libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &term);
            Self { saved: Some(saved) }
        }
    }
}

#[cfg(unix)]
impl Drop for EchoOff {
    fn drop(&mut self) {
        if let Some(saved) = self.saved {
            // SAFETY: restoring the exact value tcgetattr returned for fd 0.
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, &saved);
            }
        }
    }
}

#[cfg(not(unix))]
struct EchoOff;

#[cfg(not(unix))]
impl EchoOff {
    fn engage() -> Self {
        Self
    }
}

/// One password, asked for twice when a person is typing and once when it is piped.
fn ask_password(name: &str) -> Result<String, String> {
    let first = read_secret(&format!("Password for {name}: "))
        .map_err(|e| format!("cannot read the password: {e}"))?;
    if first.is_empty() {
        return Err("the password was empty; nothing was changed".to_string());
    }
    if !valid_password(&first) {
        return Err(format!(
            "the password must be at least {MIN_PASSWORD_CHARS} characters; nothing was changed"
        ));
    }
    if stdin_is_tty() {
        let again = read_secret("Again: ").map_err(|e| format!("cannot read the password: {e}"))?;
        if again != first {
            return Err("the two passwords did not match; nothing was changed".to_string());
        }
    }
    Ok(first)
}

/// `duned user <subcommand>`. Returns the process exit status: 0 done, 1 refused.
pub fn run_user(home: &std::path::Path, command: &crate::cli::UserCommand) -> i32 {
    if let Err(e) = std::fs::create_dir_all(home) {
        eprintln!("duned user: cannot create {}: {e}", home.display());
        return 1;
    }
    let store = match Store::open(&home.join("bridge.db")) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("duned user: cannot open {}: {e}", home.join("bridge.db").display());
            return 1;
        }
    };
    match command {
        crate::cli::UserCommand::Add { name, json } => {
            let name = name.trim();
            if !valid_username(name) {
                eprintln!(
                    "duned user: {:?} is not a username (1-{MAX_USERNAME_CHARS} letters, digits, \
                     '-' '_' or '.')",
                    name
                );
                return 1;
            }
            if store.user_by_username(name).is_some() {
                eprintln!(
                    "duned user: {:?} already exists — use `duned user reset {name}` to change its \
                     password",
                    name
                );
                return 1;
            }
            let password = match ask_password(name) {
                Ok(password) => password,
                Err(message) => {
                    eprintln!("duned user: {message}");
                    return 1;
                }
            };
            let hash = match hash_password(&password) {
                Ok(hash) => hash,
                Err(e) => {
                    eprintln!("duned user: cannot hash the password: {e}");
                    return 1;
                }
            };
            let id = random_token(12);
            if !store.create_user(&id, name, &hash, &params_label()) {
                eprintln!("duned user: {:?} could not be created (a name collision?)", name);
                return 1;
            }
            if *json {
                println!("{}", json!({ "created": name, "id": id, "sessions_revoked": 0 }));
            } else {
                // The name, never the password, and never a hash: this line may be in a log.
                println!("created user {name:?}");
                println!("  sign in at /app/login, or POST /v1/account/login with this username");
            }
            0
        }
        crate::cli::UserCommand::Reset { name, json } => {
            let name = name.trim();
            let Some(user) = store.user_by_username(name) else {
                eprintln!("duned user: no user named {name:?} (see `duned user list`)");
                return 1;
            };
            let password = match ask_password(name) {
                Ok(password) => password,
                Err(message) => {
                    eprintln!("duned user: {message}");
                    return 1;
                }
            };
            let hash = match hash_password(&password) {
                Ok(hash) => hash,
                Err(e) => {
                    eprintln!("duned user: cannot hash the password: {e}");
                    return 1;
                }
            };
            if !store.set_user_password(name, &hash, &params_label()) {
                eprintln!("duned user: the password for {name:?} was not changed");
                return 1;
            }
            // The whole point of a reset: anything signed in with the old password is now a session
            // nobody can vouch for.
            let revoked = store.revoke_all_sessions(&user.id, now());
            if *json {
                println!(
                    "{}",
                    json!({ "reset": user.username, "id": user.id, "sessions_revoked": revoked })
                );
            } else {
                println!("reset the password for {:?}: {revoked} session(s) revoked", user.username);
            }
            0
        }
        crate::cli::UserCommand::List { json } => {
            let users = store.list_users();
            let sessions = store.list_sessions();
            let live_of = |user_id: &str| {
                sessions
                    .iter()
                    .filter(|s| {
                        s.user_id.as_deref() == Some(user_id)
                            && s.revoked_at.is_none()
                            && now() < s.expires_at
                    })
                    .count()
            };
            if *json {
                let rows: Vec<Value> = users
                    .iter()
                    .map(|u| {
                        json!({
                            "id": u.id,
                            "username": u.username,
                            "created_at": u.created_at,
                            "pw_params": u.pw_params,
                            "disabled": u.disabled_at.is_some(),
                            "live_sessions": live_of(&u.id),
                        })
                    })
                    .collect();
                println!("{}", json!({ "users": rows, "count": rows.len() }));
            } else if users.is_empty() {
                println!("no users yet — create one with `duned user add <name>`");
            } else {
                for user in &users {
                    // The parameters are printed because a host upgraded across a parameter change
                    // would otherwise have no way to see which rows are still at the old cost.
                    println!(
                        "{:<24} created {}  {:<32} {} live session(s){}",
                        user.username,
                        crate::web::stamp(user.created_at),
                        user.pw_params,
                        live_of(&user.id),
                        if user.disabled_at.is_some() { "  (disabled)" } else { "" },
                    );
                }
            }
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duned-accounts-{name}-{}-{}",
            std::process::id(),
            random_token(4)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn store(name: &str) -> (PathBuf, Store) {
        let dir = scratch(name);
        let store = Store::open(&dir.join("bridge.db")).expect("store");
        (dir, store)
    }

    fn add_user(store: &Store, name: &str, password: &str) -> String {
        let id = random_token(12);
        let hash = hash_password(password).expect("hash");
        assert!(store.create_user(&id, name, &hash, &params_label()));
        id
    }

    /// The hash round-trips, and the stored value is a PHC string — not the password, and not
    /// something a dump of `bridge.db` can be turned back into a password with.
    #[test]
    fn a_password_hashes_and_verifies() {
        let hash = hash_password("correct horse battery staple").expect("hash");
        assert!(hash.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "unexpected PHC: {hash}");
        assert!(!hash.contains("correct horse"), "the password is in the hash");
        assert!(verify_password(&hash, "correct horse battery staple"));
    }

    /// Same password, different salt, different hash: one leak does not crack the other row.
    #[test]
    fn two_hashes_of_the_same_password_differ() {
        let a = hash_password("same password").expect("hash");
        let b = hash_password("same password").expect("hash");
        assert_ne!(a, b);
        assert!(verify_password(&a, "same password") && verify_password(&b, "same password"));
    }

    #[test]
    fn a_wrong_password_is_refused() {
        let hash = hash_password("the real one").expect("hash");
        assert!(!verify_password(&hash, "the real onE"));
        assert!(!verify_password(&hash, ""));
        assert!(!verify_password("not-a-phc-string", "the real one"));
    }

    /// The constant-work claim, measured: an unknown username spends the same argon2 verify as a
    /// known one with a bad password. The bounds are deliberately loose (a shared machine moves
    /// timings by 2x on a bad day) — what is being asserted is *same order of cost*, not equality,
    /// and the structural half of the claim is that both calls go through `dummy_hash()`/`verify`.
    #[test]
    fn an_unknown_user_costs_as_much_as_a_wrong_password() {
        let (dir, store) = store("timing");
        add_user(&store, "mo", "a-real-password");
        let throttles = Accounts::new();

        let started = std::time::Instant::now();
        let unknown = create_or_login(&store, &throttles, "ghost", "a-real-password", "t", false);
        let unknown_took = started.elapsed();

        let started = std::time::Instant::now();
        let wrong = create_or_login(&store, &throttles, "mo", "not-the-password", "t", false);
        let wrong_took = started.elapsed();

        assert!(matches!(unknown, Err(LoginError::Credentials)));
        assert!(matches!(wrong, Err(LoginError::Credentials)));
        // Both paths did a real 64 MiB argon2 verify: tens of milliseconds, never a microsecond
        // "user not found" fast path.
        assert!(unknown_took.as_millis() >= 10, "a missing account returned in {unknown_took:?}");
        assert!(wrong_took.as_millis() >= 10, "a bad credential returned in {wrong_took:?}");
        let ratio = unknown_took.as_secs_f64() / wrong_took.as_secs_f64().max(f64::MIN_POSITIVE);
        assert!((0.4..2.5).contains(&ratio), "unknown/wrong ratio {ratio:.2} is not constant-work");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The dummy hash is a real, unreachable argon2id hash at the same parameters.
    #[test]
    fn the_dummy_hash_is_argon2id_at_the_stored_parameters() {
        let dummy = dummy_hash();
        assert!(dummy.starts_with("$argon2id$v=19$m=65536,t=3,p=1$"), "unexpected dummy: {dummy}");
        assert_eq!(dummy_hash(), dummy, "the dummy is computed once");
        assert!(!verify_password(dummy, ""));
        assert!(!verify_password(dummy, "dunebot"));
    }

    /// A session token is 256 bits and only its SHA-256 is stored.
    #[test]
    fn only_the_hash_of_a_session_token_is_stored() {
        let (dir, store) = store("token");
        let user = add_user(&store, "mo", "a-real-password");
        let issued = issue(&store, Some(&user), "phone");
        assert_eq!(issued.token.len(), 43, "32 bytes base64url, no padding");

        let row = store.session_by_token_hash(&token_hash(&issued.token)).expect("stored");
        assert_eq!(row.id, issued.session_id);
        assert_eq!(row.label, "phone");
        assert!(row.user_id.as_deref() == Some(user.as_str()));
        assert_eq!(row.username.as_deref(), Some("mo"));
        // The bearer itself is nowhere in the row, and the row's hash is not the bearer.
        assert_ne!(token_hash(&issued.token), issued.token);
        assert!(!row.label.contains(&issued.token));
        // A different token hashes differently, so a stolen hash cannot be replayed as a token.
        assert!(store.session_by_token_hash(&issued.token).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_dies_at_its_absolute_expiry() {
        let (dir, store) = store("absolute");
        let user = add_user(&store, "mo", "a-real-password");
        let issued = issue(&store, Some(&user), "phone");
        // A session used every six days stays inside the idle window, so the only clock that can end
        // it here is the absolute one.
        let mut at = now();
        while at + SESSION_IDLE_SECONDS - 60.0 < issued.expires_at - 1.0 {
            at += SESSION_IDLE_SECONDS - 60.0;
            assert!(authenticate_at(&store, &issued.token, at).is_some(), "idle use keeps it alive");
        }
        assert!(authenticate_at(&store, &issued.token, issued.expires_at - 1.0).is_some());
        assert!(authenticate_at(&store, &issued.token, issued.expires_at).is_none());
        // The row says what happened instead of vanishing.
        let row = store.session_by_id(&issued.session_id).expect("row stays");
        assert!(row.revoked_at.is_some(), "an expired session is revoked, not merely refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_dies_after_seven_idle_days() {
        let (dir, store) = store("idle");
        let user = add_user(&store, "mo", "a-real-password");
        let issued = issue(&store, Some(&user), "phone");
        let start = now();
        assert!(authenticate_at(&store, &issued.token, start).is_some(), "first use is fine");
        // One day short of the idle window: still alive, and the touch moved the clock.
        let alive = start + SESSION_IDLE_SECONDS - 60.0;
        assert!(authenticate_at(&store, &issued.token, alive).is_some());
        // A week of silence from *that* touch: gone.
        assert!(authenticate_at(&store, &issued.token, alive + SESSION_IDLE_SECONDS).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Absolute beats idle: touching a session cannot extend it past 30 days.
    #[test]
    fn use_does_not_extend_the_absolute_expiry() {
        let (dir, store) = store("absolute-beats-idle");
        let user = add_user(&store, "mo", "a-real-password");
        let issued = issue(&store, Some(&user), "phone");
        // Touch it constantly (every day) right up to the end: the last touch must not buy a 31st.
        let mut at = now();
        while at < issued.expires_at - 2.0 * 86_400.0 {
            at += 86_400.0;
            assert!(authenticate_at(&store, &issued.token, at).is_some());
        }
        assert!(authenticate_at(&store, &issued.token, issued.expires_at - 1.0).is_some());
        assert!(
            authenticate_at(&store, &issued.token, issued.expires_at + 1.0).is_none(),
            "constant use must not extend past the absolute expiry"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_revoked_session_is_refused_immediately() {
        let (dir, store) = store("revoke");
        let user = add_user(&store, "mo", "a-real-password");
        let issued = issue(&store, Some(&user), "phone");
        assert!(authenticate(&store, &issued.token).is_some());
        assert!(store.revoke_session(&issued.session_id, now()));
        assert!(authenticate(&store, &issued.token).is_none());
        assert!(!store.revoke_session(&issued.session_id, now()), "revoking twice is not a success");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resetting_a_password_revokes_every_session_of_that_user() {
        let (dir, store) = store("reset");
        let user = add_user(&store, "mo", "a-real-password");
        let first = issue(&store, Some(&user), "phone");
        let second = issue(&store, Some(&user), "laptop");
        let other = add_user(&store, "guest", "another-password");
        let untouched = issue(&store, Some(&other), "tablet");

        assert_eq!(store.revoke_all_sessions(&user, now()), 2);
        assert!(authenticate(&store, &first.token).is_none());
        assert!(authenticate(&store, &second.token).is_none());
        assert!(authenticate(&store, &untouched.token).is_some(), "another user is untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 5 failures / 15 min per username, as a window: the fourth failure still lets you try, the
    /// sixth is refused, and the refusal names a retry that expires on its own.
    #[test]
    fn the_username_window_locks_after_five_failures_and_expires() {
        let (_dir, store) = store("user-window");
        add_user(&store, "mo", "a-real-password");
        let throttles = Accounts::new();

        for attempt in 0..USER_FAILURES {
            let refused = create_or_login(&store, &throttles, "mo", "wrong", "t", false);
            assert!(matches!(refused, Err(LoginError::Credentials)), "attempt {attempt}");
        }
        match create_or_login(&store, &throttles, "mo", "a-real-password", "t", false) {
            Err(LoginError::Throttled(retry)) => {
                assert!(retry > 0 && retry <= USER_WINDOW_SECONDS as u64, "retry {retry}");
            }
            _ => panic!("the sixth attempt must be throttled even with the right password"),
        }
        // Case is the same account, so it is the same counter.
        assert!(matches!(
            create_or_login(&store, &throttles, "MO", "a-real-password", "t", false),
            Err(LoginError::Throttled(_))
        ));
        // A window, not a ban: once it has passed, the right password works again with no admin.
        throttles.clear_failures("mo");
        assert!(create_or_login(&store, &throttles, "mo", "a-real-password", "t", false).is_ok());
    }

    /// A success clears the counter: a person who mistypes twice and then gets it right does not
    /// carry two failures into the next window.
    #[test]
    fn a_success_clears_the_failure_counter() {
        let (_dir, store) = store("clear");
        add_user(&store, "mo", "a-real-password");
        let throttles = Accounts::new();
        for _ in 0..USER_FAILURES - 1 {
            assert!(create_or_login(&store, &throttles, "mo", "wrong", "t", false).is_err());
        }
        assert!(create_or_login(&store, &throttles, "mo", "a-real-password", "t", false).is_ok());
        // Four more failures are fine again; the earlier ones were forgotten.
        for _ in 0..USER_FAILURES - 1 {
            assert!(matches!(
                create_or_login(&store, &throttles, "mo", "wrong", "t", false),
                Err(LoginError::Credentials)
            ));
        }
    }

    /// 10 attempts / min per IP, counted whether they succeed or not, and it bounds argon2 work.
    #[test]
    fn the_ip_window_bounds_attempts_per_minute() {
        let (_dir, store) = store("ip-window");
        add_user(&store, "mo", "a-real-password");
        let throttles = Accounts::new();
        for _ in 0..IP_ATTEMPTS {
            assert!(throttles.ip_gate("203.0.113.9").is_ok());
        }
        match throttles.ip_gate("203.0.113.9") {
            Err(retry) => assert!(retry > 0 && retry <= IP_WINDOW_SECONDS as u64, "retry {retry}"),
            Ok(()) => panic!("the eleventh attempt in a minute must be refused"),
        }
        // Another address is unaffected: one noisy client must not lock out the owner's phone.
        assert!(throttles.ip_gate("198.51.100.4").is_ok());
        let _ = store.count_users();
    }

    /// First run: with no user, a permitted caller becomes the first account, and the password is
    /// theirs — there is no default, no generated one, and no log line carrying it.
    #[test]
    fn the_first_sign_in_creates_an_account_only_when_permitted() {
        let (dir, db) = store("bootstrap");
        let throttles = Accounts::new();

        assert_eq!(db.count_users(), 0);
        assert!(matches!(
            create_or_login(&db, &throttles, "mo", "a-good-password", "browser", false),
            Err(LoginError::Credentials)
        ));
        assert_eq!(db.count_users(), 0, "a refused bootstrap creates nothing");

        let issued = create_or_login(&db, &throttles, "mo", "a-good-password", "browser", true)
            .expect("permitted bootstrap");
        assert_eq!(db.count_users(), 1);
        assert!(authenticate(&db, &issued.token).is_some());
        // And the second account is never created by signing in.
        assert!(matches!(
            create_or_login(&db, &throttles, "intruder", "a-good-password", "browser", true),
            Err(LoginError::Credentials)
        ));
        assert_eq!(db.count_users(), 1);

        // Too-short passwords are refused before anything is written.
        let (dir2, short) = store("bootstrap-short");
        assert!(matches!(
            create_or_login(&short, &throttles, "mo", "short", "b", true),
            Err(LoginError::BadRequest(_))
        ));
        assert_eq!(short.count_users(), 0);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn usernames_are_unique_case_insensitively() {
        let (dir, store) = store("case");
        add_user(&store, "Mo", "a-real-password");
        assert!(!store.create_user(&random_token(12), "mo", "h", "p"), "`mo` must collide with `Mo`");
        assert!(!store.create_user(&random_token(12), "MO", "h", "p"));
        assert_eq!(store.user_by_username("mO").map(|u| u.username), Some("Mo".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A disabled account cannot sign in, and its answer is the same 401 as a wrong password (the
    /// verify still runs, against the dummy hash, so the timing is the same too).
    #[test]
    fn a_disabled_user_is_refused_indistinguishably() {
        let (dir, store) = store("disabled");
        let user = add_user(&store, "mo", "a-real-password");
        {
            let conn = rusqlite::Connection::open(dir.join("bridge.db")).unwrap();
            conn.execute("UPDATE users SET disabled_at = ?2 WHERE id = ?1", rusqlite::params![user, now()])
                .unwrap();
        }
        let throttles = Accounts::new();
        assert!(matches!(
            create_or_login(&store, &throttles, "mo", "a-real-password", "t", false),
            Err(LoginError::Credentials)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The upgrade path: a database written by the old schema (no `user_version`, no accounts
    /// tables) opens in place, keeps its devices, gains the two tables, and its existing device
    /// shows up in the device list — the thing "a paired device appears in the list" rests on.
    #[test]
    fn an_old_state_directory_upgrades_in_place() {
        let dir = scratch("upgrade");
        let path = dir.join("bridge.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE devices (
                     device_id TEXT PRIMARY KEY, name TEXT NOT NULL, platform TEXT NOT NULL,
                     public_key TEXT NOT NULL, refresh_hash TEXT NOT NULL,
                     created_at REAL NOT NULL, last_seen_at REAL,
                     revoked INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO devices VALUES ('dev-old','iPhone','ios','k','h',1.0,2.0,0);",
            )
            .unwrap();
            let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
            assert_eq!(version, 0, "a pre-accounts database carries no version");
        }

        let store = Store::open(&path).expect("the old state dir opens");
        let version: i32 = {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap()
        };
        assert_eq!(version, crate::store::SCHEMA_VERSION);
        assert_eq!(store.count_users(), 0);
        assert_eq!(store.count_active(), 1, "the paired device survived the upgrade");

        let sessions = store.list_sessions();
        assert_eq!(sessions.len(), 1, "the existing device has a session row: {sessions:?}");
        assert_eq!(sessions[0].id, "dev-old");
        assert!(sessions[0].paired, "it is a paired device, not a password login");
        assert!(sessions[0].revoked_at.is_none());
        // Its credential stays where it was: the synthetic hash authenticates nothing.
        assert!(authenticate(&store, "dev-old").is_none());
        assert!(store.session_by_token_hash("legacy:dev-old").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Both paths mint the same row, so both are listed and both are revocable through one route.
    #[test]
    fn a_paired_device_and_a_password_login_share_one_list() {
        let (dir, store) = store("both-paths");
        add_user(&store, "mo", "a-real-password");
        store.add_device("dev-code", "Pixel", "android", &"k".repeat(40), "refresh-hash");
        record_paired_session(&store, "dev-code", "Pixel", "android", "the-refresh-token");
        let issued = issue(&store, Some(store.sole_user_id().as_deref().unwrap()), "Firefox");

        let sessions = store.list_sessions();
        assert_eq!(sessions.len(), 2, "{sessions:?}");
        let paired = sessions.iter().find(|s| s.id == "dev-code").expect("paired row");
        assert!(paired.paired);
        assert_eq!(paired.username.as_deref(), Some("mo"), "attributed to the only user");
        let password = sessions.iter().find(|s| s.id == issued.session_id).expect("login row");
        assert!(!password.paired);

        // Revoking the paired one revokes the device row it stands for.
        assert!(store.revoke_session("dev-code", now()));
        assert!(store.revoke("dev-code"));
        assert!(!store.device_active("dev-code"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The label a browser sends is what the device list shows, and an empty one does not produce an
    /// empty row.
    #[test]
    fn a_session_label_is_recorded_and_never_empty() {
        let (dir, store) = store("label");
        let issued = issue(&store, None, "   ");
        let row = store.session_by_id(&issued.session_id).expect("row");
        assert_eq!(row.label, "sign-in");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
