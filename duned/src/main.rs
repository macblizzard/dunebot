//! duned — the Dunebot host service.
//!
//! Owns account sign-in, the device registry, short-lived credentials and (later) the WS relay in
//! front of the engine. Pairing was removed; `/v1/pair/*` answers 410. It holds **no agent logic**: the engine is a separate process behind a token, and
//! bots/sessions/transcripts never live here.
//!
//! Binding rules:
//!   * loopback only — plaintext, no TLS, no public listener (Tailscale Serve does exposure);
//!   * port defaults to 8788, deliberately not the production bridge's 8787, so both can run on one
//!     host without touching each other;
//!   * the browser channel has its own loopback listener (8788's port 8790, `DUNED_BROWSER_PORT`).
//!     Those three routes carry no device credential, so they must never be reachable through
//!     `tailscale serve`: the extension and the sign-in skill both run on this host.

mod attachment_refs;
mod accounts;
mod attachments;
mod audit;
mod auth;
mod auto_continue;
mod bot_admin;
mod bot_attachments;
mod bot_avatar;
mod bot_docs;
mod bot_message;
mod bot_mcp;
mod bot_sessions;
mod bot_browser;
mod bot_skills;
mod bots_index;
mod categories;
mod browser;
mod bridge_routes;
mod cards;
mod blocks_check;
mod backup;
mod client_logs;
mod cdp;
mod cli;
mod conversation;
mod credentials;
mod desktop;
mod desktop_report;
mod desktop_sidecar;
mod secrets;
mod search;
mod transfers;
mod gateway_guard;
mod office;
mod genui;
mod harness;
mod harness_turn;
mod history;
mod host_env;
mod integrations;
mod integration_keys;
mod instructions;
mod local_computers;
mod local_token;
mod display;
mod display_container;
mod display_host;
mod rfb;
mod engine_auth;
mod engine_client;
mod engine_probe;
mod files;
mod messages;
mod model_catalogue;
mod model_settings;
mod usage;
mod pairing;
mod parity_gaps;
mod preflight;
mod qr;
mod previews;
mod providers;
mod push;
mod relay;
mod routines;
mod routines_host;
mod routines_schedule;
mod reactions;
mod rooms;
mod rooms_host;
mod routes;
mod setup;
mod skills;
mod skills_dialect;
mod store;
mod update;
mod vault;
mod voice;
mod web;
mod workspace;

use axum::routing::{delete, get, post, put};
use axum::Router;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

/// How long a pairing code stays good. Thirty seconds is right for the QR path, where the app
/// opens the URL immediately; a person reading a code off one screen and typing it into another
/// needs longer, so `DUNED_PAIR_TTL` overrides it. The value is seconds and is clamped to a day.
const TICKET_TTL_SECONDS: f64 = 30.0;
const ACCESS_TTL_SECONDS: f64 = 300.0;

fn ticket_ttl_seconds() -> f64 {
    std::env::var("DUNED_PAIR_TTL")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .map(|v| v.min(86_400.0))
        .unwrap_or(TICKET_TTL_SECONDS)
}

/// The service's state directory — one resolution for boot, `pair` and `status`.
///
/// `DUNED_HOME` is what this binary's own help documents and what an operator types at a shell;
/// `DUNE_HOME` is what the systemd unit and a full install set, and what the service has always
/// read. Both are accepted, `DUNED_HOME` first. The bug this replaces: the CLI read only one of
/// them, so `status` reported a token in a directory the service never wrote and the device count
/// answered 401.
pub fn state_home() -> PathBuf {
    for key in ["DUNED_HOME", "DUNE_HOME"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.trim();
            if !value.is_empty() {
                return PathBuf::from(value);
            }
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".dune")
}

/// How [`state_home`] decided, in the words `status` and the first-run line print. A path alone is
/// not enough to debug the failure this exists for: two directories, one token, and no way to tell
/// from the output which one was read.
pub fn state_home_source() -> String {
    for key in ["DUNED_HOME", "DUNE_HOME"] {
        if let Ok(value) = std::env::var(key) {
            let value = value.trim();
            if !value.is_empty() {
                return format!("{key}={value}");
            }
        }
    }
    format!("no DUNED_HOME or DUNE_HOME set, so $HOME/.dune")
}

/// The engine's home (profiles, memories, skills): the directory the engine itself uses.
///
/// Resolution order, each candidate accepted only when it really holds `profiles/`:
///   1. beside this service's state (`$DUNE_HOME/engine`) — a dev checkout beside `var/duned`;
///   2. the development sibling (`var/dune/engine`);
///   3. `~/.hermes` — where a normal Hermes install lives.
///
/// The old order returned the first *existing* directory without checking it was an engine home,
/// so a user who never set `DUNED_ENGINE_HOME` could be served from an empty folder and only
/// notice when their bots had no history. Resolving to the wrong home is exactly how a host ends
/// up with two fleets, so nothing is guessed: a candidate without `profiles/` is not a home.
fn default_engine_home(home: &std::path::Path) -> PathBuf {
    let mut candidates: Vec<PathBuf> = vec![home.join("engine")];
    if let Some(parent) = home.parent() {
        candidates.push(parent.join("dune").join("engine"));
    }
    if let Some(user_home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.push(user_home.join(".hermes"));
    }
    for candidate in &candidates {
        if candidate.join("profiles").is_dir() {
            return candidate.clone();
        }
    }
    // Nothing usable: say so loudly rather than serving an empty home. The caller keeps the
    // path (so `--gateway-check` and the status screen still answer), but the operator is told
    // what to do instead of silently getting bots with no profiles.
    eprintln!(
        "duned: no Hermes engine home found — looked for profiles/ in {}. \
         Set DUNED_ENGINE_HOME to the directory the engine uses (the one containing profiles/).",
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    home.join("engine")
}

/// Where the engine writes its per-boot token. Prefers a token beside this service's state, then the
/// sibling engine home used in development (`var/duned` next to `var/dune`).
pub(crate) fn default_engine_token_file(home: &std::path::Path) -> PathBuf {
    let beside = home.join("engine.token");
    if beside.exists() {
        return beside;
    }
    let sibling = home.parent().map(|p| p.join("dune").join("engine.token"));
    if let Some(sib) = sibling {
        if sib.exists() {
            return sib;
        }
    }
    beside
}

/// One place for the version: Cargo.toml. `--version` prints it, the boot banner repeats it, and the
/// packages do not carry it (see docs/RELEASE.md).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Arguments first, world second. `--help` and `--version` must work on a box where the service is
    // not running, the state dir is unreadable and no engine was ever installed — so nothing below
    // this match has happened yet: no directory created, no token minted, no skills installed, no
    // engine probed, no listener bound. A help flag that boots the daemon is a bug, not a style
    // question: it printed a boot banner, held the port and read as a hang.
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match cli::parse(&args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("duned: {message}\n");
            eprint!("{}", cli::usage());
            std::process::exit(2);
        }
    };

    match command {
        cli::Command::Help(topic) => {
            print!("{}", cli::usage_for(topic));
            return Ok(());
        }
        cli::Command::Version => {
            println!("duned {VERSION}");
            return Ok(());
        }
        // Both subcommands talk to the *running* service over loopback and never boot one. They
        // resolve the same port, token path and engine home boot does, and create nothing.
        cli::Command::Pair { json, host } => {
            let (home, engine_home) = cli::resolve_paths();
            let target = cli::target(home, engine_home);
            std::process::exit(cli::run_pair(&target, json, host).await);
        }
        cli::Command::Status { json } => {
            let (home, engine_home) = cli::resolve_paths();
            let target = cli::target(home, engine_home);
            std::process::exit(cli::run_status(&target, json).await);
        }
        // One request, one exit code, no state, no token: this is the container HEALTHCHECK, and it
        // must never boot (a probe that starts a second daemon would fight the first for the port).
        cli::Command::Healthcheck => {
            std::process::exit(cli::run_healthcheck().await);
        }
        // The harness gateway runs in the foreground and exits: it binds an ephemeral loopback port for
        // its own MCP server and never the service's, so it cannot collide with a running `duned`.
        cli::Command::Harness(command) => {
            // The engine home matters here too: a stored `@image:`/`@file:` reference is resolved
            // into the bot's own profile folders, which live there.
            let (home, engine_home) = cli::resolve_paths();
            std::process::exit(harness::run_cli(&home, &engine_home, command).await);
        }
        // Accounts: create/reset/list on the state database directly, so it works whether or not the
        // daemon is running — the daemon reads the same `bridge.db` and sees a new user on the next
        // request. Nothing is hashed with an argument: the password comes from stdin or a prompt.
        cli::Command::User(command) => {
            let home = state_home();
            std::process::exit(accounts::run_user(&home, &command));
        }
        // The harness login: one provider credential per driver, written where the CLI reads it and
        // read by every bot on this host. The key comes from stdin, never from an argument.
        cli::Command::Auth(command) => {
            let home = state_home();
            std::process::exit(harness::credentials::run_auth(&home, &command).await);
        }
        cli::Command::Serve | cli::Command::GatewayCheck => {}
    }

    let home = state_home();
    let home_source = state_home_source();

    // Registered before anything binds or writes. `signal()` installs the handler when it is called,
    // not when the returned stream is polled, so this closes the window between "the listener is up"
    // and "the shutdown future was first polled" — in that window a SIGTERM used to take its default
    // action. In the container image this binary is PID 1, where the default action for SIGTERM is to
    // be *ignored*: `docker stop` would wait out its ten seconds and SIGKILL.
    let stop = Stop::install();

    // The engine's home decides three things this process must get right before it serves: the
    // `.env` it reads, whether a cron ticker is already running for it, and — further down — which
    // profiles' skills it installs. Resolve it once, first, so an early exit (`--gateway-check`)
    // answers about the same home a real boot would use. Resolution stats, it never creates.
    let engine_home = std::env::var("DUNED_ENGINE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_engine_home(&home));

    // `--gateway-check` is what a launcher calls before `hermes gateway run --force`: exit 0 when
    // no other gateway owns this home, 75 (EX_TEMPFAIL) when one does. It never spawns or kills.
    if matches!(command, cli::Command::GatewayCheck) {
        let decision = gateway_guard::check(&engine_home, true);
        eprintln!(
            "gateway-check: {} for {}",
            decision.as_str(),
            engine_home.display()
        );
        std::process::exit(if decision.refused() { 75 } else { 0 });
    }

    let port: u16 = std::env::var("DUNED_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(8788);
    // The browser channel's own listener. Separate because the routes below carry no credential and
    // the main port is what `tailscale serve` publishes.
    let browser_port: u16 = std::env::var("DUNED_BROWSER_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8790);
    if browser_port == port {
        eprintln!(
            "duned refuses DUNED_BROWSER_PORT={browser_port}: the browser channel must not share \
             the published port. Pick another loopback port."
        );
        std::process::exit(1);
    }
    let bind = std::env::var("DUNED_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
    // Loopback-only is the boundary on a host: exposure is `tailscale serve`'s job, never this
    // listener's. A container cannot honour that literally — Docker publishes a port by forwarding to
    // the container's own interface, so the listener has to be on 0.0.0.0 *inside the namespace* —
    // so the exception is named, explicit and printed. The boundary then lives where the operator put
    // it: the published port's bind address (`-p 127.0.0.1:8788:8788` keeps it on host loopback).
    let loopback = matches!(bind.as_str(), "127.0.0.1" | "::1" | "localhost");
    let container_bind = std::env::var("DUNED_ALLOW_NON_LOOPBACK")
        .map(|value| matches!(value.trim(), "1" | "true" | "yes"))
        .unwrap_or(false);
    // `DUNED_TRUST_PROXY=tailscale` is the *second*, narrower permission to bind non-loopback: the
    // process sits behind the `tailscale serve` sidecar on a compose network with no published port,
    // so 0.0.0.0 inside the container namespace is reachable from the sidecar and from nothing else.
    // Setting the same flag is also what makes the forwarded client address trusted (routes::client_key).
    let trust_proxy = routes::ProxyTrust::from_env();
    if !loopback && !container_bind && !trust_proxy.is_tailnet() {
        eprintln!("duned refuses to bind {bind}: loopback only. Expose it with `tailscale serve`.");
        std::process::exit(1);
    }
    if !loopback {
        if trust_proxy.is_tailnet() {
            // One line, because this is the whole security story of the tailnet profile.
            eprintln!(
                "duned: host reachable only on the tailnet — {bind}:{port} is served by the tailscale \
                 sidecar (DUNED_TRUST_PROXY=tailscale); no host port is published"
            );
        } else {
            eprintln!(
                "duned: binding {bind} because DUNED_ALLOW_NON_LOOPBACK is set — meant for a container, \
                 where the published port is the boundary. Do not set it on a host."
            );
        }
    }

    // Pre-flight, before the first byte is written: the bind that used to fail *after* creating a
    // state directory, minting a token and installing skills is the cheap question, so it is asked
    // first. A refusal here leaves the filesystem exactly as it found it, including a state dir that
    // would have been stranded by the failed bind.
    let ports = preflight::Ports { bind: bind.clone(), port, browser_port };
    if let Err(refusal) = preflight::check(&home, &ports, &home_source) {
        eprintln!("{refusal}");
        std::process::exit(1);
    }

    // Say what is about to happen, and where, before it happens: one line, not a prompt.
    if !home.is_dir() {
        eprintln!(
            "duned: first run — creating state directory {} ({home_source}); local.token, \
             bridge.salt and bridge.db will live there. Set DUNED_HOME to use another directory.",
            home.display()
        );
    }

    std::fs::create_dir_all(&home)?;

    // Before anything is bound, probed or served: did the *previous* boot leave an update
    // unfinished? A `pending` record and this exact version means this is the new build coming
    // back up (attempt 1 serves, attempt 2 is rolled back); the previous build booting instead
    // settles the record. See update.rs — the whole rollback is file operations, no network.
    let self_bin = std::env::current_exe().ok();
    match self_bin.as_deref() {
        Some(bin) => match update::on_boot(&home, bin, VERSION) {
            update::Boot::Nothing => {}
            update::Boot::Attempt(attempt) => eprintln!(
                "self-update: {VERSION} is attempt {attempt} of {} — one more restart onto this \
                 build restores the previous one",
                update::MAX_ATTEMPTS
            ),
            update::Boot::RolledBack { target, to } => {
                eprintln!(
                    "self-update: {target} did not stay up; {to} is back in {} — exiting so the \
                     service starts it",
                    bin.display()
                );
                // `Restart=always` starts the build that was just restored.
                std::process::exit(0);
            }
            update::Boot::RollbackStuck(why) => eprintln!(
                "self-update: a rollback was due but could not be done ({why}); this build stays \
                 on trial"
            ),
        },
        // No `current_exe` is a sandbox oddity; nothing to decide about a binary we cannot name.
        None => {}
    }

    // Named once at boot, so "integrations are not configured" always has the file it looked for
    // next to it in the log.
    host_env::log_choice_once(&host_env::select_from_process(&engine_home));
    // Detection only: this service does not own a gateway process, but a duplicate cron ticker is
    // exactly the failure a `--force` launch causes, and boot is where it can still be reported
    // before anything fires twice.
    gateway_guard::check(&engine_home, gateway_guard::spawn_requested());

    // The engine's socket, the file a token would come from, and — the new question — whether the
    // engine wants one at all. Resolved once here: boot, the relay and the display hub must all
    // agree, and the probe should be asked once, not once per connection.
    let engine_ws = std::env::var("DUNED_ENGINE_WS")
        .unwrap_or_else(|_| "ws://127.0.0.1:9121/api/ws".to_string());
    let engine_token_file = std::env::var("DUNED_ENGINE_TOKEN_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_engine_token_file(&home));
    // Stock Dune answers `auth_required: false` on `/api/health` while its loopback `/api/ws`
    // still demands the per-boot token, so the probe asks the socket itself: one tokenless upgrade,
    // accepted or refused. A probe that cannot answer (engine down) is *not* permission to drop the
    // credential. Asked once at boot; nothing on a request path dials it.
    let engine_auth = engine_auth::probe(&engine_ws).await;
    // The bot's computer: run here, or over the desktop socket. Both are this process's decision,
    // made once. A host that runs its own bots has no engine to announce at boot.
    let display_backend = display_host::choose(display_host::engine_listening(&engine_ws));
    eprintln!("{}", display_host::boot_line(display_backend, &engine_ws));

    let salt = auth::load_or_create_salt(&home.join("bridge.salt"))?;
    // The bearer the bundled skill scripts send. Created here, once per boot: deleting the file and
    // restarting is the one way to invalidate it, and it is never printed. A deployment whose bots
    // run as another account opts into group/user read access with `DUNED_LOCAL_TOKEN_GROUP` /
    // `..._USER`; anything unset or malformed stays 0600 and is reported below.
    let local_token_path = local_token::token_path(&home);
    let local_token_access = local_token::AccessPlan::from_env();
    let local_token = Arc::new(local_token::LocalToken::load_or_create_with(
        &local_token_path,
        &local_token_access,
    )?);
    let store = store::Store::open(&home.join("bridge.db"))?;
    // First run, one line, and nothing created: an account exists only because a person made one.
    // Never a generated password, never a default user — a distroless image has no shell to read a
    // password out of a log with, and a log is not a key store (`docs/ACCOUNTS.md`). Pairing is gone,
    // so this command is the whole of "let me in": the sign-in page says the same sentence.
    if store.count_users() == 0 {
        eprintln!(
            "accounts: no user yet — open /setup in a browser on this host (it creates the owner \
             and records how the host is reached), or run `duned user add <name>` for a headless host"
        );
    }

    let state = Arc::new(routes::AppState {
        store,
        pairing: pairing::Pairing::new(routes::PAIRING_CODE_TTL_SECONDS),
        accounts: accounts::Accounts::new(),
        // One `Accounts` per process: the two sign-in windows are rates, not facts worth a table.
        tickets: auth::Tickets::new(ticket_ttl_seconds(), ACCESS_TTL_SECONDS),
        limiter: auth::RateLimiter::new(30, 60.0),
        salt,
        public_host: std::env::var("DUNED_PUBLIC_HOST").unwrap_or_else(|_| "localhost".to_string()),
        engine_ws: engine_ws.clone(),
        engine_token_file: engine_token_file.clone(),
        engine_auth: engine_auth.clone(),
        engine_probe: Default::default(),
        engine_home: engine_home.clone(),
        relay_sockets: relay::Registry::default(),
        // Reactions live beside `bridge.db` in one JSON document; the relay above is what carries
        // a change to the other device's open socket.
        reactions: reactions::Registry::in_dir(home.clone()),
        local_computers: local_computers::Registry::default(),
        // Browser fill targets: the sign-in extension's socket registry (see browser.rs).
        browsers: browser::Registry::default(),
        // The token file is `None` when the engine said it needs none: the display socket is then
        // dialled bare, exactly like every other engine connection.
        display: display::DisplayHub::spawn(
            engine_ws,
            if engine_auth.send_token() { Some(engine_token_file) } else { None },
        ),
        display_backend,
        // The bot's desktop sidecar, if this host runs one (`desktop_sidecar.rs`). Resolved once at
        // boot: a host with no `DUNED_DESKTOP_URL` answers every `/v1/bots/{bot}/desktop/*` route
        // with a 503 that names the variable — the standalone container, unchanged — and a host that
        // sets the URL but no token is told which of the two is missing before it serves anything.
        desktop: match desktop_sidecar::Sidecar::from_env() {
            Ok(Some(sidecar)) => {
                eprintln!("desktop: sidecar at {}", sidecar.base);
                Some(sidecar)
            }
            Ok(None) => None,
            Err(err) => {
                eprintln!("desktop: {err}");
                None
            }
        },
        attachments_dir: home.join("attachments"),
        home: home.clone(),
        local_token: Arc::clone(&local_token),
        // One bounded JSON-lines file beside `bridge.db`: who did what, how long, how many bytes.
        // No field can carry a prompt, a response or a credential (see audit.rs).
        // The host's own routines: the scheduler and these routes read this one store.
        routines_host: crate::routines_host::RoutineStore::in_dir(&home),
        audit: Arc::new(audit::AuditLog::in_dir(&home)),
    });

    // The owner's groups of bots lived in the service's documents before `categories.json`; move
    // them once, so an upgrade keeps the grouping instead of showing every bot as Uncategorized.
    categories::migrate_legacy(&state.home, &state.store);

    // The instructions that make a capability real: a bot that cannot see how to reach the Mac will
    // try SSH and fail, so every bot needs those files before it can ask. This is the bridge's
    // `agent_skills.install()` at the point the bridge calls it — boot — and, like there, best
    // effort: a Hermes home this process cannot write must not stop it serving, and the next start
    // simply tries again.
    skills::install(
        &state.engine_home,
        &home,
        skills::host_os(),
        &skills::Endpoints::from_env(&bind, port, browser_port, local_token_path.clone()),
    );
    eprintln!("local token: {local_token}");
    if let Some(warning) = local_token.warning() {
        eprintln!("local token access: {warning}");
    }

    // Banners for replies that arrive while no app is open. See push.rs for why the watcher, not
    // the WS relay, is the hook: the relay only exists while a device is connected.
    push::spawn_watcher(Arc::clone(&state));

    // The host's own routine scheduler (`routines_host.rs`): started with the listeners, so a
    // window missed while the host was off is due the moment serving begins, and cancelled with
    // the shutdown future below.
    let routines_shutdown = Arc::new(tokio::sync::Notify::new());
    routines_host::spawn(Arc::clone(&state), Arc::clone(&routines_shutdown));

    // The browser channel lives on the second listener, not this router: `tailscale serve` publishes
    // this port, and `/v1/browser/*` needs no device credential (the extension and the on-host sign-in
    // skill hold none). Loopback-only is the whole boundary for those three routes.
    let browser_app = Router::new()
        .route("/v1/browser/act", post(browser::act))
        .route("/v1/browser/targets", get(browser::targets))
        .route("/v1/browser/ws", get(browser::channel))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            audit::log_http,
        ))
        .with_state(Arc::clone(&state));

    let app = Router::new()
        .route("/v1/health", get(routes::health))
        .route("/v1/pair/start", post(routes::pairing_removed))
        .route("/v1/pair/host", get(routes::pairing_removed))
        .route("/v1/pair/claim", post(routes::pairing_removed))
        .route("/v1/token", post(routes::token))
        .route("/v1/devices", get(routes::devices))
        .route("/v1/devices/{device_id}", delete(routes::revoke))
        // Accounts: username + password. This is the only way in — pairing is gone (`/v1/pair/*`
        // answers 410). Same prefix, same gate (`accounts::authenticate` inside `require_device`).
        // same `{"detail": …}` error shape as every route above.
        .route("/v1/account/login", post(accounts::login))
        .route("/v1/account/logout", post(accounts::logout))
        .route("/v1/account/session", get(accounts::session_info))
        .route("/v1/account/sessions", get(accounts::list_sessions))
        .route(
            "/v1/account/sessions/{session_id}",
            delete(accounts::revoke_session),
        )
        // Forget a session that is already revoked: the same second step the device list needs,
        // for a signed-in phone, which holds a session id and no `devices` row.
        .route(
            "/v1/account/sessions/{session_id}/revoked",
            delete(accounts::purge_session),
        )
        .route(
            "/v1/devices/{device_id}/revoked",
            // Delete a row that is already revoked: an active device answers 409, unknown 404.
            delete(routes::delete_revoked_device),
        )
        .route("/v1/ws", get(routes::ws_upgrade))
        // The owner's groups of bots: created, renamed, arranged and deleted here, in one file
        // beside `bridge.db` (`categories.rs`). A bot's own group is the `category` field of the
        // bot, written by `PATCH /v1/bots/{bot}` and reported by `GET /v1/bots`.
        //
        // A host with an engine keeps its categories on the engine's socket (`bots.categories`)
        // and every one of these answers `501 engine_only`, which is how the apps know to fall
        // back — the precedence is `Sources/DuneAppKit/BotCategoryRoutes.swift`.
        .route(
            "/v1/categories",
            get(categories::list)
                .post(categories::create_route)
                .patch(categories::patch_route),
        )
        .route("/v1/categories/{name}", delete(categories::delete_route))
        // The pre-file contract, still spoken: an app older than the name-keyed route, and the
        // route the apps fall back to when a host answers `engine_only`. A view of the same file
        // (`categories.rs`), keyed by name instead of by a host-local id.
        .route(
            "/v1/bot-categories",
            get(categories::legacy_get).post(categories::legacy_post),
        )
        .route(
            "/v1/bot-categories/order",
            axum::routing::put(categories::legacy_order),
        )
        .route(
            "/v1/bot-categories/{id}",
            axum::routing::patch(categories::legacy_patch)
                .delete(categories::legacy_delete),
        )
        .route(
            "/v1/bots/{profile}/category",
            axum::routing::put(categories::legacy_put_bot_category),
        )
        // --- bridge-owned collections the apps read on connect ---
        .route("/v1/bot-defaults", get(bridge_routes::get_defaults))
        .route(
            "/v1/bot-defaults/soul",
            axum::routing::put(bridge_routes::put_defaults_soul),
        )
        .route("/v1/bot-icons", get(bridge_routes::get_icons))
        .route(
            "/v1/bot-icons/{bot}",
            axum::routing::put(bridge_routes::put_icon),
        )
        .route("/v1/bots/disabled", get(bridge_routes::get_disabled))
        // The host's own roster: bots that carry a harness binding, with the harness, model,
        // persona, last line and unread count read from this daemon's store. A host with no engine
        // has no `profiles.list` to ask; this is the list the apps get instead, and they merge it
        // with the engine's when both answer. See bots_index.rs.
        //
        // `POST` is the other half: such a host could list bots but never make one, so its list
        // stayed empty forever. Creating is the host's own write too (`bot_admin::create`) — one
        // binding and one home per bot, exactly what the roster and the turn pipeline read.
        .route(
            "/v1/bots",
            get(bots_index::list_bots).post(bot_admin::create_route),
        )
        // One bot's settings, and the two ways to change it. `disabled` is a static sibling and the
        // router prefers it over `{profile}`, so this never shadows it.
        .route(
            "/v1/bots/{profile}",
            get(bot_admin::read_route)
                .patch(bot_admin::edit_route)
                .delete(bot_admin::delete_route),
        )
        .route(
            "/v1/bots/{profile}/attachments",
            // Raw bytes in, a `@image:`/`@file:` reference out — the shape a harness prompt parses
            // and the folders `harness::images` resolves into. Engine bots use the socket's attach
            // instead; this route answers 404 for them. See bot_attachments.rs.
            post(bot_attachments::upload)
                .layer(axum::extract::DefaultBodyLimit::max(routes::MAX_ATTACHMENT_BYTES + 1024)),
        )
        // What a bot remembers: `memories/MEMORY.md` and `memories/USER.md`, read whole and written
        // whole. The name in the path is an allow-list of exactly those two files (never a path), a
        // save is refused over the runtime's own character budget, and the write is temp+rename so a
        // turn that reads the file mid-save never sees half of one. See bot_docs.rs.
        .route("/v1/bots/{profile}/memory", get(bot_docs::memory_get))
        .route(
            "/v1/bots/{profile}/memory/{name}",
            get(bot_docs::memory_get_one).put(bot_docs::memory_put).layer(
                // A memory's own 256 KiB cap answers 413 with a sentence; the framework ceiling sits
                // above it so a body that is merely too large still reads as that sentence instead of
                // an empty rejection.
                axum::extract::DefaultBodyLimit::max(bot_docs::MAX_DOCUMENT_BYTES * 4),
            ),
        )

        .route(
            "/v1/bots/{profile}/messages",
            // The turn pipeline: a user message becomes an ACP turn when the bot carries a harness
            // binding, and is proxied to the engine when it does not. See harness_turn.rs.
            post(harness_turn::post_message).get(harness_turn::get_messages),
        )
        .route(
            "/v1/bots/{profile}/messages/{turn_id}/cancel",
            post(harness_turn::cancel_turn),
        )
        .route(
            "/v1/bots/{profile}/stop",
            // Addressed to the bot, never to a turn id: Stop ends whatever this bot is running, so
            // an app with a stale or absent turn id cannot turn the button into a no-op. 200 with
            // `stopped:false` when nothing runs — never a 404. See harness_turn.rs.
            post(harness_turn::stop_turn),
        )
        .route(
            "/v1/bots/{profile}/messages/{turn_id}/steer",
            // A correction delivered into the *running* turn: a `user` row at the point it was sent,
            // and a second `session/prompt` on the live session. 501 when the driver cannot be steered
            // (ACP has no steering notification), never a silent drop. See harness_turn.rs.
            post(harness_turn::steer_turn),
        )
        .route(
            "/v1/bots/{profile}/messages/{turn_id}/answer",
            // The owner's answer to a `server_request` the turn asked (`ask_owner`, or a bridged
            // ACP permission): the JSON-RPC response the apps already send the engine.
            post(harness_turn::answer_request),
        )
        .route("/v1/bots/{profile}/events", get(harness_turn::events))
        .route("/v1/bots/{profile}/turn", get(harness_turn::turn_status))
        // The bot's **desktop sidecar**: a real X session (Xvfb + openbox + Chromium) in its own
        // container, read through the accessibility tree rather than through pixels. Every route is a
        // byte-for-byte proxy of the sidecar's own (see desktop_sidecar.rs); on a host with no
        // `DUNED_DESKTOP_URL` they all answer `503 desktop_unavailable` naming that variable, which
        // is what the standalone container does — the existing display path is untouched.
        // What desktop this host has, and the installer's own flags to change it. Read by
        // the apps' Settings -> Desktop section; see `desktop_report.rs`.
        .route("/v1/desktop", get(desktop_report::report))
        .route("/v1/bots/{profile}/desktop/health", get(desktop_sidecar::health))
        .route("/v1/bots/{profile}/desktop/apps", get(desktop_sidecar::apps))
        .route("/v1/bots/{profile}/desktop/snapshot", get(desktop_sidecar::snapshot))
        .route("/v1/bots/{profile}/desktop/screenshot", get(desktop_sidecar::screenshot))
        .route("/v1/bots/{profile}/desktop/act", post(desktop_sidecar::act))
        // What a bot has spent: this conversation's total and the bot's, from the rows the two turn
        // pipelines write when a turn ends. The frame that ends a turn carries the same numbers, so
        // an open composer needs no read; this is the durable answer for a second device, a relaunch
        // and a page opened after the fact. See usage.rs.
        .route("/v1/bots/{profile}/usage", get(usage::bot_usage))
        // The host total, and each bot's part of it — `GET /v1/usage`, not `…/bots/usage`, so it
        // cannot be shadowed by the roster's `{profile}`.
        .route("/v1/usage", get(usage::host_usage))
        // The catalogue the model sheet draws: what this host's driver can actually run, and which
        // entry is the bot's pin. `?bot=` fills `current`; `?driver=` asks about another harness.
        // One route plus the per-driver sibling, both read from the driver's own cache/config with a
        // built-in stub when it has told us nothing. See model_catalogue.rs.
        .route("/v1/models", get(model_catalogue::models_route))
        .route(
            "/v1/harness/{driver}/models",
            get(model_catalogue::driver_models_route),
        )
        // Open the bot's harness before the owner types: no prompt, no turn, just the child and its
        // ACP session parked in the warm pool. Idempotent, and refused (409) while a turn runs — the
        // apps call this when a conversation is opened or the app comes back, and never wait on it.
        // See docs/HARNESS.md.
        .route("/v1/bots/{profile}/prewarm", post(harness_turn::prewarm_bot))
        // The host's harness login: **one credential per driver**, set from any app and read by every
        // bot on this host. No bot id in any path; the value arrives in a body, is written 0600, and
        // is answered only as a mask. See harness/credentials.rs and docs/HARNESS.md.
        .route("/v1/harness/providers", get(harness::credentials::list_route))
        // What each harness is and what version it says it is, against the pin this image was built
        // with — one row per driver, no secrets. `POST …/update` installs the newest npm release into
        // the volume (`/data/harness/bin`, ahead of the image's copy on `PATH`) and answers a job id;
        // `GET …/update/{job}` polls it, so a dropped connection does not lose a long install. See
        // harness/update.rs.
        .route("/v1/harness", get(harness::update::list_route))
        .route(
            "/v1/harness/{driver}/update",
            post(harness::update::start_route),
        )
        .route(
            "/v1/harness/{driver}/update/{job}",
            get(harness::update::job_route),
        )
        .route(
            "/v1/harness/{driver}/credentials",
            post(harness::credentials::set_route).delete(harness::credentials::delete_all_route),
        )
        .route(
            "/v1/harness/{driver}/credentials/{provider}",
            delete(harness::credentials::delete_route),
        )
        // The conversation's own verbs. Dunebot is one endless conversation per bot, so these are the
        // app's session capabilities: start fresh, rename/hide, archive and list the archive, compact.
        // History is archived into `harness_messages`, never deleted. See docs/CONVERSATIONS.md.
        .route(
            "/v1/bots/{profile}/conversation/reset",
            post(conversation::reset),
        )
        .route(
            "/v1/bots/{profile}/conversation/archive",
            post(conversation::archive),
        )
        .route(
            "/v1/bots/{profile}/conversation/archived",
            get(conversation::archived),
        )
        .route(
            "/v1/bots/{profile}/conversation/compress",
            post(conversation::compress),
        )
        .route(
            "/v1/bots/{profile}/conversation",
            axum::routing::patch(conversation::patch),
        )
        // A bot's persona and named documents — the panel the apps' skills screen edits. The persona is
        // `binding.json`'s own field (so the next turn reads it); a document is one 0600 file under the
        // bot's harness home. See instructions.rs.
        .route(
            "/v1/bots/{profile}/instructions",
            get(instructions::list).put(instructions::put_persona),
        )
        .route(
            "/v1/bots/{profile}/instructions/{name}",
            get(instructions::get_one).put(instructions::put_one),
        )
        // The skills this bot's harness actually loads — `bots/{bot}/harness/.claude/skills/*`.
        // A read-only projection of the directory... except for two verbs that are the directory's
        // own: `PATCH` renames a skill's marker file off (`SKILL.md.disabled`, the name the harness
        // does not load), and `POST` writes a new `SKILL.md`. See bot_skills.rs.
        .route(
            "/v1/bots/{profile}/skills",
            get(bot_skills::list).post(bot_skills::create),
        )
        .route(
            "/v1/bots/{profile}/skills/{name}",
            axum::routing::patch(bot_skills::set_enabled),
        )
        // The MCP servers this bot's sessions are given, and the switch that takes one out of them.
        // The record is the host's own file (`bots/{bot}/harness/mcp-servers.json`) — see bot_mcp.rs —
        // and `harness::mod` reads it, so "off" here is off in the next session. `POST` adds one
        // (env/header values go in and never come back) and `DELETE` removes it entirely.
        .route(
            "/v1/bots/{profile}/mcp-servers",
            get(bot_mcp::list).post(bot_mcp::create),
        )
        .route(
            "/v1/bots/{profile}/mcp-servers/{name}",
            axum::routing::patch(bot_mcp::set_enabled).delete(bot_mcp::delete),
        )
        .route(
            "/v1/bots/{profile}/session",
            // The shared pointer two paired devices agree on. An unknown bot answers 200/null,
            // never 404: "no conversation yet" is a normal answer.
            get(bot_sessions::get_session).put(bot_sessions::put_session),
        )
        .route(
            "/v1/bots/{profile}/message",
            // Loopback-only operator command (no device ticket, like /v1/pair/start): deliver a
            // message into a bot's canonical conversation. See bot_message.rs.
            post(bot_message::post_message),
        )
        .route(
            "/v1/bots/{profile}/ask",
            // Same delivery, then block until the owner answers in that same chat.
            post(bot_message::post_ask),
        )
        .route(
            "/v1/bots/{profile}/model-settings",
            get(model_settings::get_settings).put(model_settings::put_settings),
        )
        // Provider+model, as distinct from model-settings (effort/vision). The catalogue is the
        // engine's `model.options`; the pin is written through `profiles.configure`.
        // The Providers panel: the harnesses this host can run, each with its own login.
        // `GET /v1/providers` answers one row per driver in the table (opencode, omp, codex, dsh); the
        // login verbs start a flow, poll it and write or clear one provider key, and the models route
        // answers that driver's own catalogue. See harness/login.rs and docs/HARNESS.md.
        .route("/v1/providers", get(providers::list_drivers))
        .route("/v1/providers/{id}/login", post(providers::login_start))
        .route("/v1/providers/{id}/login/cancel", post(providers::login_cancel))
        .route("/v1/providers/{id}/login/{login_id}", get(providers::login_status))
        .route(
            "/v1/providers/{id}/providers/{provider}",
            put(providers::put_provider_key).delete(providers::delete_provider_key),
        )
        .route("/v1/providers/{id}/models", get(providers::driver_models))
        // The engine's own provider catalogue, unchanged — moved off `/v1/providers` when that path
        // became the harness panel. A bot on the engine path still needs it.
        .route("/v1/engine/providers", get(providers::list_providers))
        .route(
            "/v1/bots/{profile}/model",
            get(providers::get_bot_model)
                // POST is accepted for clients that only speak POST; the body is identical.
                .put(providers::put_bot_model)
                .post(providers::put_bot_model),
        )
        .route(
            "/v1/bots/{profile}/routines",
            get(routines::list_routines).post(routines::create_routine),
        )
        .route(
            "/v1/bots/{profile}/routines/{job_id}/state",
            post(routines::set_routine_state),
        )
        .route(
            "/v1/bots/{profile}/routines/{job_id}",
            delete(routines::delete_routine),
        )
        // The host's own routines (`routines_host.rs`): the scheduler's store, served on the
        // global prefix so it is clearly not the engine translation beside it. The apps ask
        // these first and fall back only on `engine_only`/404 (Sources/DuneKit/HostRoute.swift).
        .route(
            "/v1/routines",
            get(routines_host::list_routines).post(routines_host::create_routine),
        )
        .route(
            "/v1/routines/{id}",
            axum::routing::patch(routines_host::patch_routine).delete(routines_host::delete_routine),
        )
        .route("/v1/routines/{id}/run", post(routines_host::run_routine))
        .route(
            "/v1/bots/{profile}/notes",
            get(bot_docs::notes_get).put(bot_docs::notes_put),
        )
        .route("/v1/local-computers", get(local_computers::list))
        .route("/v1/local-computers/ws", get(local_computers::channel))
        .route(
            "/v1/local-computers/skill",
            // GET reports what this host has; POST is the Mac's Install button. Both are real
            // handlers — a placeholder here left the app's row on "Unavailable" for ever.
            get(local_computers::skill_status).post(local_computers::skill_install),
        )
        .route("/v1/local-computers/{device_id}", delete(local_computers::revoke))
        .route("/v1/local-computers/{device_id}/enable", post(local_computers::enable))
        .route("/v1/local-computers/{device_id}/execute", post(local_computers::execute))
        .route("/v1/local-computers/{device_id}/act", post(local_computers::act))
        .route("/v1/local-computers/{device_id}/observe", post(local_computers::observe))
        .route(
            "/v1/local-computers/{device_id}/execute-stream",
            post(local_computers::execute_stream)
                .layer(axum::extract::DefaultBodyLimit::max(1024 * 1024)),
        )
        .route(
            "/v1/local-computers/{device_id}/file",
            post(local_computers::file_op)
                // A 4 MB write arrives as ~5.4 MB of base64 in a JSON envelope; the ceiling the
                // framework applies must sit above the one the handler answers with its own 413.
                .layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        .route("/v1/local-computers/{device_id}/resume", post(local_computers::resume))
        .route("/v1/local-computers/{device_id}/browser", post(local_computers::browser))
        .route("/v1/integrations", get(integrations::list))
        .route("/v1/integrations/run", post(integrations::run))
        .route("/v1/integrations/{slug}/connect", post(integrations::connect))
        .route("/v1/integrations/{slug}/tools", get(integrations::tools))
        .route("/v1/integrations/{slug}/alias", post(integrations::set_alias))
        .route("/v1/integrations/{slug}/disconnect", post(integrations::disconnect))
        .route("/v1/integrations/{slug}/key-fields", get(integrations::key_fields))
        .route("/v1/integrations/{slug}/key-connect", post(integrations::key_connect))
        // The two integration keys the owner types into an app. Written 0600 under the state
        // directory, answered only as a mask plus the source in force, and audited by name. See
        // integrations.rs and docs/INTEGRATIONS.md.
        .route(
            "/v1/integrations/composio",
            get(integrations::composio_key_get)
                .post(integrations::composio_key_set)
                .delete(integrations::composio_key_delete),
        )
        .route(
            "/v1/integrations/tailscale",
            get(integrations::tailscale_key_get)
                .post(integrations::tailscale_key_set)
                .delete(integrations::tailscale_key_delete),
        )
        .route("/v1/genui/session", post(genui::mint))
        .route("/v1/genui/host", get(genui::host))
        .route("/v1/genui/plugin.js", get(genui::plugin_bundle))
        .route("/v1/genui/assets/{name}", get(genui::asset))
        .route("/v1/genui/blocks/{block_id}", get(genui::block))
        .route(
            "/v1/genui/blocks/{block_id}/state",
            get(genui::block_state).put(genui::save_block_state),
        )
        // Agent cards (`card.v1`): a third renderer, preferred only when its own marker is present.
        // The bot writes the file; the app sends the id from the marker and gets the JSON back.
        .route("/v1/cards/{card_id}", get(cards::get_card))
        // What a `blocks` card may say, as data: the catalogue every kind with the fields it takes
        // and an example the host accepts, the pre-flight route an app or a bot can ask before
        // writing (the same validator the save path runs), and the layout recipes that ship with
        // this host. See blocks_check.rs and docs/BLOCKS.md.
        .route("/v1/blocks/catalog", get(blocks_check::catalog_route))
        .route("/v1/blocks/validate", post(blocks_check::validate_route))
        .route("/v1/blocks/recipes", get(blocks_check::recipes_route))
        .route(
            "/v1/blocks/recipes/{name}",
            get(blocks_check::recipe_route),
        )
        // Reactions: the host owns them so a Mac and a phone agree. One emoji per message, scoped
        // by bot and session; a change is published on `/v1/ws` as `reaction.updated`.
        .route(
            "/v1/reactions",
            get(reactions::get_reactions).put(reactions::put_reaction),
        )
        .route("/v1/search", get(search::search))
        // The two message verbs, agreed by every device: retire some messages, or retire one and
        // everything painted after it (what "edit and resend" needs). Both close the engine's live
        // copy first and then write `active=0, compacted=0` — a soft retire, never a row gone. See
        // messages.rs.
        .route("/v1/messages/delete", post(messages::post_delete))
        .route("/v1/messages/truncate", post(messages::post_truncate))
        // The service's own next version: a report anyone paired can read, and a press that only
        // the owner's devices can make. See update.rs for the checksum and the rollback.
        .route(
            "/v1/update",
            get(update::get_update).post(update::post_update),
        )
        .route("/v1/bot-transfers", get(transfers::list_transfers))
        .route("/v1/backup", get(backup::export))
        .route("/v1/backup.zip", get(parity_gaps::backup_zip))
        .route("/v1/backup/import-prompt", get(parity_gaps::import_prompt))
        .route("/v1/backup/restore", post(backup::restore))
        .route(
            "/v1/backup/import",
            post(backup::import)
                // The body is the file itself. The 8 MiB ceiling that answers with its own detail
                // is backup::MAX_BACKUP_BYTES; the framework gets room above it so that is the
                // 413 a client sees, not an empty framework rejection.
                .layer(axum::extract::DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/v1/bots/{profile}/purge", post(bot_admin::purge))
        .route(
            "/v1/credentials/cards",
            get(credentials::list_cards).post(credentials::create_card),
        )
        .route("/v1/credentials/cards/{card_id}", get(credentials::get_card))
        .route("/v1/credentials/cards/{card_id}/answer", post(credentials::answer_card))
        .route("/v1/credentials/cards/{card_id}/cancel", post(credentials::cancel_card))
        .route("/v1/credentials/cards/{card_id}/consume", post(credentials::consume_card))
        // The vault's face to the owner: names and labels, never a value. Adding is still the
        // `store` card above; an edit (PATCH) can only change an item that already exists — its name,
        // its value, or both — and answers with the name it now has. The name may hold one `/`, hence
        // the wildcard, and the client percent-encodes it.
        .route("/v1/vault", get(vault::list))
        .route(
            "/v1/vault/{*name}",
            axum::routing::delete(vault::delete_item).patch(vault::edit_item),
        )
        // A device's own log, saved as a file on this host so it can be read here instead of pasted
        // into a chat. A plain bearer POST, unlike the socket it came from: see client_logs.rs. The
        // framework ceiling sits above the handler's own 2 MiB so a 413 carries its sentence.
        .route(
            "/v1/client-logs",
            post(client_logs::post_log)
                .layer(axum::extract::DefaultBodyLimit::max(client_logs::MAX_BODY_BYTES)),
        )
        .route("/v1/voice/transcribe", post(voice::transcribe))
        .route("/v1/voice/synthesize", post(voice::synthesize))
        .route(
            "/v1/display/status",
            get(display::status),
        )
        .route("/v1/display/thumbnail", get(display::thumbnail))
        .route("/v1/display/start", post(display::start))
        .route("/v1/display/stop", post(display::stop))
        .route("/v1/display/lease", post(display::lease))
        .route("/v1/display/observe", post(display::observe))
        // One pointer or key event, for a bot or a script driving its own screen. The apps' own
        // input rides the viewer socket; this is the discrete half. See display.rs.
        .route("/v1/display/input", post(display::input))
        .route("/v1/display/ws", get(display::display_ws))
        // The bot's **browser**: the Chromium baked into the full image, on the bot's own screen,
        // driven over CDP by this daemon (`bot_browser.rs`). Not `/v1/browser/*` — that is the
        // sign-in extension's unauthenticated channel on its own loopback port, and it is a different
        // browser. These are behind the same device credential as every other `/v1` route, and the
        // Chromium they drive listens on loopback only.
        .route("/v1/bots/{profile}/browser", get(bot_browser::status))
        .route("/v1/bots/{profile}/browser/tabs", get(bot_browser::tab_list))
        .route(
            "/v1/bots/{profile}/browser/navigate",
            post(bot_browser::navigate_route),
        )
        .route(
            "/v1/bots/{profile}/browser/screenshot",
            get(bot_browser::screenshot_route).post(bot_browser::screenshot_route),
        )
        .route("/v1/bots/{profile}/browser/click", post(bot_browser::click_route))
        .route("/v1/bots/{profile}/browser/type", post(bot_browser::type_route))
        .route("/v1/bots/{profile}/browser/keys", post(bot_browser::keys_route))
        .route("/v1/bots/{profile}/browser/eval", post(bot_browser::eval_route))
        // A **vault reference**, never a value: duned resolves it and types it with CDP
        // `Input.insertText`. See `bot_browser.rs` — the response has no field for a secret.
        .route("/v1/bots/{profile}/browser/fill", post(bot_browser::fill_route))
        // The desktop proper: what is on the screen, and opening something on it.
        .route("/v1/bots/{profile}/desktop/windows", get(bot_browser::windows_route))
        .route("/v1/bots/{profile}/desktop/launch", post(bot_browser::launch_route))
        .route("/v1/bots/{profile}/desktop/focus", post(bot_browser::focus_route))
        .route(
            "/v1/bots/previews",
            get(previews::previews_get).post(previews::previews_post),
        )
        .route(
            "/v1/bots/approvals",
            get(bridge_routes::get_approvals).put(bridge_routes::put_approvals),
        )
        .route(
            "/v1/bots/{profile}/state",
            post(bridge_routes::post_bot_state),
        )
        .route("/v1/workspace/{profile}", get(workspace::list_workspace))
        .route("/v1/workspace/{profile}/file", get(workspace::workspace_file))
        .route(
            "/v1/office/extract",
            post(office::post_office_extract)
                // Refused before it is buffered: the same 8 MiB a message attachment may be.
                .layer(axum::extract::DefaultBodyLimit::max(office::MAX_OFFICE_BYTES + 1024)),
        )
        .route("/v1/rooms", get(rooms::list_rooms).post(rooms::create_room))
        .route("/v1/rooms/{room_id}/log", get(rooms::room_log))
        .route("/v1/rooms/{room_id}/send", post(rooms::send_room))
        .route("/v1/rooms/{room_id}/rename", post(rooms::rename_room))
        .route("/v1/rooms/{room_id}/disband", post(rooms::disband_room))
        .route("/v1/push/presence", post(push::presence))
        .route("/v1/push/register", post(push::register))
        .route("/v1/push/test", post(push::test))
        .route(
            "/v1/push/icon/{bot}",
            get(parity_gaps::push_icon_get)
                .put(parity_gaps::push_icon_put)
                // Room for a 2 MiB image inside a base64 JSON envelope; the ceiling that answers is
                // parity_gaps::MAX_ICON_BYTES, which says why in its own words.
                .layer(axum::extract::DefaultBodyLimit::max(parity_gaps::ICON_BODY_LIMIT)),
        )
        .route(
            "/v1/attachments",
            // POST is an upload; GET is the other half — the bytes behind a reference a transcript
            // carries (`?profile=&path=`), which is how a second device sees a photo that was
            // attached on a third. See attachment_refs.rs for the scope rules.
            post(routes::upload_attachment)
                .get(attachment_refs::attachment_by_reference)
                // Body ceiling enforced by the framework, so an oversized upload is refused before
                // it is buffered into memory.
                .layer(axum::extract::DefaultBodyLimit::max(routes::MAX_ATTACHMENT_BYTES + 1024)),
        )
        .route("/v1/attachments/{attachment_id}", get(routes::download_attachment))
        .route("/v1/attachments/{attachment_id}", delete(routes::delete_attachment))
        .route("/v1/attachments/{profile}/{name}", get(parity_gaps::attachment_file))
        // The host's own file store (`files.rs`, `docs/FILES.md`). `POST` is how a bot saves;
        // `GET` lists with a fresh signed link per row; the download half is `/files/...` below and
        // deliberately unauthenticated, because a phone's browser cannot send a bearer with a link.
        .route("/v1/files", get(files::list))
        .route(
            "/v1/files/{bot}/{name}",
            // Refused before it is buffered: the cap is the documented 100 MB, plus one KiB of
            // envelope so the handler's own sentence answers instead of the framework's bare 413.
            post(files::save)
                .delete(files::delete)
                .layer(axum::extract::DefaultBodyLimit::max(files::MAX_FILE_BYTES + 1024)),
        )
        .route("/files/{bot}/{name}", get(files::download))
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            audit::log_http,
        ))
        .with_state(Arc::clone(&state));

    // The web app is a second state (`web::Web`) on the same listener, so it is merged after the API
    // router has been turned into a state-free `Router<()>`. Same origin, same cookie scope: `/app`
    // reads what `/v1` owns. See docs/WEB-APP.md.
    let app = app.merge(web::router(Arc::clone(&state), home.clone()));

    let addr: SocketAddr = format!("{bind}:{port}").parse()?;
    // Bound before the main listener prints READY: a service that boots with the sign-in channel
    // silently missing looks healthy while every sign-in gets "connection refused".
    let browser_addr: SocketAddr = format!("127.0.0.1:{browser_port}").parse()?;
    let browser_listener = tokio::net::TcpListener::bind(browser_addr).await.map_err(|e| {
        format!("cannot bind the browser channel on {browser_addr} (DUNED_BROWSER_PORT): {e}")
    })?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("DUNED_READY {addr} version={VERSION} home={} ticket_ttl={TICKET_TTL_SECONDS}s", home.display());
    println!("DUNED_BROWSER_READY {browser_addr} (loopback only — never add this port to tailscale serve)");

    tokio::spawn(async move {
        if let Err(e) = axum::serve(
            browser_listener,
            browser_app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        {
            eprintln!("browser channel listener stopped: {e}");
        }
    });

    // The model catalogue, asked once now so the first picker open is already answered. A fresh
    // container's first `opencode models --standalone` builds the driver's own database and takes
    // longer than any sheet would wait, so the first `GET /v1/models` after boot used to fall
    // through to the four-entry stub. Off the request path, on a blocking thread, best effort: a
    // driver that is missing or slow leaves the routes exactly as they were.
    let warm_home = home.clone();
    let repair_home = home.clone();
    let repair_audit = Arc::clone(&state.audit);
    tokio::spawn(async move {
        let _ = tokio::task::spawn_blocking(move || {
            crate::model_catalogue::warm(&warm_home);
            // Now that the catalogues are warm, clear any binding that still carries a model from a
            // harness it no longer runs. Once per boot, on this thread, and never a replacement: the
            // bot runs its driver's own model afterwards. See `bot_admin::repair_foreign_models`.
            crate::bot_admin::repair_foreign_models(&repair_home, &repair_audit);
        })
        .await;
    });

    // The trial period of a build installed by `POST /v1/update`. Sixty seconds after the
    // listeners are up — bound and serving, which is what "it started" means here — a `pending`
    // record about this version becomes `healthy` and the rollback threshold stops applying.
    let health_home = state.home.clone();
    let health_audit = Arc::clone(&state.audit);
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(update::HEALTHY_SECONDS)).await;
        update::mark_healthy(&health_home, VERSION, &health_audit);
    });

    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown({
            let routines_shutdown = Arc::clone(&routines_shutdown);
            async move {
                match stop {
                    Some(stop) => stop.wait().await,
                    None => {
                        eprintln!("cannot watch SIGINT/SIGTERM; only a kill will stop the service");
                        let _ = tokio::signal::ctrl_c().await;
                    }
                }
                // The scheduler's own stop signal: it returns from its loop at the next select.
                routines_shutdown.notify_waiters();
            }
        })
        .await?;
    Ok(())
}

/// The signals that stop the service, registered as early as they can be (see `Stop::install`).
#[cfg(unix)]
struct Stop {
    interrupt: tokio::signal::unix::Signal,
    terminate: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Stop {
    fn install() -> Option<Self> {
        use tokio::signal::unix::{signal, SignalKind};
        Some(Self {
            interrupt: signal(SignalKind::interrupt()).ok()?,
            terminate: signal(SignalKind::terminate()).ok()?,
        })
    }

    async fn wait(mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
        }
    }
}

/// Windows has no SIGTERM to forward; the break-key handler is the only stop signal there.
#[cfg(not(unix))]
struct Stop;

#[cfg(not(unix))]
impl Stop {
    fn install() -> Option<Self> {
        None
    }

    async fn wait(self) {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// A whole `AppState` on a throwaway directory, for the modules whose guards are worth testing
/// without an HTTP request. One copy, because three modules each building their own was three
/// places to forget a new field.
#[cfg(test)]
pub(crate) mod test_support {
    use crate::auth::{RateLimiter, Tickets};
    use crate::display::DisplayHub;
    use crate::pairing::Pairing;
    use crate::routes::AppState;
    use crate::store::Store;
    use std::path::{Path, PathBuf};

    pub(crate) fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duned-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) fn state(dir: &Path) -> AppState {
        AppState {
            store: Store::open(&dir.join("bridge.db")).unwrap(),
            pairing: Pairing::new(600.0),
            accounts: crate::accounts::Accounts::new(),
            tickets: Tickets::new(30.0, 300.0),
            limiter: RateLimiter::new(30, 60.0),
            salt: "test-salt".to_string(),
            public_host: "localhost".to_string(),
            engine_ws: "ws://127.0.0.1:1/api/ws".to_string(),
            engine_token_file: dir.join("engine.token"),
            engine_auth: crate::engine_auth::EngineAuth::Required,
            engine_probe: Default::default(),
            engine_home: dir.join("engine"),
            local_computers: Default::default(),
            browsers: Default::default(),
            display: DisplayHub::spawn(
                "ws://127.0.0.1:1/api/ws".to_string(),
                Some(dir.join("engine.token")),
            ),
            // The engine backend, which is what every test that was here before this field existed
            // was written against. The host backend has its own tests that set it themselves.
            display_backend: crate::display_host::default_backend("ws://127.0.0.1:1/api/ws"),
            // No sidecar in a test's host: the desktop routes answer 503 naming the variable, which
            // is exactly the standalone container's behaviour today.
            desktop: None,
            relay_sockets: Default::default(),
            reactions: crate::reactions::Registry::in_dir(dir),
            home: dir.to_path_buf(),
            attachments_dir: dir.join("attachments"),
            local_token: std::sync::Arc::new(crate::local_token::LocalToken::from_value(
                "test-local-token",
                dir.join("local.token"),
            )),
            routines_host: crate::routines_host::RoutineStore::in_dir(dir),
            audit: std::sync::Arc::new(crate::audit::AuditLog::in_dir(dir)),
        }
    }
}
