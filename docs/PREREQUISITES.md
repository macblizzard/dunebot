# Getting Dunebot running

From nothing to a paired app. Four steps, about five minutes after the engine is up.

> **Dunebot is an independent project.** It is not affiliated with, endorsed by, or supported by the
> maintainers of the agent engine it connects to, and it is not an official client of theirs. Please don't
> ask them for support with Dunebot, and don't assume a Dunebot problem is an engine problem until you have
> checked the logs on both sides.

## 1. The engine

Dunebot is a client and a host service for the **agent engine**, the runtime that holds your bots. The engine has to be installed and
working before anything here is useful, and its own documentation is the authority on installing it — follow
that, not this page.

What Dunebot needs from your engine install, once it is running:

- **a gateway** — the engine's WebSocket API, normally on loopback (`/api/ws`);
- **at least one bot** (a profile) — Dunebot lists them; an empty install shows an empty app;
- **a discoverable home** — an engine home whose `profiles/` directory is visible, because
  Dunebot reads each bot's `state.db`, `memories/`, `config.yaml` and `skills/` directly;
- **one gateway per engine home** — see [Requirements](#requirements) below.

## 2. Install duned

`duned` is the host service that fronts the engine for the apps: pairing, the conversation relay, the shared
computer, browser control, credentials, backups and routines.

```sh
curl -fsSL https://github.com/macblizzard/dunebot/releases/latest/download/install.sh | sudo sh
```

The script detects your platform, verifies the published SHA-256 of the binary it downloads, installs
`/opt/dunebot/bin/duned`, creates `/var/lib/duned`, writes `/etc/dunebot/duned.env`, installs and
starts the systemd unit, and publishes the service on your tailnet.

Refuse to pipe a script into a shell? Build it instead — same binary, your compiler:

```sh
git clone https://github.com/macblizzard/dunebot && cd dunebot
cargo build --release --locked --manifest-path duned/Cargo.toml
sudo install -m 0755 duned/target/release/duned /opt/dunebot/bin/duned
```

## 3. Reachability

`duned` listens on loopback only. The installer publishes it itself with `tailscale serve`, at the
serve root, once the service is up — so a finished install already has:

```
  serve: published http://127.0.0.1:8788 at the root
  ...
Pair a device:
  code  250240
  url   https://your-host.ts.net/?code=250240

Reachable at https://your-host.ts.net/ from your tailnet.
```

That is `serve` at the root — **no port in the URL**. Pairing links therefore look like
`https://your-host.ts.net/?code=…`, not `:8443`.

Two cases it cannot publish in, and the install's last line says which one happened:

- **no `tailscale` on the host**, or **the node is not logged in** — run, once, in that order:

  ```sh
  tailscale up
  tailscale serve --bg http://127.0.0.1:8788
  ```

- **the serve root already belongs to another service** — the installer names what owns it, leaves it
  alone, and prints the command that publishes beside it on a free https port.

`--no-serve` (or `DUNEBOT_SERVE=no`) skips publishing entirely, for a host fronted by Caddy or another
reverse proxy, and prints the command for when you want it.

## 4. Pair the app

Ask the host for a one-time code — `duned` mints it over loopback and prints the code, the URL to
open and a QR code the app can scan:

```sh
duned pair
```

```
pairing code  250240
expires       2026-11-21 20:31:33 +01:00 (10 min left)
pairing URL   https://your-host.ts.net/?code=250240

Scan with the Dunebot app's QR scanner:
[QR of the URL above]
```

Enter the code in Dunebot, open the pairing URL on a device on the same tailnet, or scan the QR. A code is single-use and
expires in ten minutes; run `duned pair` again for another. `--json` prints the route's object unchanged
for scripts (`duned pair --json | jq -r .code`), and `--host` overrides the name in the URL when
`DUNED_PUBLIC_HOST` is not the one you want to publish.

Prefer `curl`? It is the same route, and the local token is the bearer:

```sh
curl -s -X POST -H "Authorization: Bearer $(cat /var/lib/duned/local.token)" \
  http://127.0.0.1:8788/v1/pair/start
# {"code":"…","expires_at":1795289493.7,"host":"your-host.ts.net","protocol_version":1}
```

The device appears on the host immediately; `/v1/devices` lists it. If `duned pair` says the service is
not running, fix that first — `duned status` then names the half that is missing (service, engine, token
file, browser channel, gateway).

## Verify

```sh
curl -s http://127.0.0.1:8788/v1/health                  # the service answers
curl -s -o /dev/null -w '%{http_code}\n' \
  -H "Authorization: Bearer $(sudo cat /var/lib/duned/local.token)" \
  http://127.0.0.1:8788/v1/integrations                  # 200 with the token, 401 without
```

Then in the app: a bot list, and a conversation that opens. If the conversation hangs on "connecting", the
relay reached your engine and the engine refused the session — check the engine's log, not Dunebot's.

## Requirements

Three things that cause almost every setup problem:

1. **One gateway per engine home.** A second gateway bypasses the host lock and can double-fire routines
   against the same cron store. `duned --gateway-check` exits `75` when it sees a duplicate and names the
   process; treat that as "stop, fix this".
2. **`duned` and the engine must run as the same user.** Dunebot reads `state.db`, `memories/*.md`,
   `config.yaml` and `skills/` directly. Different users means permission errors that look like missing data.
3. **The `dune-genui` plugin ships with Dunebot**, not with the engine. The installer places it; a host without it
   answers `503` on `/v1/genui/plugin.js` and cards come up blank.

## Troubleshooting

See [Troubleshooting](TROUBLESHOOTING.md). The two failures worth knowing before you start:

- **401 on every call** — no bearer. `local.token` is minted at boot, `0600`, owner-only; if the bots run as a
  different user than the service, grant that one principal `0640` via `DUNED_LOCAL_TOKEN_GROUP`.
- **502 from the tailnet URL** — a leftover `:8443` mount from the old port scheme. Remove it with
  `tailscale serve --https=8443 off`; duned is published at serve-root, with no port.
