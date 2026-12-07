# Installing a Dunebot host

The host is a machine that runs the bots. Dunebot installs one loopback service on it — **duned**,
a single Rust binary that signs accounts in, keeps each bot's binding and transcripts, spawns the
harness CLI per turn and serves the apps' `/v1` API. Nothing is exposed beyond `127.0.0.1`;
reachability is Tailscale's job.

| | |
|---|---|
| Main API | `127.0.0.1:8788` (`DUNED_PORT`) |
| Browser channel | `127.0.0.1:8790` (`DUNED_BROWSER_PORT`) — never publish this one |
| State | `/var/lib/duned` (0700) |
| Local bearer | `/var/lib/duned/local.token` (0600), minted on boot |
| Config | `/etc/dune/duned.env` |
| Unit | `/etc/systemd/system/duned.service` |

## Prerequisites

- **A harness CLI.** `opencode`, `omp`, `codex` or `dsh` installed and on the service account's
  `PATH`. Nothing else has to be running: the service spawns it per turn over ACP.
- **Linux with systemd**, or **macOS** with launchd. The installer needs `sudo` either way because it
  writes to `/opt`, `/etc` and `/var/lib`.
- **Tailscale is optional but recommended.** With it, the installer publishes the service on your
  tailnet so an app can reach it. Without it the service is reachable only from the host itself,
  which is enough to verify but not enough for a phone.
- `curl` (or `wget`) and `sha256sum`/`shasum`. Both are present on a stock Linux or macOS install.

Three requirements are worth stating plainly, because each one fails in a way that does not look like
a setup problem:

1. **The harness CLI must run as the service account.** The bot's home, its workspace and its
   transcripts are owned by that account; a CLI started as another user fails its first turn with a
   permission error that reads like missing data.
2. **State is one directory** (`/var/lib/duned`). Bots, accounts and devices live in it; deleting it
   is how you start over, and it is not a backup.
3. **One listener, no public port.** `duned` binds loopback and refuses anything else; the browser
   channel is a second loopback listener. Publishing is `tailscale serve`'s job.

## The one command

```bash
curl -fsSL https://github.com/macblizzard/dunebot-releases/releases/latest/download/install.sh | sudo sh
```

What it does, in order:

1. **Detects the platform** — Linux x86_64/aarch64 or macOS arm64/x86_64 — and refuses anything else
   with the supported list and the from-source alternative.
2. **Downloads the matching binary** from the newest release of the host service — the `duned-vX.Y.Z`
   tag series, which is separate from the apps' `v0.1.N` tags — plus `SHA256SUMS`, and verifies the
   **SHA-256 before installing**. A missing or mismatched entry aborts with nothing installed: the
   checksum is the whole trust anchor for a prebuilt binary.
3. **Installs** it to `/opt/dune/bin/duned`.
4. **Creates state** at `/var/lib/duned` (`0700`, owned by the service account).
5. **Writes `/etc/dune/duned.env`** with ports, the public host and the token path. An existing
   file is kept on upgrade, so ports and a chosen host name are never reset.
6. **Installs the systemd unit** from the installer's own template (Linux) or writes
   `/etc/dune/dev.dunebot.duned.plist` and prints the two launchd commands (macOS). It does not bootstrap
   a daemon behind your back.
7. **Publishes the service** with `tailscale serve --bg http://127.0.0.1:8788` — the serve root, so
   the sign-in URL carries no port — sets `DUNED_PUBLIC_HOST` to the node's MagicDNS name. It
   declines, naming the one command to run, only where it cannot act:
   no `tailscale`, the node is not logged in, or another service already owns the serve root. The
   last line of the install says which of those it is. `--no-serve` skips publishing.

Re-running the same command is the **upgrade** path: same paths, same state, new binary and unit,
service restarted.

## From the Mac app, without an administrator

The macOS app's sign-in screen asks where the host is first. **This Mac** installs the same
published binary without `sudo`, from the app:

1. it reads the newest `duned-v*` release and downloads `duned-darwin-arm64` (or `-x86_64`) and
   `SHA256SUMS`, and verifies the SHA-256 before touching anything;
2. it installs to `~/Library/Application Support/Dunebot/Host/bin/duned`, with state beside it in
   `.../Host/state` (`0700`);
3. it writes `~/Library/LaunchAgents/dev.dunebot.host.plist` and loads it with
   `launchctl bootstrap gui/$UID`, so the host starts at login and restarts if it exits.

Same loopback listener (`127.0.0.1:8788`), same sign-in. Nothing is published: reach other devices
with `tailscale serve --bg http://127.0.0.1:8788`, exactly as for a system install. The app installs
**duned only** — bots still need a harness CLI (`opencode`, `omp`, `codex` or `dsh`) on the Mac's
`PATH`. Uninstalling is `launchctl bootout gui/$UID/dev.dunebot.host` and deleting the folder.

**First boot.** The installer creates no account, on purpose. Open `http://127.0.0.1:8788/setup` (or
the tailnet address it printed) and the host asks for one screen: the username and password you will
sign in with, how the host is reached, and what it is called. That is the only time the wizard is
served — after it, `/setup` is a `404`. A headless host uses `duned user add <name>` instead; `duned
status` says which of the two is still pending. `docs/ACCOUNTS.md` §0 has the details, including why
there is no second run.

**Versions.** `duned` numbers itself (`0.2.x`) and moves only when `duned/src/` or its bundled
skills change — a client release does not bump it, and CI refuses a source change that leaves the
version alone (`Tools/check_duned_version_bump.py`). The apps keep their own `0.1.<run>`. So
`duned --version` on the host and the build number in the Mac's About panel are two different
numbers, and neither is stale when they differ.

## Prebuilt or from source

Prebuilt is the default and needs no toolchain. Build from source when the platform is not published,
when policy forbids running a downloaded binary, or when you are testing a change:

```bash
git clone https://github.com/macblizzard/dunebot
cd dunebot
sudo setup/install.sh --from-source
```

`--from-source` needs `cargo` (<https://rustup.rs>) and a C compiler — `cargo build --release
--locked` compiles the bundled SQLite. The card plugin is compiled in from
`setup/plugins/dune-genui`, so a build is self-contained.

## Options

Flags mirror environment variables, which matters when the script is piped into a shell.

| Flag | Env | Default | Meaning |
|---|---|---|---|
| `--from-source` | — | off | build with cargo instead of downloading |
| `--version TAG` | `DUNE_VERSION` | `latest` | host release to install: `duned-v0.2.0` (or `0.2.0`), or `latest` — which resolves the newest release of the host service, not the newest release of the apps |
| `--prefix DIR` | `DUNE_PREFIX` | `/opt/dune` | where the binary goes |
| `--state-dir DIR` | `DUNE_STATE` | `/var/lib/duned` | state directory (created `0700`) |
| `--user NAME` | `DUNE_USER` | current owner | account duned runs as |
| `--no-serve` | `DUNE_SERVE` | publish | do not publish with `tailscale serve` |
| `--uninstall` | — | — | remove the service, binary and config; keep state |
| `--purge` | — | — | with `--uninstall`: delete state too |

`DUNE_BASE_URL` points the download at
a mirror or a local directory of release assets; `DUNE_SRC` points `--from-source` at a checkout.
`DUNE_UNIT_DIR` overrides `/etc/systemd/system` (for tests and second instances).

Validation is deliberate: every path must be absolute and free of spaces and `..`, every port must
be 1–65535, and the published and browser ports must differ. All of it is checked before anything is
written.

## What is on disk

| Path | What |
|---|---|
| `/opt/dune/bin/duned` | the service binary |
| `/var/lib/duned/bridge.db` | devices, tickets, collections (SQLite) |
| `/var/lib/duned/bridge.salt` | per-host salt for refresh hashing (`0600`) |
| `/var/lib/duned/local.token` | the local bearer every CLI reads (`0600`, reminted each boot) |
| `/var/lib/duned/attachments/` | uploaded files |
| `/etc/dune/duned.env` | configuration, `0640`, read as an `EnvironmentFile` |
| `/etc/systemd/system/duned.service` | the unit (Linux) |
| `/etc/dune/dev.dunebot.duned.plist` | the launchd job to load (macOS) |
| `/var/lib/duned/data/` | what the bots share: `profiles/`, `skills/`, `cards/` |

The config file is environment variables only — duned has no config file of its own:

```sh
DUNED_HOME=/var/lib/duned
DUNED_PORT=8788
DUNED_BROWSER_PORT=8790
DUNED_DATA_HOME=/var/lib/duned/data
DUNED_PUBLIC_HOST=localhost
```

## Verify

```bash
# 1. alive (unauthenticated, intentionally says nothing else)
curl -fsS http://127.0.0.1:8788/v1/health
# {"status":"ok","protocol_version":…}

# 2. the local bearer exists and is private
sudo ls -l /var/lib/duned/local.token      # -rw-------  root
TOKEN=$(sudo cat /var/lib/duned/local.token)
curl -fsS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8788/v1/local-computers

# 3. no public listener
ss -ltnp | grep -E '8788|8790'               # both on 127.0.0.1 only
```

Then create the account:

```bash
duned user add mo    # prompts twice, echo off; never an argument, never printed back
```

That is the only way in. Open the app (or `https://<DUNED_PUBLIC_HOST>/app`) and sign in with the host's
address, `mo` and the password. There is no pairing code, QR or invite link; `/v1/pair/*` answers
`410 Gone` and `duned pair` is retired. A device paired before this change keeps working — its saved
refresh token still exchanges at `/v1/token`.

Every `/v1` route except `/v1/health` requires the local bearer (or an account session). Loopback is
not a substitute for it.

## Without Tailscale

duned binds `127.0.0.1` and refuses any other bind — a design invariant, not a default. With no
tailnet, install with `--no-serve` and put a TLS terminator with a real certificate (Caddy is least
work) in front of `127.0.0.1:8788`. A self-signed certificate will not work: the apps follow App
Transport Security and refuse it. Set `DUNED_PUBLIC_HOST` to the name the app dials, then restart
the service.

## Uninstall

```bash
curl -fsSL https://github.com/macblizzard/dunebot-releases/releases/latest/download/install.sh | sudo sh -s -- --uninstall
```

Stops and removes the unit, the binary, the config and the plugin. It also removes the `tailscale serve`
root mapping, but only when that root points at this install's port; a root another service owns is
left in place, and the command says so. **State is kept**, so paired devices survive a reinstall. Add
`--purge` to delete `/var/lib/duned` as well:

```bash
sudo setup/install.sh --uninstall --purge
```

## When the first install fails

| Symptom | Cause | Fix |
|---|---|---|
| `could not download …/duned-linux-aarch64` | the tag you pointed at carries no host binary — an app release (`v0.1.N`) never does; only `duned-v*` releases do | install from a `duned-v*` tag, or `--from-source` |
| `SHA256SUMS has no entry for …` | incomplete release | install a complete release, or build |
| `checksum mismatch` | corrupt download or a replaced asset | re-run once; if it repeats, do not install that release |
| `no harness on PATH` | the service account cannot see the CLI it was told to run | install it for that account, or name it in the bot's binding |
| `unsupported platform` | not one of the four targets | `--from-source` on that platform |
| a turn ends with `harness_refused` | the CLI refused at its own handshake (not signed in, unknown model) | the log names the CLI's sentence; sign in with `duned auth set` |
| cards answer `503` | an operator pointed `/v1/genui/plugin.js` at a missing bundle | remove `<data home>/plugins/dune-genui` so the compiled-in bundle serves |
| service restarts in a loop | port taken or state unreadable | `journalctl -u duned -n 80 --no-pager` |

The installer exits non-zero on any of these and never reports success for a host it did not finish
setting up.
