# Getting Dunebot running

From nothing to a signed-in app. Four steps, about five minutes on a host that meets the two
prerequisites below.

## 1. Prerequisites

Dunebot is self-hosted: the host service and the apps run on **your** machine and talk to **your**
coding-agent CLI. Two things must exist before the installer is useful:

- **a harness CLI on the host** — `opencode`, `omp`, `codex` or `dsh`, installed and signed in. The
  service spawns it per turn over ACP; without one, bots exist but no turn can start. Sign a provider
  in with `duned auth set DRIVER PROVIDER` (the key is read from stdin, never an argument).
- **a way for the apps to reach the host** — `tailscale` on the host and logged in, which the
  installer publishes at the serve root (`tailscale serve`), or your own reverse proxy (`--no-serve`).

## 2. Install duned

`duned` is the host: account sign-in, bots and their conversations, one ACP child per turn, the
shared computer, browser control, credentials, backups and routines.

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
half that is missing (service, token file, browser channel, devices).

## Verify

```sh
curl -s http://127.0.0.1:8788/v1/health                  # the service answers
curl -s -o /dev/null -w '%{http_code}\n' \
  -H "Authorization: Bearer $(sudo cat /var/lib/duned/local.token)" \
  http://127.0.0.1:8788/v1/integrations                  # 200 with the token, 401 without
```

Then in the app: a bot list, and a conversation that opens. If a turn never starts, the host log
names the harness's own refusal — a CLI that is not installed, or not signed in.

## Requirements

Three things that cause almost every setup problem:

1. **The harness CLI must run as the service user**, on that user's `PATH`. The bot's home, its
   workspace and its transcripts are all owned by the service; a CLI started as a different user
   cannot read them, and the turn fails with a permission error that looks like missing data.
2. **State lives in one directory** (`/var/lib/duned` on a package install). Deleting it forgets
   every account and every device — that is the way to start over, and it is not a backup.
3. **One listener, no public port.** duned binds loopback and the browser channel is a second
   loopback listener; `tailscale serve` (or your proxy) is the only thing exposed.

## Troubleshooting

See [Troubleshooting](TROUBLESHOOTING.md). The two failures worth knowing before you start:

- **401 on every call** — no bearer. `local.token` is minted at boot, `0600`, owner-only; if the bots run as a
  different user than the service, grant that one principal `0640` via `DUNED_LOCAL_TOKEN_GROUP`.
- **502 from the tailnet URL** — a leftover `:8443` mount from the old port scheme. Remove it with
  `tailscale serve --https=8443 off`; duned is published at serve-root, with no port.
