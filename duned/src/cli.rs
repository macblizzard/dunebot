//! The command line, parsed before anything boots.
//!
//! Two rules, both learned the hard way on a live host:
//!
//! * **`--help` must never start the daemon.** Help is the first thing a person types after an
//!   install, on a box where the service is not running and the state directory may not be writable.
//!   Parsing therefore happens before `create_dir_all`, before the token is minted, before skills are
//!   installed, before any listener and before the engine is probed. A `--help` that prints a boot
//!   banner and holds a port is indistinguishable from a hang.
//! * **The shell needs the same answers the app does.** `status` answers the questions a person
//!   actually asks: is it up, is the engine up, where is the token, what host are the apps reached
//!   at, and does the gateway guard object. `pair` is retired and says where the account comes from.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::gateway_guard;
use crate::local_token;

/// What the arguments asked for. `Serve` is the absence of a subcommand, which is how every existing
/// unit file and launcher already invokes the binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Serve,
    Help(Option<Topic>),
    Version,
    GatewayCheck,
    Pair { json: bool, host: Option<String> },
    Status { json: bool },
    /// One request to the loopback `/v1/health`, then exit 0 or 1. This exists for the container
    /// image: a distroless runtime has no shell, so `wget`/`curl` cannot be its HEALTHCHECK, and the
    /// daemon itself is the only program in there. It reads no state and needs no token.
    Healthcheck,
    /// The harness gateway: run a coding-agent CLI as a supervised child. Additive — the engine path
    /// and every other subcommand are unchanged.
    Harness(HarnessCommand),
    /// Accounts: create or reset the username + password a person signs in with. Reads the password
    /// from stdin or a prompt — never from an argument, because an argument is in `ps` and in the
    /// shell's history file.
    User(UserCommand),
    /// The host's harness login: one provider credential per driver, written where the CLI reads it.
    /// The key is read from stdin or a prompt, never from an argument, and never printed back.
    Auth(AuthCommand),
}

/// `duned auth <subcommand>` — the operator's side of `harness/credentials.rs`.
///
/// One credential per **driver** on this host (not per bot): `duned auth set opencode anthropic`
/// stores the key every `opencode` bot will use. The key comes from stdin (or a prompt with echo
/// off), the same rule `duned user` follows and for the same reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthCommand {
    /// Store one provider's key for one driver, then run the driver's own check.
    Set { driver: String, provider: String, json: bool },
    /// What this host holds, per driver, as masks.
    List { json: bool },
    /// Remove one provider, or every provider the driver holds when none is named.
    Remove { driver: String, provider: Option<String>, json: bool },
}

/// `duned user <subcommand>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserCommand {
    /// Create one account. Refuses a name that already exists: replacing a password is `reset`,
    /// and conflating the two would let a typo'd name quietly become a second owner.
    Add { name: String, json: bool },
    /// Replace the password and revoke every session of that user.
    Reset { name: String, json: bool },
    /// The names, when they were made, and how many sessions each has.
    List { json: bool },
}

/// `duned harness <subcommand>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HarnessCommand {
    /// Spawn a driver, negotiate, print what it supports, exit non-zero on failure.
    Probe { driver: String, json: bool },
    /// One turn for one bot, events as JSON lines on stdout. `attachments` are the host paths
    /// passed with `--attach` (repeatable), on top of the references the prompt text itself carries.
    Run { bot_id: String, prompt: String, attachments: Vec<String>, driver: Option<String> },
}

/// The subcommands `help <topic>` knows. Anything else is a usage error, not a silent full usage dump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Topic {
    Pair,
    Status,
    Healthcheck,
    Harness,
    User,
    Auth,
}

pub fn usage() -> String {
    format!(
        "duned {version} — the Dunebot host service (account sign-in, device registry, relay front door)

USAGE
  duned [serve]                    Run the service in the foreground. This is what systemd — and the
                                     container image's ENTRYPOINT — does.
  duned pair                       Retired. Says so, and names `duned user add` as the way in.
  duned status [--json]            One screen: service, engine (and its auth), token, browser
                                     channel, gateway.
  duned healthcheck                One GET to the loopback /v1/health; exit 0 when it answers 200.
                                     This is the container image's HEALTHCHECK (no shell there).
  duned harness probe <driver>     Spawn a coding-agent CLI over ACP, print what it negotiates.
  duned harness run BOTID --prompt TEXT [--attach PATH]…
                                     One turn for one bot; events as JSON lines on stdout.
  duned user add NAME              Create the username + password used to sign in — the only way in.
                                     The password is read from stdin or a prompt, never an argument.
  duned user reset NAME            Replace that password and revoke every session of that user.
  duned user list [--json]         The accounts on this host, newest first.
  duned auth set DRIVER PROVIDER   Store a provider login for one harness. The key is read from
                                     stdin or a prompt (echo off) — never from an argument — and is
                                     never printed back. One login serves every bot on this host.
  duned auth list [--json]         Which drivers hold a login, and its mask.
  duned auth rm DRIVER [PROVIDER]  Remove one provider, or every provider for that driver.
  duned help [COMMAND]             Print this text (or one command's), then exit.

FLAGS
  -h, --help                         Print usage and exit. Starts nothing, mints nothing.
  -V, --version                      Print the version and exit.
      --gateway-check                Exit 0 when no other gateway owns the engine home, 75 when one
                                     does. Never spawns or kills a process.
      --json                         (status, harness, user, auth) Print the object a script
                                     can parse.
      --prompt TEXT                  (harness run) The turn's user message.
      --attach PATH                  (harness run) A local file to attach to the turn. Repeatable:
                                     pictures become image blocks when the harness negotiated
                                     them, everything becomes readable through fs_read.
      --driver ID                    (harness run) Use this harness for the turn instead of the
                                     one the bot's binding names.

ENVIRONMENT
  DUNED_HOME                       State directory: token, salt, database (default ~/.dune).
                                     DUNE_HOME is read too (the unit and a full install set it).
  DUNED_PORT                       Service port (default 8788); status dials this port.
  DUNED_BIND                       Bind address (default 127.0.0.1). Loopback only on a host;
                                     a container sets DUNED_ALLOW_NON_LOOPBACK=1 and publishes the
                                     port, which is then the boundary.
  DUNED_BROWSER_PORT               Sign-in / browser channel port (default 8790).
  DUNED_PUBLIC_HOST                Host the apps and the web app are reached at (default localhost).
  DUNED_ENGINE_HOME                Engine home whose profiles, skills and cron store are used.
  DUNED_ENGINE_WS                  Engine WebSocket API (default ws://127.0.0.1:9121/api/ws).
  DUNED_LOCAL_TOKEN_FILE           Override the local CLI token path.
  DUNE_HARNESS_TURN_TIMEOUT        (harness run) Seconds a turn may be silent before it is cancelled
                                     (default 600). Updates restart the clock, so a working turn is
                                     never cut off.
  DUNE_HARNESS_TURN_CEILING        Whole-turn wall-clock cap, in seconds, whatever the turn is doing
                                     (default 21600). On expiry the turn is cancelled through the
                                     usual ladder, its background jobs are killed, and an `error`
                                     with code `turn_ceiling` is published.

EXAMPLES
  duned user add mo                # then type the password twice — the first account
  duned status                     # is the service, engine and token file healthy?
  duned user reset mo              # new password, every session of that user revoked
",
        version = crate::VERSION
    )
}

fn pair_usage() -> String {
    "duned pair — retired

USAGE
  duned pair

Pairing codes were removed. There is no code to mint and no URL to open: a host is entered with a
username and password. Create the first account on the host with:

  duned user add <name>

then sign in from the app or the web app. A device that was paired before this change keeps working;
`POST /v1/token` still exchanges its saved refresh token. Nothing else about `duned pair` remains.
"
    .to_string()
}

fn status_usage() -> String {
    format!(
        "duned status — one screen on this host's service

USAGE
  duned status [--json]

Checks, each on its own line with an ok / warn / fail marker: which state directory it read and
where the token came from, the service answers, the engine's WebSocket port accepts connections and
whether that engine wants a token at all (one tokenless upgrade attempt on its socket — not the
`auth_required` flag on /api/health, which describes the dashboard's OAuth gate instead), the pairing host,
the local token file and whether it is readable, whether the service ACCEPTS that token, the browser
channel port, paired devices, and which process owns the cron ticker for the engine home.

Exit status is 0 only when the service answers, a request was authenticated with its token, and the
gateway check could be evaluated; a token refused with 401 is reported as a failure, naming the file
that was sent. `--gateway-check` keeps its own exit codes (0 clear, 75 another gateway owns the home)
for the installer and any script.

  --json        Print the same facts as one JSON object, for scripts.

ENVIRONMENT
  DUNED_PORT, DUNED_BROWSER_PORT, DUNED_PUBLIC_HOST, DUNED_ENGINE_HOME,
  DUNED_ENGINE_WS, DUNED_LOCAL_TOKEN_FILE — same defaults as the service itself.
"
    )
}

/// `duned healthcheck` — the container image's liveness probe, spelled as a subcommand because the
/// runtime image has no shell to run `wget` in.
fn healthcheck_usage() -> String {
    "duned healthcheck — is the service alive?

USAGE
  duned healthcheck

One GET to `http://127.0.0.1:<DUNED_PORT>/v1/health`, then exit 0 when it answers 2xx and 1 when it
does not. It prints one line: `ok protocol_version=N`, or `unhealthy: …` on stderr. Nothing is
created, no token is read: health is unauthenticated by design, which is why this is safe to run as a
container HEALTHCHECK every 30 seconds.

ENVIRONMENT
  DUNED_PORT               Port the service is listening on (default 8788).
"
    .to_string()
}

fn harness_usage() -> String {
    "duned harness — run a coding-agent CLI as a supervised child

USAGE
  duned harness probe <driver> [--json]
  duned harness run BOTID --prompt TEXT [--attach PATH]… [--driver ID]

Both commands run in the foreground and print JSON lines on stdout; diagnostics go to stderr.

probe spawns the driver's ACP command (e.g. `opencode acp`), sends `initialize`, prints the protocol
version, the agent's own capabilities and the authentication methods it advertises, then exits. Exit
status is 0 only when initialization succeeded — this is the check to run before trusting `run`.

run loads $DUNE_HOME/bots/BOTID/harness/binding.json, starts the loopback MCP host-tool server, spawns
the harness with that bot's own HOME, opens one ACP session with the MCP server attached (carrying a
per-turn bearer token), sends the prompt and streams events until the turn ends. It prints one JSON
object per line: initialized, binding, session, update, permission, notification, turn_done — and
error {type, code, message} on failure, with a non-zero exit.

  --json        (probe) Print one JSON object instead of the human summary. `run` always prints JSON
                lines, so the flag is accepted there and changes nothing.
  --prompt      (run) The user message for this turn. Required. It may carry the attachment
                references a stored message already has (`@image:<path>` / `@file:<path>` lines,
                and a `📎` Attached Context block) — those are read as attachments, not prose.
  --attach      (run) Attach a local file to the turn, by host path. Repeatable. A picture
                (png/jpeg/heic/heif/webp, at most 8 MiB, at most 4 images per turn) becomes an ACP
                image content block when the harness negotiated promptCapabilities.image; otherwise
                the prompt carries a text notice naming each file and its path, and the agent reads
                the file through the fs_read tool in base64 mode. A refused attachment is named
                with its reason in the prompt — never silently dropped, never a crash.
  --driver      (run) Override the harness the binding names, for this turn only.

BINDING
  $DUNE_HOME/bots/BOTID/harness/binding.json
    {\"harness\": \"opencode\", \"model\": \"provider/model\", \"persona\": \"…\"}
  A missing file means the default harness (opencode). A harness id that is not in the driver table is
  an error, never a silent fallback.

ENVIRONMENT
  DUNED_HOME / DUNE_HOME       State directory; bots live under <home>/bots/BOTID/harness.
  DUNE_HARNESS_TURN_TIMEOUT    Seconds a turn may be silent, then cancelled (default 600).
  DUNE_HARNESS_TURN_CEILING    Whole-turn wall-clock cap, however busy the agent is (default 21600, six hours).
"
    .to_string()
}

/// `duned user` — the account a person signs in with, created where the password can be typed
/// without it landing in a log, a shell history or `ps`.
fn user_usage() -> String {
    "duned user — create, reset and list the accounts on this host

USAGE
  duned user add NAME [--json]
  duned user reset NAME [--json]
  duned user list [--json]

A pairing code is for a device that can show a QR: it pairs, then it is done. An account is for a
person on a phone or a browser bookmark who has no code to hand. Both mint the same session row, so a
device that arrived by code appears in the same list and is revoked by the same route.

add creates one user, reading the password from the terminal with echo off (or from stdin when the
command is piped, which is how a first boot in a container is scripted):

    duned user add mo
    printf '%s\\n' \"$DUNED_FIRST_PASSWORD\" | duned user add mo

The password is never an argument. An argument is visible in `ps` to every process on the box, is
written to the shell's history file, and would end up in a unit file or a compose file — all three
are copies of the secret that nobody can revoke.

reset replaces the password AND revokes every session of that user, which is the right answer after a
laptop is lost or a password is believed to have leaked. Sessions of other users are untouched.

list prints one line per user (name, when it was created, live sessions). `--json` prints one object.

EXIT STATUS
  0  done. 1  refused (name taken by add, name unknown to reset, password too short, database
  unreadable). 2  usage error.

NOTE
  The daemon reads this same `bridge.db`, so a user created here is live on the next request — there
  is nothing to restart. In the container image this is `docker exec -it dunebot duned user add mo`,
  which needs no shell in the image: the binary is the shell.
"
    .to_string()
}

fn auth_usage() -> String {
    "duned auth — the harness login this host gives every bot

USAGE
  duned auth set DRIVER PROVIDER [--json]
  duned auth list [--json]
  duned auth rm DRIVER [PROVIDER] [--json]

A harness bot cannot answer until its CLI has a provider credential. There is **one** such
credential per driver on this host — the single `opencode` login — and every bot that runs that
driver uses it. It is written where the CLI reads it:

    $DUNE_HOME/harness/opencode/auth.json     0600, the shape `opencode` itself writes

and each bot's own path is a symlink to it, so no bot holds a copy and none can drift.

set reads the key from the terminal with echo off (or from stdin when the command is piped, which is
how a container is scripted):

    duned auth set opencode anthropic
    printf '%s\\n' \"$OPENCODE_ANTHROPIC_KEY\" | duned auth set opencode anthropic

The key is never an argument: an argument is in `ps`, in the shell's history file, and in whatever
compose file someone copied it into. It is also never printed — `set`, `list` and `rm` answer with a
mask (`••••` and the last four characters), and the audit line records the driver and the provider
only.

After a write, set starts the driver with the login in place and speaks the ACP handshake the gateway
uses. That answers \"the CLI accepted this login\", not \"the provider will bill this key\": only a
turn can prove the second. The exit status still says the credential was stored, because it was.

The routes behind this are host-scoped and the apps use the same ones:
`GET /v1/harness/providers`, `POST|DELETE /v1/harness/{driver}/credentials[/{provider}]`.

EXIT STATUS
  0  done (stored/listed/removed). 1  refused, or there was nothing to remove. 2  usage error.

NOTE
  In the container image: `docker exec -it dunebot duned auth set opencode anthropic`. Without a
  shell to spare, the app's Settings → Providers screen does the same thing over the same routes.
"
    .to_string()
}

pub fn usage_for(topic: Option<Topic>) -> String {
    match topic {
        None => usage(),
        Some(Topic::Pair) => pair_usage(),
        Some(Topic::Status) => status_usage(),
        Some(Topic::Healthcheck) => healthcheck_usage(),
        Some(Topic::Harness) => harness_usage(),
        Some(Topic::User) => user_usage(),
        Some(Topic::Auth) => auth_usage(),
    }
}

/// Parse `std::env::args().skip(1)`.
///
/// `--help` and `--version` win over everything else and are answered without touching the world:
/// they are the only flags that must work on a box where nothing has been installed yet.
pub fn parse(args: &[String]) -> Result<Command, String> {
    let mut help = false;
    let mut version = false;
    let mut gateway_check = false;
    let mut json = false;
    let mut host: Option<String> = None;
    let mut prompt: Option<String> = None;
    let mut attached: Vec<String> = Vec::new();
    let mut driver_flag: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "-h" | "--help" | "help" => help = true,
            "-V" | "--version" => version = true,
            "--gateway-check" => gateway_check = true,
            "--json" => json = true,
            "--host" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    "--host needs a value, e.g. `duned pair --host my-mac.ts.net`".to_string()
                })?;
                host = Some(value.clone());
                i += 1;
            }
            _ if arg.starts_with("--host=") => {
                host = Some(arg["--host=".len()..].to_string());
            }
            "--prompt" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    "`--prompt` needs a value, e.g. `duned harness run aria --prompt \"list the tests\"`"
                        .to_string()
                })?;
                prompt = Some(value.clone());
                i += 1;
            }
            _ if arg.starts_with("--prompt=") => {
                prompt = Some(arg["--prompt=".len()..].to_string());
            }
            "--attach" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    "`--attach` needs a host path, e.g. `--attach /root/.hermes/profiles/cody/images/upload_a.png`"
                        .to_string()
                })?;
                attached.push(value.clone());
                i += 1;
            }
            _ if arg.starts_with("--attach=") => {
                attached.push(arg["--attach=".len()..].to_string());
            }
            "--driver" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    "`--driver` needs a driver id, e.g. `--driver opencode`".to_string()
                })?;
                driver_flag = Some(value.clone());
                i += 1;
            }
            _ if arg.starts_with("--driver=") => {
                driver_flag = Some(arg["--driver=".len()..].to_string());
            }
            _ if arg.starts_with('-') => {
                return Err(format!("unknown flag `{arg}`"));
            }
            _ => positional.push(arg.to_string()),
        }
        i += 1;
    }

    let command = positional.first().map(String::as_str);

    if help {
        let topic = match command {
            None | Some("help") => None,
            Some("pair") => Some(Topic::Pair),
            Some("status") => Some(Topic::Status),
            Some("healthcheck") => Some(Topic::Healthcheck),
            Some("harness") => Some(Topic::Harness),
            Some("user") => Some(Topic::User),
            Some("auth") => Some(Topic::Auth),
            Some(other) => {
                return Err(format!("unknown command `{other}` (try `duned --help`)"));
            }
        };
        return Ok(Command::Help(topic));
    }
    if version || command == Some("version") {
        return Ok(Command::Version);
    }

    let command = match command {
        None => {
            if prompt.is_some() || !attached.is_empty() || driver_flag.is_some() {
                return Err(
                    "`--prompt`, `--attach` and `--driver` belong to `duned harness run`, not the service"
                        .to_string(),
                );
            }
            return Ok(if gateway_check { Command::GatewayCheck } else { Command::Serve });
        }
        Some(name) => name,
    };
    // A subcommand and nothing after it, except the flags that subcommand owns.
    let extra = positional.len().saturating_sub(1);
    match command {
        "pair" => {
            if extra > 0 {
                return Err(format!(
                    "`duned pair` takes no arguments (got `{}`); see `duned pair --help`",
                    positional[1]
                ));
            }
            if gateway_check {
                return Err("`--gateway-check` is a flag of the service, not of `pair`".to_string());
            }
            if prompt.is_some() {
                return Err("`--prompt` belongs to `duned harness run`".to_string());
            }
            if !attached.is_empty() {
                return Err("`--attach` belongs to `duned harness run`".to_string());
            }
            if driver_flag.is_some() {
                return Err("`--driver` belongs to `duned harness run`".to_string());
            }
            Ok(Command::Pair { json, host })
        }
        "status" => {
            if extra > 0 {
                return Err(format!(
                    "`duned status` takes no arguments (got `{}`); see `duned status --help`",
                    positional[1]
                ));
            }
            if host.is_some() {
                return Err("`--host` belongs to `duned pair`, not `status`".to_string());
            }
            if gateway_check {
                return Err("`--gateway-check` is a flag of the service, not of `status`".to_string());
            }
            if prompt.is_some() {
                return Err("`--prompt` belongs to `duned harness run`".to_string());
            }
            if !attached.is_empty() {
                return Err("`--attach` belongs to `duned harness run`".to_string());
            }
            if driver_flag.is_some() {
                return Err("`--driver` belongs to `duned harness run`".to_string());
            }
            Ok(Command::Status { json })
        }
        // The same thing as no subcommand, spelled out: the container's ENTRYPOINT is `duned serve`,
        // so `docker inspect` and `ps` say what is running, and a person typing it gets the daemon
        // rather than a typo error. Flags it does not own are refused exactly as they are on the bare
        // form, so the two spellings cannot diverge.
        "serve" => {
            if host.is_some() {
                return Err("`--host` belongs to `duned pair`, not the service".to_string());
            }
            if json {
                return Err("`--json` belongs to `duned pair` and `duned status`, not the service"
                    .to_string());
            }
            if prompt.is_some() || !attached.is_empty() || driver_flag.is_some() {
                return Err(
                    "`--prompt`, `--attach` and `--driver` belong to `duned harness run`, not the service"
                        .to_string(),
                );
            }
            Ok(if gateway_check { Command::GatewayCheck } else { Command::Serve })
        }
        "healthcheck" => {
            if extra > 0 {
                return Err(format!(
                    "`duned healthcheck` takes no arguments (got `{}`); see `duned healthcheck --help`",
                    positional[1]
                ));
            }
            for (flag, why) in [
                (json, "`--json`"),
                (host.is_some(), "`--host`"),
                (gateway_check, "`--gateway-check`"),
                (prompt.is_some(), "`--prompt`"),
                (!attached.is_empty(), "`--attach`"),
                (driver_flag.is_some(), "`--driver`"),
            ] {
                if flag {
                    return Err(format!(
                        "{why} does not belong to `duned healthcheck`: it answers one question, is the \
                         service alive"
                    ));
                }
            }
            Ok(Command::Healthcheck)
        }
        "user" => {
            if gateway_check {
                return Err("`--gateway-check` is a flag of the service, not of `user`".to_string());
            }
            if host.is_some() {
                return Err("`--host` belongs to `duned pair`, not `user`".to_string());
            }
            if prompt.is_some() || !attached.is_empty() || driver_flag.is_some() {
                return Err(
                    "`--prompt`, `--attach` and `--driver` belong to `duned harness run`, not `user`"
                        .to_string(),
                );
            }
            match positional.get(1).map(String::as_str) {
                Some("list") => {
                    if let Some(extra_arg) = positional.get(2) {
                        return Err(format!("`duned user list` takes no arguments (got `{extra_arg}`)"));
                    }
                    Ok(Command::User(UserCommand::List { json }))
                }
                Some(action @ ("add" | "reset")) => {
                    let Some(name) = positional.get(2) else {
                        return Err(format!("`duned user {action}` needs a name, e.g. `duned user {action} mo`"));
                    };
                    if positional.get(3).is_some() {
                        // Deliberately does not echo the extra word: the commonest reason for a
                        // second argument here is a password typed by mistake, and stderr is a log.
                        return Err(format!(
                            "`duned user {action}` takes one name and nothing else — the password \
                             is read from stdin or a prompt, never from an argument"
                        ));
                    }
                    if name.starts_with('-') {
                        return Err("that is a flag, not a username".to_string());
                    }
                    Ok(Command::User(if action == "add" {
                        UserCommand::Add { name: name.clone(), json }
                    } else {
                        UserCommand::Reset { name: name.clone(), json }
                    }))
                }
                Some(other) => Err(format!(
                    "unknown `duned user` subcommand `{other}` (try `add NAME`, `reset NAME` or `list`)"
                )),
                None => Err(
                    "`duned user` needs a subcommand: `add NAME`, `reset NAME` or `list`".to_string()
                ),
            }
        }
        "harness" => {
            if gateway_check {
                return Err(
                    "`--gateway-check` is a flag of the service, not of `harness`".to_string()
                );
            }
            if host.is_some() {
                return Err("`--host` belongs to `duned pair`, not `harness`".to_string());
            }
            match positional.get(1).map(String::as_str) {
                None => Err(
                    "`duned harness` needs a subcommand: `probe <driver>` or `run BOTID --prompt \"…\"`"
                        .to_string(),
                ),
                Some("probe") => {
                    let Some(driver) = positional.get(2) else {
                        return Err(
                            "`duned harness probe` needs a driver id (try `opencode` or `omp`)"
                                .to_string(),
                        );
                    };
                    if let Some(extra_arg) = positional.get(3) {
                        return Err(format!(
                            "`duned harness probe` takes one driver id (got `{extra_arg}`)"
                        ));
                    }
                    if prompt.is_some() {
                        return Err("`--prompt` belongs to `duned harness run`, not `probe`".to_string());
                    }
                    if !attached.is_empty() {
                        return Err("`--attach` belongs to `duned harness run`, not `probe`".to_string());
                    }
                    if driver_flag.is_some() {
                        return Err(
                            "`--driver` belongs to `duned harness run`, not `probe`".to_string()
                        );
                    }
                    Ok(Command::Harness(HarnessCommand::Probe { driver: driver.clone(), json }))
                }
                Some("run") => {
                    let Some(bot_id) = positional.get(2) else {
                        return Err(
                            "`duned harness run` needs a bot id, e.g. `duned harness run aria --prompt \"…\"`"
                                .to_string(),
                        );
                    };
                    if let Some(extra_arg) = positional.get(3) {
                        return Err(format!(
                            "`duned harness run` takes one bot id (got `{extra_arg}`); pass the message with `--prompt`"
                        ));
                    }
                    let Some(prompt) = prompt else {
                        return Err(
                            "`duned harness run` needs `--prompt \"…\"`: there is no interactive prompt"
                                .to_string(),
                        );
                    };
                    Ok(Command::Harness(HarnessCommand::Run {
                        bot_id: bot_id.clone(),
                        prompt,
                        attachments: attached,
                        driver: driver_flag,
                    }))
                }
                Some(other) => Err(format!(
                    "unknown `harness` subcommand `{other}` (try `probe` or `run`)"
                )),
            }
        }
        "auth" => {
            if gateway_check {
                return Err("`--gateway-check` is a flag of the service, not of `auth`".to_string());
            }
            if host.is_some() {
                return Err("`--host` belongs to `duned pair`, not `auth`".to_string());
            }
            if prompt.is_some() || !attached.is_empty() || driver_flag.is_some() {
                return Err(
                    "`--prompt`, `--attach` and `--driver` belong to `duned harness run`, not `auth`"
                        .to_string(),
                );
            }
            match positional.get(1).map(String::as_str) {
                Some("list") => {
                    if let Some(extra_arg) = positional.get(2) {
                        return Err(format!("`duned auth list` takes no arguments (got `{extra_arg}`)"));
                    }
                    Ok(Command::Auth(AuthCommand::List { json }))
                }
                Some("set") => {
                    let Some(driver) = positional.get(2) else {
                        return Err(
                            "`duned auth set` needs a driver and a provider, \
                             e.g. `duned auth set opencode anthropic`"
                                .to_string(),
                        );
                    };
                    let Some(provider) = positional.get(3) else {
                        return Err(format!(
                            "`duned auth set {driver}` needs the provider id as a second argument, \
                             e.g. `duned auth set {driver} anthropic` — a login is meaningless \
                             without the provider it belongs to"
                        ));
                    };
                    if positional.get(4).is_some() {
                        // Deliberately does not echo the extra word: the commonest reason for a
                        // third argument here is a key typed by mistake, and stderr is a log.
                        return Err(
                            "`duned auth set` takes a driver and a provider and nothing else — \
                             the key is read from stdin or a prompt, never from an argument"
                                .to_string(),
                        );
                    }
                    if driver.starts_with('-') || provider.starts_with('-') {
                        return Err("that is a flag, not a driver or provider id".to_string());
                    }
                    Ok(Command::Auth(AuthCommand::Set {
                        driver: driver.clone(),
                        provider: provider.clone(),
                        json,
                    }))
                }
                Some("rm") => {
                    let Some(driver) = positional.get(2) else {
                        return Err(
                            "`duned auth rm` needs a driver, e.g. `duned auth rm opencode`".to_string()
                        );
                    };
                    if let Some(extra_arg) = positional.get(4) {
                        return Err(format!(
                            "`duned auth rm` takes at most two arguments (got `{extra_arg}`)"
                        ));
                    }
                    if driver.starts_with('-') {
                        return Err("that is a flag, not a driver id".to_string());
                    }
                    Ok(Command::Auth(AuthCommand::Remove {
                        driver: driver.clone(),
                        provider: positional.get(3).cloned(),
                        json,
                    }))
                }
                Some(other) => Err(format!(
                    "unknown `duned auth` subcommand `{other}` (try `set DRIVER PROVIDER`, `list` \
                     or `rm DRIVER`)"
                )),
                None => Err(
                    "`duned auth` needs a subcommand: `set DRIVER PROVIDER`, `list` or `rm DRIVER`"
                        .to_string(),
                ),
            }
        }
        other => Err(format!("unknown command `{other}` (try `duned --help`)")),
    }
}

/// Everything `pair` and `status` need to reach the local service, resolved exactly as boot resolves
/// it — one source of truth for the port, the token path and the engine socket.
pub struct Target {
    pub home: PathBuf,
    pub engine_home: PathBuf,
    pub port: u16,
    pub browser_port: u16,
    pub public_host: String,
    pub engine_ws: String,
    /// Where the engine's per-boot token would be read from — named by `status` when the engine says
    /// it requires one, and never confused with this service's own `local.token`.
    pub engine_token_file: PathBuf,
}

impl Target {
    pub fn base(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn token_path(&self) -> PathBuf {
        local_token::token_path(&self.home)
    }

    /// The local CLI bearer and where it came from, when it can be read. `None` is not fatal:
    /// `pair/start` is loopback only, so an unreadable token still mints — but sending it is what a
    /// bearer-checked route in front would need, and it costs one `read_to_string`.
    pub fn token_choice(&self) -> Option<TokenChoice> {
        if let Ok(value) = std::env::var(local_token::TOKEN_ENV) {
            let value = value.trim();
            if !value.is_empty() {
                return Some(TokenChoice {
                    value: value.to_string(),
                    origin: local_token::TOKEN_ENV.to_string(),
                });
            }
        }
        let path = self.token_path();
        std::fs::read_to_string(&path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|value| TokenChoice { value, origin: path.display().to_string() })
    }

    pub fn token(&self) -> Option<String> {
        self.token_choice().map(|choice| choice.value)
    }
}

/// A bearer and the thing that named it, so a rejection can say which credential was refused
/// without ever printing the credential itself.
pub struct TokenChoice {
    pub value: String,
    pub origin: String,
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// `duned pair` — **retired**. It says so, in the same sentence the routes use, and exits non-zero.
///
/// It deliberately does not read the token file, dial the service, or look at `--json`: there is no
/// pairing to perform, and a command that quietly printed nothing would look like a broken host
/// rather than a removed feature. `duned user add` is the replacement, and it is named.
pub async fn run_pair(_target: &Target, _json_out: bool, _host_override: Option<String>) -> i32 {
    eprintln!("{}", crate::pairing::REMOVED);
    1
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Ok,
    Warn,
    Fail,
}

impl Mark {
    fn word(&self) -> &'static str {
        match self {
            Mark::Ok => "ok",
            Mark::Warn => "warn",
            Mark::Fail => "fail",
        }
    }
    fn failed(&self) -> bool {
        matches!(self, Mark::Fail)
    }
}

/// TCP reachability with a short deadline: the cheap, honest question for "is something listening".
async fn listening(addr: &str) -> Result<(), String> {
    match tokio::time::timeout(Duration::from_millis(900), tokio::net::TcpStream::connect(addr)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("timed out".to_string()),
    }
}

/// `host:port` out of a WebSocket or HTTP URL (`ws`, `wss`, `http`). Defaults to the engine's own port so a
/// malformed value still answers something a person can act on.
fn socket_of(url: &str) -> String {
    let rest = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url);
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.contains(':') {
        authority.to_string()
    } else if url.starts_with("wss://") || url.starts_with("https://") {
        format!("{authority}:443")
    } else {
        format!("{authority}:80")
    }
}

/// A host that only resolves on this machine cannot be used by another device.
fn only_this_host(host: &str) -> bool {
    let host = host.trim();
    host.is_empty()
        || host.eq_ignore_ascii_case("localhost")
        || host.starts_with("127.")
        || host == "::1"
        || host == "[::1]"
}

/// What `/v1/devices` said about the bearer this command sent.
///
/// Only `Accepted` means a request was authenticated, and only then may the screen say `ok` about
/// it. The failure this replaces printed `ok` for the service while the token came from a *different*
/// state directory, so the one answer it could not honestly give — "everything is fine" — was the
/// one it gave.
enum Auth {
    Accepted { total: usize, active: usize },
    /// 401: a real token, but not this service's — almost always the wrong state directory.
    Refused { origin: String },
    /// Sent, answered, but nothing that proves the token was accepted.
    Unconfirmed { origin: String, reason: String },
    /// The service is up and there was no token to send.
    NoToken { path: PathBuf, exists: bool },
    /// The service is not answering, so nothing was asked.
    NotAsked,
}

/// Name the credential without printing it: a path, or the environment variable when the value came
/// from there.
fn token_where(origin: &str) -> String {
    if origin == local_token::TOKEN_ENV {
        format!("${}", local_token::TOKEN_ENV)
    } else {
        origin.to_string()
    }
}

/// One `status` line for the engine's own answer about needing a token.
///
/// Two different facts must not read alike: "the engine says it needs no token" (ok, nothing to do)
/// and "the probe could not tell" (warn, the token is still sent exactly as before). Printing `ok`
/// for the second would be the silent change this line exists to prevent.
fn engine_auth_line(
    auth: &crate::engine_auth::EngineAuth,
    token_file: &Path,
) -> (Mark, String) {
    match auth {
        crate::engine_auth::EngineAuth::NotRequired => (
            Mark::Ok,
            "not required (a tokenless upgrade was accepted)".to_string(),
        ),
        crate::engine_auth::EngineAuth::Required => (
            Mark::Ok,
            format!("token {}", token_file.display()),
        ),
        crate::engine_auth::EngineAuth::Unknown(reason) => (
            Mark::Warn,
            format!(
                "unknown — {reason}; sending the token at {} as before",
                token_file.display()
            ),
        ),
    }
}

/// `duned healthcheck` — one request, one exit code, no state.
///
/// This is what a container image can run as its HEALTHCHECK: `distroless/static` has no shell, so
/// `CMD wget -qO- http://127.0.0.1:8788/v1/health` is not available, and `/v1/health` is deliberately
/// unauthenticated (it says only that the service is alive — no device count, no fingerprint), so the
/// probe needs neither the token nor the state directory. Exit 0 means the route answered 2xx;
/// anything else exits 1 with the reason on stderr, which is what Docker records in
/// `docker inspect --format '{{json .State.Health}}'`.
pub async fn run_healthcheck() -> i32 {
    let port: u16 = std::env::var("DUNED_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8788);
    let url = format!("http://127.0.0.1:{port}/v1/health");
    // Shorter than the image's own HEALTHCHECK timeout (5s), so a hung accept shows up as a failed
    // probe rather than a probe still running when the next one starts.
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    match http.get(&url).send().await {
        Ok(response) if response.status().is_success() => {
            let body = response.text().await.unwrap_or_default();
            let protocol = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v.get("protocol_version").and_then(Value::as_u64));
            match protocol {
                Some(version) => println!("ok protocol_version={version}"),
                None => println!("ok"),
            }
            0
        }
        Ok(response) => {
            eprintln!("unhealthy: {url} answered {}", response.status());
            1
        }
        Err(e) => {
            eprintln!("unhealthy: {url} not reachable: {e}");
            1
        }
    }
}

/// `duned status` — one line per fact, with a marker a person can scan.
///
/// The first two lines are the command's own inputs: which state directory it read and where the
/// token came from. Without them a mismatch is invisible — the service answers, a token exists, and
/// nothing says the two belong to different installs.
pub async fn run_status(target: &Target, json_out: bool) -> i32 {
    let http = client();
    let home_source = crate::state_home_source();
    let token_path = target.token_path();
    let token_choice = target.token_choice();

    // 1. The service itself. Unauthenticated by design; says only that it is alive.
    let health = http.get(format!("{}/v1/health", target.base())).send().await;
    let (service, service_detail, protocol): (Mark, String, Option<u64>) = match health {
        Ok(r) if r.status().is_success() => match r.json::<Value>().await {
            Ok(v) => (
                Mark::Ok,
                "answers /v1/health".to_string(),
                v.get("protocol_version").and_then(Value::as_u64),
            ),
            Err(e) => (Mark::Warn, format!("answered but the body is not JSON: {e}"), None),
        },
        Ok(r) => (Mark::Fail, format!("answered {}", r.status()), None),
        Err(e) if e.is_connect() => (Mark::Fail, "not reachable (connection refused)".to_string(), None),
        Err(e) => (Mark::Fail, format!("not reachable: {e}"), None),
    };

    // 2. The engine's WebSocket port — the relay's other half.
    let engine_addr = socket_of(&target.engine_ws);
    let (engine, engine_detail) = match listening(&engine_addr).await {
        Ok(()) => (Mark::Ok, format!("{engine_addr} accepts connections")),
        Err(e) => (
            Mark::Warn,
            format!("nothing listening on {engine_addr} ({e}) — start `hermes gateway run`"),
        ),
    };

    // 2b. Whether the engine wants a token at all. The same one-question probe boot makes, against
    //     the engine's own `/api/health`: a definite `auth_required: false` means no credential is
    //     sent anywhere, and the token file stops being a requirement. Anything else — including a
    //     probe that could not answer — keeps today's strict behaviour, and the line says why.
    let engine_auth = crate::engine_auth::probe(&target.engine_ws).await;
    let (engine_auth_mark, engine_auth_detail) =
        engine_auth_line(&engine_auth, &target.engine_token_file);

    // 3. The name the apps and the web app are reached at. There is no pairing URL any more, so
    //    this is read from this shell's environment rather than asked of the service: the one
    //    consumer of the old `/v1/pair/host` probe is gone with the route.
    let host_name = target.public_host.clone();
    let host_mark = if only_this_host(&host_name) { Mark::Warn } else { Mark::Ok };
    let host_detail = if only_this_host(&host_name) {
        "— only this host can reach that name; set DUNED_PUBLIC_HOST to the tailnet name".to_string()
    } else {
        format!("— https://{host_name}")
    };

    // 4. The credential the shell and the bundled scripts use, and where it came from.
    let token_readable = token_choice.is_some();
    let token_mark = if token_readable { Mark::Ok } else { Mark::Warn };
    let token_detail = match (&token_choice, token_path.exists()) {
        (Some(choice), _) if choice.origin == local_token::TOKEN_ENV => format!(
            "${} (from the environment; {} was not read)",
            local_token::TOKEN_ENV,
            token_path.display()
        ),
        (Some(_), _) => format!("{} (readable)", token_path.display()),
        (None, true) => format!(
            "{} exists but is empty or unreadable (run as the service's user)",
            token_path.display()
        ),
        (None, false) => format!(
            "{} not found — minted at the first boot (DUNED_HOME or DUNE_HOME names the state dir)",
            token_path.display()
        ),
    };

    // 5. Authenticate one request with that credential. Everything below this point is a claim about
    //    a request, so a token that was not accepted must never read as healthy.
    let auth = if service.failed() {
        Auth::NotAsked
    } else {
        match token_choice.as_ref() {
            None => Auth::NoToken { path: token_path.clone(), exists: token_path.exists() },
            Some(choice) => {
                let response = http
                    .get(format!("{}/v1/devices", target.base()))
                    .bearer_auth(&choice.value)
                    .send()
                    .await;
                match response {
                    Ok(r) if r.status().is_success() => match r.json::<Value>().await {
                        Ok(Value::Array(rows)) => {
                            let total = rows.len();
                            let active = rows
                                .iter()
                                .filter(|row| {
                                    !row.get("revoked")
                                        .and_then(Value::as_bool)
                                        .unwrap_or(false)
                                })
                                .count();
                            Auth::Accepted { total, active }
                        }
                        Ok(other) => Auth::Unconfirmed {
                            origin: choice.origin.clone(),
                            reason: format!("unexpected /v1/devices body: {other}"),
                        },
                        Err(e) => Auth::Unconfirmed {
                            origin: choice.origin.clone(),
                            reason: format!("unreadable /v1/devices body: {e}"),
                        },
                    },
                    // The answer that is about the token itself: name the file (never the secret)
                    // that was refused, because the remedy is a different state directory.
                    Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED => {
                        Auth::Refused { origin: choice.origin.clone() }
                    }
                    Ok(r) => Auth::Unconfirmed {
                        origin: choice.origin.clone(),
                        reason: format!("/v1/devices answered {}", r.status()),
                    },
                    Err(e) => Auth::Unconfirmed {
                        origin: choice.origin.clone(),
                        reason: format!("/v1/devices failed: {e}"),
                    },
                }
            }
        }
    };
    let authenticated = matches!(auth, Auth::Accepted { .. });
    let (auth_mark, auth_detail) = match &auth {
        Auth::Accepted { .. } => (
            Mark::Ok,
            format!(
                "the service accepted the token at {}",
                token_where(token_choice.as_ref().map(|c| c.origin.as_str()).unwrap_or_default())
            ),
        ),
        Auth::Refused { origin } => (
            Mark::Fail,
            format!(
                "the service is running, but the token at {} was refused — that is not the service's \
                 token; point DUNED_HOME at the running service's state",
                token_where(origin)
            ),
        ),
        Auth::Unconfirmed { origin, reason } => (
            Mark::Fail,
            format!(
                "the service is running, but the token at {} was not confirmed as accepted: {reason}",
                token_where(origin)
            ),
        ),
        Auth::NoToken { path, exists } if *exists => (
            Mark::Fail,
            format!(
                "the service is running, but the token at {} could not be read (run as the service's \
                 user) — nothing was authenticated",
                path.display()
            ),
        ),
        Auth::NoToken { path, .. } => (
            Mark::Fail,
            format!(
                "the service is running, but there is no token at {} — nothing was authenticated; \
                 restart duned there to mint one, or point DUNED_HOME at the running service's state",
                path.display()
            ),
        ),
        Auth::NotAsked => (Mark::Warn, "not asked — the service is not answering".to_string()),
    };

    let (device_mark, device_detail, devices_total, devices_active) = match &auth {
        Auth::Accepted { total, active } => (
            if *active > 0 { Mark::Ok } else { Mark::Warn },
            format!("{active} active, {total} total"),
            Some(*total),
            Some(*active),
        ),
        Auth::Refused { .. } => (Mark::Warn, "not asked — the token was refused".to_string(), None, None),
        Auth::Unconfirmed { .. } => (
            Mark::Warn,
            "not asked — the token could not be confirmed".to_string(),
            None,
            None,
        ),
        Auth::NoToken { .. } => (Mark::Warn, "not asked — there is no token".to_string(), None, None),
        Auth::NotAsked => (
            Mark::Warn,
            "not asked — the service is not answering".to_string(),
            None,
            None,
        ),
    };

    // 6. The browser channel: separate listener, loopback only, no credential.
    let browser_addr = format!("127.0.0.1:{}", target.browser_port);
    let browser = match listening(&browser_addr).await {
        Ok(()) => Mark::Ok,
        Err(_) => Mark::Warn,
    };
    let browser_detail = if matches!(browser, Mark::Ok) {
        format!("{browser_addr} accepts connections")
    } else {
        format!("nothing listening on {browser_addr} (DUNED_BROWSER_PORT)")
    };

    // 7. What `--gateway-check` decides, for the home a boot would use — asked with *this service's*
    //    spawning policy, not a hypothetical one. It used to pass `true` ("as if spawning"), so on a
    //    host where DUNED_SPAWN_GATEWAY is off it printed "refused … must not spawn a second
    //    ticker" at a service that had not tried to spawn anything. `evaluate_status`, not `check`:
    //    the answer is this command's output, so it must not also be logged to stderr.
    //
    //    The policy comes from this shell's environment, which is all `status` can read: the word is
    //    printed with the line so a service launched with a different value is diagnosable.
    let spawn_requested = gateway_guard::spawn_requested();
    let gateway_status = gateway_guard::evaluate_status(&target.engine_home, spawn_requested);
    let gateway = match gateway_status.verdict {
        gateway_guard::Verdict::Ok => Mark::Ok,
        gateway_guard::Verdict::Warn => Mark::Warn,
        gateway_guard::Verdict::Fail => Mark::Fail,
    };
    let gateway_detail = gateway_status.detail.clone();
    // The pids are the value of the check — "routines will not fire twice because *this* process
    // already ticks them" — so they are printed, one line each, under the line that names them.
    let gateway_explain = if gateway_status.owners.is_empty() {
        None
    } else {
        Some(
            gateway_status
                .owners
                .iter()
                .map(|owner| {
                    format!(
                        "pid {} (HERMES_HOME={}, via {}): {}",
                        owner.pid,
                        owner.home.display(),
                        owner.via,
                        owner.cmdline
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    };

    // 8. First boot. A host with no account has not been set up, and its web app answers every
    //    `/app` page with a redirect to `/setup`. One line here explains that redirect without the
    //    operator having to read the log.
    let accounts = account_count(&target.home);
    let (setup_mark, setup_detail) = match accounts {
        Some(0) => (
            Mark::Warn,
            "setup is pending — no account yet: open /setup in a browser, or `duned user add <name>`"
                .to_string(),
        ),
        Some(1) => (Mark::Ok, "1 account".to_string()),
        Some(count) => (Mark::Ok, format!("{count} accounts")),
        None => (
            Mark::Warn,
            format!(
                "could not read {} (run as the service's user)",
                target.home.join("bridge.db").display()
            ),
        ),
    };

    // A service that answers is not enough: a request this command could not authenticate leaves the
    // screen saying so, and the exit code non-zero. A check that could not be evaluated at all is a
    // `fail` line, and a `fail` that exits 0 is a lie — so it counts here too.
    let failed = service.failed() || !authenticated || gateway.failed();
    let token_source = token_choice.as_ref().map(|c| c.origin.clone());

    if json_out {
        let facts = json!({
            "version": crate::VERSION,
            "ok": !failed,
            "port": target.port,
            "state_dir": {
                "path": target.home.display().to_string(),
                "source": home_source,
                "token_path": token_path.display().to_string(),
                "token_source": token_source,
            },
            "service": {
                "reachable": !service.failed(),
                "url": target.base(),
                "detail": service_detail,
                "protocol_version": protocol,
            },
            "engine": {
                "url": target.engine_ws,
                "reachable": matches!(engine, Mark::Ok),
                "detail": engine_detail,
                // `required: null` means "could not tell", which is not the same as `false`.
                "auth": {
                    "decision": engine_auth.as_str(),
                    "required": match &engine_auth {
                        crate::engine_auth::EngineAuth::NotRequired => Value::Bool(false),
                        crate::engine_auth::EngineAuth::Required => Value::Bool(true),
                        crate::engine_auth::EngineAuth::Unknown(_) => Value::Null,
                    },
                    "token_file": target.engine_token_file.display().to_string(),
                    "detail": engine_auth_detail,
                },
            },
            "host": host_name,
            "host_source": "environment",
            "token": {
                "path": token_path.display().to_string(),
                "readable": token_readable,
                "source": token_source,
            },
            "authenticated": authenticated,
            "auth": {
                "authenticated": authenticated,
                "detail": auth_detail,
            },
            "browser_channel": {
                "addr": browser_addr,
                "reachable": matches!(browser, Mark::Ok),
            },
            "devices": {
                "active": devices_active,
                "total": devices_total,
            },
            "setup": {
                "pending": accounts == Some(0),
                "accounts": accounts,
                "detail": setup_detail,
            },
            "gateway_check": {
                "verdict": gateway_status.verdict.as_str(),
                "spawn_gateway": spawn_requested,
                "spawn_gateway_source": "this shell's DUNED_SPAWN_GATEWAY",
                "home": target.engine_home.display().to_string(),
                "detail": gateway_detail,
            },
        });
        println!("{}", serde_json::to_string_pretty(&facts).unwrap_or_else(|_| "{}".to_string()));
    } else {
        println!("duned {} — status on 127.0.0.1:{}", crate::VERSION, target.port);
        println!();
        let line = |mark: &Mark, label: &str, detail: &str| {
            println!("{:<5} {:<16} {}", mark.word(), label, detail);
        };
        // The command's own inputs, first, unmarked: a path and the variable that produced it. Every
        // line after this one can then be read against them.
        println!("{:<5} {:<16} {} ({home_source})", "", "state dir", target.home.display());
        // The protocol only means something when the service answered with one.
        let service_line = match protocol {
            Some(p) => format!("{service_detail} (protocol {p})"),
            None => service_detail.clone(),
        };
        line(&service, "service", &service_line);
        line(&engine, "engine", &engine_detail);
        line(&engine_auth_mark, "engine auth", &engine_auth_detail);
        line(&host_mark, "host", &format!("{host_name} {host_detail}"));
        line(&token_mark, "local token", &token_detail);
        line(&auth_mark, "authentication", &auth_detail);
        line(&browser, "browser channel", &browser_detail);
        line(&device_mark, "devices", &device_detail);
        line(&setup_mark, "setup", &setup_detail);
        line(&gateway, "gateway-check", &gateway_detail);
        // A refusal names the pids that own the ticker and the remedy; that is the whole value of the
        // check, so it is printed rather than folded into one line.
        if let Some(explain) = &gateway_explain {
            for detail in explain.lines() {
                println!("      {detail}");
            }
        }
    }

    if failed {
        1
    } else {
        0
    }
}

/// Resolve the target once, from the same environment boot reads. Never creates the state directory:
/// `status` must be safe to run on a host where nothing has started yet.
pub fn target(home: PathBuf, engine_home: PathBuf) -> Target {
    // Resolved before the struct literal takes ownership of `home`.
    let engine_token_file = std::env::var("DUNED_ENGINE_TOKEN_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| crate::default_engine_token_file(&home));
    Target {
        home,
        engine_home,
        port: std::env::var("DUNED_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8788),
        browser_port: std::env::var("DUNED_BROWSER_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8790),
        public_host: std::env::var("DUNED_PUBLIC_HOST").unwrap_or_else(|_| "localhost".to_string()),
        engine_ws: std::env::var("DUNED_ENGINE_WS")
            .unwrap_or_else(|_| "ws://127.0.0.1:9121/api/ws".to_string()),
        engine_token_file,
    }
}

/// How many accounts this host has — read without creating anything.
///
/// `status` must be safe on a host where nothing has started yet, so this opens `bridge.db`
/// read-only, treats a missing file as "no account", and treats a database too old to have a `users`
/// table the same way. `None` means the file exists and could not be read (usually: another user
/// owns it), which is different from zero and is printed as such.
fn account_count(home: &Path) -> Option<i64> {
    let path = home.join("bridge.db");
    if !path.exists() {
        return Some(0);
    }
    let conn = rusqlite::Connection::open_with_flags(
        &path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    // A database from before accounts existed has no `users` table: that is a host with no account,
    // not a host whose accounts cannot be counted.
    let table: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'users'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    if table == 0 {
        return Some(0);
    }
    conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get::<_, i64>(0))
        .ok()
}

/// Paths as `duned` should discover them, without the side effects of boot.
pub fn resolve_paths() -> (PathBuf, PathBuf) {
    let home = crate::state_home();
    let engine_home = std::env::var("DUNED_ENGINE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| crate::default_engine_home(&home));
    (home, engine_home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn no_arguments_is_serve() {
        assert_eq!(parse(&[]).unwrap(), Command::Serve);
    }

    #[test]
    fn help_wins_and_takes_the_subcommand_as_topic() {
        assert_eq!(parse(&args("--help")).unwrap(), Command::Help(None));
        assert_eq!(parse(&args("-h")).unwrap(), Command::Help(None));
        assert_eq!(parse(&args("help")).unwrap(), Command::Help(None));
        assert_eq!(parse(&args("pair --help")).unwrap(), Command::Help(Some(Topic::Pair)));
        assert_eq!(parse(&args("help status")).unwrap(), Command::Help(Some(Topic::Status)));
        // `--help` before the subcommand, and help beats a version flag: nothing may boot.
        assert_eq!(parse(&args("--help pair")).unwrap(), Command::Help(Some(Topic::Pair)));
        assert_eq!(parse(&args("--version --help")).unwrap(), Command::Help(None));
    }

    #[test]
    fn version_still_works_alone_and_after_a_subcommand() {
        assert_eq!(parse(&args("--version")).unwrap(), Command::Version);
        assert_eq!(parse(&args("-V")).unwrap(), Command::Version);
        assert_eq!(parse(&args("version")).unwrap(), Command::Version);
    }

    #[test]
    fn pair_and_status_take_their_own_flags() {
        assert_eq!(
            parse(&args("pair")).unwrap(),
            Command::Pair { json: false, host: None }
        );
        assert_eq!(
            parse(&args("pair --json --host mac.ts.net")).unwrap(),
            Command::Pair { json: true, host: Some("mac.ts.net".to_string()) }
        );
        assert_eq!(
            parse(&args("pair --host=mac.ts.net")).unwrap(),
            Command::Pair { json: false, host: Some("mac.ts.net".to_string()) }
        );
        assert_eq!(
            parse(&args("status --json")).unwrap(),
            Command::Status { json: true }
        );
        assert_eq!(parse(&args("status")).unwrap(), Command::Status { json: false });
    }

    #[test]
    fn gateway_check_is_still_a_bare_flag() {
        assert_eq!(parse(&args("--gateway-check")).unwrap(), Command::GatewayCheck);
    }

    #[test]
    fn serve_is_the_bare_command_spelled_out() {
        assert_eq!(parse(&args("serve")).unwrap(), Command::Serve);
        assert_eq!(parse(&args("serve --gateway-check")).unwrap(), Command::GatewayCheck);
        assert!(parse(&args("serve --json")).is_err());
        assert!(parse(&args("serve --host mac.ts.net")).is_err());
    }

    #[test]
    fn healthcheck_is_a_word_of_its_own_and_takes_no_flags() {
        assert_eq!(parse(&args("healthcheck")).unwrap(), Command::Healthcheck);
        // The container calls it with no arguments, so anything else is a usage error rather than a
        // silent extra probe shape the image and the docs would have to keep in step.
        assert!(parse(&args("healthcheck --json")).is_err());
        assert!(parse(&args("healthcheck --host mac.ts.net")).is_err());
        assert!(parse(&args("healthcheck extra")).is_err());
        assert!(healthcheck_usage().contains("/v1/health"));
    }

    #[test]
    fn unknown_input_is_refused_with_a_pointer_to_help() {
        let err = parse(&args("frobnicate")).unwrap_err();
        assert!(err.contains("unknown command `frobnicate`"), "{err}");
        assert!(err.contains("duned --help"), "{err}");
        let err = parse(&args("--nope")).unwrap_err();
        assert!(err.contains("unknown flag `--nope`"), "{err}");
        assert!(parse(&args("pair --host")).is_err());
        assert!(parse(&args("pair extra")).is_err());
        assert!(parse(&args("pair --gateway-check")).is_err());
        assert!(parse(&args("status --host mac.ts.net")).is_err());
    }

    #[test]
    fn usage_names_every_command_and_never_boots() {
        let text = usage();
        for needle in ["duned pair", "duned status", "duned help", "--gateway-check", "--version", "DUNED_PORT"] {
            assert!(text.contains(needle), "usage is missing {needle:?}:\n{text}");
        }
        assert!(pair_usage().contains("duned user add"));
        assert!(status_usage().contains("--json"));
    }

    /// `duned pair` is gone, not broken: the sentence names the replacement and the exit is non-zero.
    #[test]
    fn pair_usage_says_pairing_was_removed() {
        let text = pair_usage();
        assert!(text.contains("retired"), "{text}");
        assert!(text.contains("duned user add"), "{text}");
        assert!(!text.contains("--json"), "there is no object to print any more: {text}");
    }

    #[test]
    fn a_host_that_only_resolves_on_this_machine_is_called_out() {
        for host in ["localhost", "LOCALHOST", " localhost ", "", "127.0.0.1", "::1", "[::1]"] {
            assert!(only_this_host(host), "{host:?} cannot be reached from another device");
        }
        for host in ["dune.example.ts.net", "mac-mini.local", "192.168.1.4"] {
            assert!(!only_this_host(host), "{host:?} is a real host name");
        }
    }

    #[test]
    fn a_ws_url_becomes_a_socket_address() {
        assert_eq!(socket_of("ws://127.0.0.1:9121/api/ws"), "127.0.0.1:9121");
        assert_eq!(socket_of("wss://engine.example/api/ws"), "engine.example:443");
        assert_eq!(socket_of("127.0.0.1:9121"), "127.0.0.1:9121");
    }
}
