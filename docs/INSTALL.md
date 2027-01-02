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

- **Docker, for the full host.** One container (`ghcr.io/macblizzard/dunebot:full`) carries duned,
  the four harnesses, the bot desktop and the bot browser. It needs Docker with **Linux containers**,
  **2 GB of memory for Docker** (4 GB for more than one bot), about **3 GB free** on the Docker data
  root, and **port 8788 free**. `setup/install-container.sh` checks that list and the macOS app's
  **This Mac** install checks it too, before either downloads anything.
- **Bare-binary install only:** a harness CLI (`opencode`, `omp`, `codex` or `dsh`) on the service
  account's `PATH`. Nothing else has to be running: the service spawns it per turn over ACP. The
  container already has all four.
- **Bare-binary install only:** **Linux with systemd**, or **macOS** with launchd. The installer
  needs `sudo` either way because it writes to `/opt`, `/etc` and `/var/lib`.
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
   checksum is the whole trust anchor for a prebuilt binary. It walks up to five pages of the release
   listing, because a day of app builds can fill the first page — the same rule the daemon's updater
   follows, so install and upgrade agree on which release is newest. `--version` pins one instead.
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

## From the Mac app, one container

The macOS app's sign-in screen asks where the host is first. **This Mac** installs the same container
the server installer runs — not a smaller macOS build:

1. it checks Docker before downloading anything: CLI present, daemon running, Linux containers,
   arm64/amd64, **2 GB of Docker memory**, **4 GB free disk**, and **port 8788** free. A missing or
   unusable runtime is a sentence with the thing to change, not a failed download;
2. it pulls `ghcr.io/macblizzard/dunebot:full` (about **1.1 GB**);
3. it starts one container, `dunebot-local`, with `--restart unless-stopped`, published on
   `127.0.0.1:8788` only, its state in the `dunebot-local-data` volume.

Inside that image are duned, the four harnesses at the image's pins, the Xvfb/x11vnc bot desktop and
the Chromium the bots drive over CDP — so the bot computer and the bot browser work on the Mac exactly
as on a Linux host, and Settings → Harness → Update works for the same reason: inside the container
this *is* a Linux host. Docker starts it again at login.

Requirements, shown in the app before the press: **Docker Desktop with Linux containers**, 2 GB of
memory for Docker (4 GB for more than one bot), about 3 GB of free disk, port 8788 free. Nothing needs
an administrator password, and nothing is published beyond loopback — reach other devices with
`tailscale serve`, as usual. Uninstalling is `docker rm -f dunebot-local` and
`docker volume rm dunebot-local-data`.

**First boot.** The installer creates no account, on purpose. Open `http://127.0.0.1:8788/setup` (or
the tailnet address it printed) and the host asks for one screen: the username and password you will
sign in with, how the host is reached, and what it is called. That is the only time the wizard is
served — after it, `/setup` is a `404`. A headless host uses `duned user add <name>` instead; `duned
status` says which of the two is still pending. `docs/ACCOUNTS.md` §0 has the details, including why
there is no second run.

**Versions.** As of 2 Jan 2027, the latest published `duned` release is **0.11.75** (host image ships pywinrm by default, readable Bark reply previews with delivery-confirmed retries, and desktop/browser child-process reaping). It moves only
when `duned/src/` or its bundled skills change — a client release does not bump it, and CI refuses a
source change that leaves the version alone (`Tools/check_duned_version_bump.py`). The macOS and iOS
apps track separately. The current published **iOS app is 0.1.876 (build 876)**; the current
published **macOS app is 0.1.848 (build 848)** — this cut changed only the phone app (visible secret editing, confirmed other-device cleanup, and quote selection preserved through Cancel and send; includes the unread
count in the back pill, full tool-call details modal, anchored attachment menus and the earlier
0.1.865–0.1.866 frosted header, attachments/outbox and draft-protection work).
The web app ships with `duned` and has no separate version. So `duned --version` on the host and the
app build number are different numbers by design.
[Host and web release](https://github.com/macblizzard/dunebot-releases/releases/tag/duned-v0.11.75) ·
[iOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.876) ·
[macOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.848) ·
[All releases](https://github.com/macblizzard/dunebot-releases/releases).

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
`setup/plugins/dune-genui`, so a build is self-contained. The installer follows Cargo's output path when `CARGO_TARGET_DIR` or `CARGO_BUILD_TARGET` is set, including `host-tuple` and custom JSON targets.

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
