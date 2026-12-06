# Architecture

One host service, two apps.

```
┌───────────────┐   HTTPS on the tailnet (tailscale serve, real cert)   ┌───────────────┐
│  iOS / macOS  │ ────────────────────────────────────────────────────► │     duned     │
│  Dunebot app  │   Authorization: Bearer <session>  ·  SSE events      │  Rust, one    │
└──────┬────────┘ ◄──────────────────────────────────────────────────── └───────┬───────┘
       │                                                                         │ spawns, per turn
       │ local-computer channel (the Mac is the server)                          ▼
       │                                                                ┌───────────────────┐
       └───────────────────────────────────────────────────────────────►│ harness CLI (ACP) │
                                                                        │ opencode · omp …  │
                                                                        └───────────────────┘
```

## Components

| Piece | Where | Job |
|---|---|---|
| `Apps/DuneMobile` | iOS 17 | phone shell: bot list, conversations, approvals, voice |
| `Apps/DuneMac` | macOS 14 | three-pane desktop shell over the same packages |
| `Sources/DuneKit` | SwiftPM | HTTP client, SSE event model, message refs |
| `Sources/DuneRender` | SwiftPM | markdown → block model (tables, code, quotes) |
| `Sources/DuneUI` | SwiftPM | the design system and shared screens |
| `Sources/DuneAppKit` | SwiftPM | shared app state (`AppModel`, refresh, routing) |
| `Sources/DuneA2UI` | SwiftPM | the A2UI surface renderer |
| `Sources/DuneCards` | SwiftPM | the `::card` renderer (`card.v1`) |
| `duned/` | Rust | the host: accounts, devices, bots, conversations and turns, routines, attachments, browser, computer, voice |
| `setup/install.sh` | POSIX shell | installs the published `duned` binary (checksum-verified) or builds it |
| `setup/plugins/dune-genui` | JS bundle | the card plugin, compiled into `duned` |

The service contract — every route, every environment variable — is
[`DUNED.md`](DUNED.md); the mount points are the `.route(...)` calls in `duned/src/main.rs`.

## Why a host service at all

A coding-agent CLI runs on the owner's machine, one process per bot at a time, and knows nothing
about devices, accounts, attachments, schedules or a phone that reconnects. `duned` is that surface
and the supervisor: HTTP for everything durable, one SSE stream per open conversation for everything
live, and an ACP child per turn. **The apps depend on the protocol, not on the service**: `/v1/*`
with a session bearer is a contract; the process that serves it could move without the apps noticing.

## Auth flow

1. `POST /v1/account/login` with a username and password creates or signs in the owner's account and
   returns a session token; the password is argon2id (64 MiB, t=3, p=1) and only the token's hash is
   stored.
2. Every request presents `Authorization: Bearer <session>`; `require_device` checks it against the
   session row's hash and expiry.
3. `DELETE /v1/account/sessions/{id}` revokes one device; a revoked bearer fails on its next request.
4. A **local bearer** at `<state>/local.token` (`0600`, reminted each boot) is what the bundled CLIs
   and an operator on the host present to `/v1/*`. It never leaves the host.

Devices that paired before accounts existed keep working through `POST /v1/token` with their saved
refresh token; `/v1/pair/*` is retired and says so.

## The loopback invariant

duned binds `127.0.0.1` and refuses any other bind at startup. The browser channel is a second
listener on `127.0.0.1:8790`, carries no credential, and is never published. Exposure is
`tailscale serve`'s job: a real certificate, tailnet only. Nothing in this repo supports a public
listener.

## State

`<state>/bridge.db` holds accounts, sessions, the bot collection's documents and the transcript
rows; `<state>/data/` holds what the bots share (`profiles/`, `skills/`, `cards/`), and
`<state>/attachments/` holds uploaded files. Deleting the state forgets every device and every
account — the intended way to start over.
