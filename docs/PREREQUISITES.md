# Getting Dunebot running

From nothing to a signed-in app. Four steps, about five minutes after the engine is up.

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

`duned` is the host service that fronts the engine for the apps: account sign-in, the conversation relay, the shared
computer, browser control, credentials, backups and routines.

```sh
curl -fsSL https://github.com/macblizzard/dunebot/releases/latest/download/install.sh | sudo sh
```

The script detects your platform, verifies the published SHA-256 of the binary it downloads, installs
`/opt/dune/bin/duned`, creates `/var/lib/duned`, writes `/etc/dune/duned.env`, installs and
starts the systemd unit, and publishes the service on your tailnet.

Refuse to pipe a script into a shell? Build it instead — same binary, your compiler:

```sh
git clone https://github.com/macblizzard/dunebot && cd dunebot
cargo build --release --locked --manifest-path duned/Cargo.toml
sudo install -m 0755 duned/target/release/duned /opt/dune/bin/duned
```

## 3. Reachability

`duned` listens on loopback only. The installer publishes it itself with `tailscale serve`, at the
serve root, once the service is up — so a finished install already has:

```
  serve: published http://127.0.0.1:8788 at the root
  ...

Reachable at https://your-host.ts.net/ from your tailnet.
```

That is `serve` at the root — **no port in the URL**. The sign-in address is therefore
`https://your-host.ts.net`, not `:8443`.

Two cases it cannot publish in, and the install's last line says which one happened:

- **no `tailscale` on the host**, or **the node is not logged in** — run, once, in that order:

  ```sh
  tailscale up
  tailscale serve --bg http://127.0.0.1:8788
  ```

- **the serve root already belongs to another service** — the installer names what owns it, leaves it
  alone, and prints the command that publishes beside it on a free https port.

`--no-serve` (or `DUNE_SERVE=no`) skips publishing entirely, for a host fronted by Caddy or another
reverse proxy, and prints the command for when you want it.

## 4. Create the account and sign in

There is **one way in**: a username and a password. Create the first account on the host — it prompts
twice with echo off, and it never prints the password:

```sh
duned user add mo
```

```
Password for mo:
Repeat:
created user "mo"
```

Open the app (or `https://your-host.ts.net/app`) and sign in with the host's address, `mo` and that
password. There is no pairing code, QR or invite link to mint: `duned pair` is retired and says so,
and `/v1/pair/*` answers `410 Gone`. A device paired before this change keeps working — its saved
refresh token still exchanges at `/v1/token`.

If `duned user add` cannot reach the state directory, fix that first — `duned status` then names the
half that is missing (service, engine, token file, browser channel, gateway).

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
