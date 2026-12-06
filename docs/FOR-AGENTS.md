# For agents — install a Dunebot host

You are reading this because someone handed you this repository and asked you to set it up. This file
is the whole job, in the order you should do it. Every command is copy-pasteable, every step has a
pass condition, and the failure playbook at the bottom covers what actually goes wrong.

**Dunebot is the host.** `duned`, a single Rust binary, owns the bots and the conversations, and
spawns a coding-agent CLI (a *harness* — opencode, omp, codex, dsh) per turn over ACP. The apps (iOS,
macOS, browser) talk only to duned's `/v1` API. There is no separate agent engine to install beside
it, and no pairing code to mint: a person signs in with an account on the host. Exposure is
`tailscale serve`'s job.

> `curl -fsS http://127.0.0.1:8788/v1/health` answers on a host that is already served — skip to
> [verify](#2-verify-before-you-tell-anyone-it-works). `8787` has **no listener** on a duned host,
> and a leftover `:8443` mount answers 502. The apps publish serve-root now.

## Who does what

| Step | Who |
|---|---|
| Install and verify duned on the host | **You** (root shell on the host) |
| Install a harness CLI and sign it in | **You** (or the human, if it needs their account) |
| Download and install the iOS/macOS apps | **The human** (you cannot install to their phone) |
| Create the owner account | The human (or you, headless) |

Your deliverable is: a host where `/v1/health` answers on both loopback and the tailnet URL, plus a
short handoff message with the app links and host sign-in address.

## 0. Confirm this host is the right one

```bash
id -u                                   # 0?  the installer needs root
uname -sm                               # Linux x86_64/aarch64 or Darwin arm64/x86_64
command -v tailscale && tailscale status --json | head -c 120   # BackendState "Running"?
command -v opencode || command -v omp || command -v codex || command -v dsh   # a harness CLI
```

If `tailscale status` reports `Stopped` or `NeedsLogin`, the user has to run `tailscale up` and
authenticate; do not attempt that for them. No Tailscale at all is workable, see
[No tailnet](#no-tailnet). No harness CLI is not fatal to the install, but every turn will fail
until one is on the service account's `PATH` and signed in — say so in the handoff.

## 1. Install

```bash
curl -fsSL https://github.com/macblizzard/dunebot/releases/latest/download/install.sh | sudo sh
```

If policy forbids piping a download into a shell, fetch and read it first — it is a single reviewable
POSIX shell file:

```bash
curl -fsSLO https://github.com/macblizzard/dunebot/releases/latest/download/install.sh
less install.sh
sudo sh install.sh
```

What it does, so you can reason about failures:

1. Maps the platform to one of four published assets and stops on anything else, naming the supported
   set and the `--from-source` alternative.
2. Downloads `duned-<platform>` **and `SHA256SUMS`**, and verifies the SHA-256 **before** installing.
   A missing entry or a mismatch aborts with nothing installed.
3. Installs `/opt/dune/bin/duned`, state at `/var/lib/duned` (`0700`), config at
   `/etc/dune/duned.env`, and `/etc/systemd/system/duned.service` (macOS: writes the plist and
   prints the `launchctl` commands; it does not bootstrap a daemon itself).
4. Publishes the service with `tailscale serve --bg http://127.0.0.1:8788` at the serve root, sets
   `DUNED_PUBLIC_HOST` to the node's MagicDNS name, and prints the HTTPS host address. It prints
   the command instead of running it only when it cannot: no `tailscale`, no logged-in node, or a
   serve root another service owns. `--no-serve` skips publishing.

Re-running it is the upgrade path. Nothing else on the host is modified. If the platform is not
published, or policy forbids a downloaded binary:

```bash
git clone https://github.com/macblizzard/dunebot && cd dunebot
sudo setup/install.sh --from-source      # needs cargo + a C compiler
```

Pass conditions: the script exits 0, and `duned --version` prints a version. A non-zero exit is
never "probably fine" — the message names the next command.

## 2. Verify before you tell anyone it works

```bash
curl -fsS http://127.0.0.1:8788/v1/health
curl -fsS "https://$(tailscale status --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["Self"]["DNSName"].rstrip("."))')/v1/health"
```

Both must answer `{"status":"ok", …}`. **Do not skip the HTTPS one.** A loopback-only pass is the
state that looks finished and is not: the app will fail to connect.

The local-computers check below requires the local bearer. It is a file the service
owns, so it is not in an app, not in a bot's config, and never pasted into chat:

```bash
TOKEN=$(sudo cat /var/lib/duned/local.token)     # 0600, reminted on every boot
curl -fsS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8788/v1/local-computers
```

Without it those routes answer `401`. Loopback is not a substitute for the bearer.

Then the two checks that catch the failures this service actually has:

```bash
sudo ss -ltnp | grep -E '8788|8790'     # both bound to 127.0.0.1, never 0.0.0.0
command -v opencode || command -v omp || command -v codex || command -v dsh
```

A harness CLI that only the interactive shell can find fails every turn, with the failure in the
host log rather than the app.

## 3. Create the first account

Open `/setup` at the verified host address to create the owner account. On a headless host, run:

```bash
sudo DUNED_HOME=/var/lib/duned duned user add <name>
```

Sign in with the host address, username, and password. On an existing host, use the existing account.

## 4. Hand over the apps

Send the human these, verbatim:

- **iOS** — install AltStore ([altstore.io](https://altstore.io)) or SideStore
  ([sidestore.io](https://sidestore.io)), then add this source in its *Sources* tab:
  `https://github.com/macblizzard/dunebot-releases/releases/latest/download/altstore.json`
  and install **Dunebot** from it. Unsigned builds need re-signing every ~7 days with a free Apple ID.
- **macOS** — download `Dunebot-macOS-<version>.dmg` from the [latest app release](https://github.com/macblizzard/dunebot-releases/releases/latest),
  open it, drag **Dunebot** onto the `Applications` shortcut, then right-click →
  **Open** → **Open**. If macOS still refuses:
  `xattr -dr com.apple.quarantine /Applications/Dunebot.app`.
- **The HTTPS host address**: `https://<host>.<tailnet>.ts.net` — the
  tailnet name `tailscale serve` publishes, with **no port**.

## Hard rules

- **Never bind duned to anything but loopback.** `DUNED_BIND` accepts only loopback values and
  the process refuses anything else; `tailscale serve` is the only front door. Do not open a firewall
  port and do not put it behind a public reverse proxy.
- **Never publish `8790`.** That is the browser channel; it carries no credential and is
  loopback-only by design. Only `8788` goes into `tailscale serve`.
- **The service account owns the bots' state.** The harness CLI duned spawns runs as that user; a
  different UID is a permission error at runtime, not at install time.
- **Never hand-edit App Transport Security exceptions into the apps.** The endpoint must have a real
  trusted certificate. Without Tailscale, a real domain + Caddy in front of `127.0.0.1:8788` is the
  supported shape.
- **Do not stop or reconfigure an existing tailnet service** to free a port. Choose another port in
  `/etc/dune/duned.env` instead.
- **Do not touch the user's bots.** Dunebot owns the bot directories it created; do not edit them by
  hand while the service runs.
- Copy no secrets into chat or logs. The local token stays in `/var/lib/duned/local.token`.

## Failure playbook

| Symptom | Cause | Fix |
|---|---|---|
| `curl: (7) Failed to connect` on `127.0.0.1:8787` | nothing listens there; duned is `8788` | `curl -fsS http://127.0.0.1:8788/v1/health`; `sudo ss -ltnp \| grep -E '8788\|8790'` |
| `401` from the authenticated verification route | no local bearer sent | `-H "Authorization: Bearer $(sudo cat /var/lib/duned/local.token)"`; restart the service if the file is missing |
| Installer: `unsupported platform` | not one of the four targets | `setup/install.sh --from-source` |
| Installer: `checksum mismatch` / `SHA256SUMS has no entry` | corrupt or incomplete release | re-run once; if it repeats, do not install that release — report it |
| App reaches `…:8443` and gets `502` | leftover mount from the old port scheme | `tailscale serve --https=8443 off`; duned publishes serve-root |
| Every turn ends with the harness's own refusal | no harness CLI on the service account's `PATH`, or not signed in | install the CLI, sign it in, restart `duned`; the refusal is in the host log |
| `tailscale serve` refused / permission denied | not root, or serve not enabled on the tailnet | run as root; `tailscale serve status`; check the tailnet policy allows serve |
| App connects nowhere, host is healthy | phone is not on the tailnet, or ATS rejects a self-signed cert | join the tailnet on the phone; use the `ts.net` name with the real cert |
| Sign-in rejected | incorrect account credentials | Check the username and password or reset the account with `duned user reset` on the host |
| iOS app stops launching after ~a week | free-Apple-ID signature expired | re-sign via AltStore/SideStore |

Full detail, including the exact log strings: [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md).

## No tailnet

duned binds loopback and only loopback. With no tailnet, terminate TLS yourself with a real
certificate in front of `127.0.0.1:8788` (Caddy is least work), and set `DUNED_PUBLIC_HOST` to the
name the apps dial:

```bash
sudo sed -i 's/^DUNED_PUBLIC_HOST=.*/DUNED_PUBLIC_HOST=dunebot.example.com/' /etc/dune/duned.env
sudo systemctl restart duned
```

Give the apps that URL. Self-signed certificates will be refused.

## Definition of done

- [ ] `systemctl is-active duned` reports `active` (or launchd: the job is loaded and running)
- [ ] `curl -fsS http://127.0.0.1:8788/v1/health` answers `{"status":"ok", …}`
- [ ] `curl -fsS https://<host>.<tailnet>.ts.net/v1/health` answers the same — no port
- [ ] A `/v1` route other than health answers with the bearer, not `401`
- [ ] A harness CLI is on the service account's `PATH` and signed in
- [ ] The owner has the host address and the first-account setup instructions
- [ ] The human has both app links and knows the ~7-day re-sign caveat on iOS
- [ ] You changed nothing else on the host

## Facts you can rely on

| | |
|---|---|
| Unit | `duned.service` (Linux); `dev.dunebot.duned` (macOS launchd) |
| Ports | `127.0.0.1:8788` main API (`DUNED_PORT`), `127.0.0.1:8790` browser channel (`DUNED_BROWSER_PORT`), published at serve-root |
| Credential | `/var/lib/duned/local.token` (`0600`), sent as `Authorization: Bearer …` for local CLI requests |
| Paths | `/opt/dune/bin/duned`, `/var/lib/duned` (state, SQLite, attachments, bots), `/etc/dune/duned.env` (`0640`) |
| Harness | one CLI per bot's binding: `opencode`, `omp`, `codex` or `dsh`, on the service account's `PATH` |
| Env knobs | `DUNE_VERSION`, `DUNE_BASE_URL`, `DUNE_PREFIX`, `DUNE_STATE`, `DUNE_CONF`, `DUNE_USER`, `DUNE_UNIT_DIR`, `DUNED_PORT`, `DUNED_BROWSER_PORT`, `DUNED_PUBLIC_HOST` |
| Uninstall | `… install.sh \| sudo sh -s -- --uninstall` (`--purge` also deletes state) |
| Health | `GET /v1/health` on the loopback and through the tailnet URL |

## Copy-paste prompt for the human

> Set up a Dunebot host on this machine. The repo is <https://github.com/macblizzard/dunebot>; read
> `docs/FOR-AGENTS.md` in it and follow it exactly: install duned, verify that `/v1/health` answers
> on both loopback and the tailnet URL, then give me the host address and the iOS/macOS install links.
> Do not change anything else on this host, and do not bind duned to a public interface.

## Where the rest lives

| | |
|---|---|
| [`INSTALL.md`](INSTALL.md) | every installer flag and environment variable, what lands on disk |
| [`DUNED.md`](DUNED.md) | the service contract: routes, state, ports, harness config |
| [`APPS.md`](APPS.md) | iOS and macOS install, first run, revocation |
| [`TROUBLESHOOTING.md`](TROUBLESHOOTING.md) | symptom → cause → fix, with real log strings |
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | the components, the account protocol, the loopback invariant |
| [`SECURITY.md`](SECURITY.md) | threat model, what is and is not protected |
| [`../setup/SKILL.md`](../setup/SKILL.md) | the same install as an agent skill, if your agent loads skills |
