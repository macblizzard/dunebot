---
name: Dunebot-host
description: Install and run a Dunebot host (the native apps' backend) on a Linux or macOS box.
version: 2.0.0
author: Assistant
license: MIT
metadata:
  dunebot:
    tags: [install, hosting, tailscale, native-apps]
---

# Dunebot host

Dunebot is a self-hosted agent platform with native iOS/macOS apps. The apps talk to **duned** on
your host: one loopback HTTP service, a single Rust binary, that owns the bots and spawns a harness
CLI per turn. This skill installs it, creates the first account, and diagnoses it. Repo:
`github.com/macblizzard/dunebot`.

Contract and environment: [`docs/DUNED.md`](../docs/DUNED.md). Install reference and every flag:
[`docs/INSTALL.md`](../docs/INSTALL.md).

## Install (one command, as root)

```bash
curl -fsSL https://github.com/macblizzard/dunebot/releases/latest/download/install.sh | sudo sh
```

What it does — and what it deliberately does not:

1. Detects Linux x86_64/aarch64 or macOS arm64/x86_64 and refuses anything else with the supported
   list plus the from-source alternative.
2. Downloads the matching `duned` binary **plus `SHA256SUMS`, and verifies the SHA-256 before
   installing**. A missing or mismatched entry aborts with nothing installed.
3. Installs `/opt/dune/bin/duned`, state at `/var/lib/duned` (`0700`), and
   `/etc/dune/duned.env` (ports, public host, token path).
4. Installs the systemd unit (Linux) or writes the launchd plist and prints the two load commands
   (macOS). The service runs as the account that owns the bots' files — the harness CLI it spawns
   must run as the same user.
5. Publishes the service with `tailscale serve --bg http://127.0.0.1:8788` — the serve root, so
   the host address needs no port — sets `DUNED_PUBLIC_HOST` to the node's MagicDNS name, and prints the HTTPS host address. Only where it cannot act does it print the command instead: no `tailscale`,
   no logged-in node, or a serve root another service owns. `--no-serve` skips publishing.

`--from-source` builds with `cargo build --release --locked` from a checkout instead of downloading.

Re-running the same command is an **upgrade**: same paths, same state, new binary and unit.

Three requirements, each of which fails in a way that does not look like setup:

- **A harness CLI on the service account's `PATH`** (`opencode`, `omp`, `codex`, `dsh`), signed in.
  Without one every turn ends with the harness's own refusal in the host log.
- **The service account owns the bots' state** (`/var/lib/duned`): the CLI runs as that user.
- **Loopback only.** `duned` binds `127.0.0.1`; `tailscale serve` is the front door.

## Create the first account

Open `/setup` at the verified host address to create the owner account. On a headless host, run:

```bash
sudo DUNED_HOME=/var/lib/duned duned user add <name>
```

Sign in with the host address, username, and password. On an existing host, use the existing account.

## Verify

```bash
curl -fsS http://127.0.0.1:8788/v1/health                         # unauthenticated liveness
TOKEN=$(sudo cat /var/lib/duned/local.token)                   # 0600, minted on boot
curl -fsS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8788/v1/local-computers
curl -fsS "https://$(tailscale status --json | python3 -c 'import json,sys; print(json.load(sys.stdin)["Self"]["DNSName"].rstrip("."))')/v1/health"
```

A working install answers `{"status":"ok", …}` on both the loopback and the tailnet URL.

## Pitfalls (each of these cost real time on a live host)

- **The harness CLI must be on the service account's `PATH`.** A CLI that only the interactive shell
  can find fails every turn, with the failure in the host log rather than the app.
- **duned stays on loopback.** `DUNED_BIND` accepts only loopback values and the process refuses
  anything else; `tailscale serve` is the front door.
- **Do not publish `8790`.** That is the browser channel, it carries no credential, and it is
  loopback-only by design.
- **iOS needs a trusted cert.** A self-signed endpoint fails in the app; use `tailscale serve` (or a
  real domain + Caddy). Do not hand-edit ATS exceptions into the app.

## Uninstall

```bash
curl -fsSL https://github.com/macblizzard/dunebot/releases/latest/download/install.sh | sudo sh -s -- --uninstall
# add --purge to delete /var/lib/duned too
```

`--uninstall` stops and removes the unit, the binary and the config, and keeps state and
paired devices unless you add `--purge`. It also reminds you to take down the `tailscale serve`
mapping, which it never created.
