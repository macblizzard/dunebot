# Computer use on your own Mac

The Dunebot app on a Mac can be the machine a bot runs commands on. Nothing listens on the Mac: no
SSH, no Remote Login, no inbound port. The app keeps one **outbound** socket to the host, and every
command arrives on it. This page is the host side of that: what the app registers with, what a
credential card is and where the value ends up, and what the bot-instruction install writes.

> **Not this page:** a host that runs its own bots also gives each one a computer *on the host* — an
> X desktop with a Chromium on it. That is [`BOT-COMPUTER.md`](BOT-COMPUTER.md); it shares the
> credential-card path below (a stored card is where a `browser/fill` value comes from) and nothing
> else.

It works on a host with **no engine**. A Dunebot host (`duned`) is the only server involved; nothing
here is a relay to an engine, and no engine RPC is called on any of the three paths below.

## 1. How a Mac registers

Settings → **Computer** → *Let bots use this computer*.

1. The app mints a **single-use socket ticket** at `POST /v1/token` with the credential it already
   holds — a paired device's refresh token in the body, or the account session as a bearer with an
   empty body (`{}`). The route accepts both: a bearer is read first, and a body without a device
   pair is "no pair presented", never a malformed request. Answer:
   `{"access_token": …, "ws_ticket": …, "expires_in": 300}`.
2. It dials `GET /v1/local-computers/ws?ticket=<ws_ticket>` (WebSocket upgrade). The host consumes the
   ticket, refuses a revoked computer with close code `4403`, and files the connection under the
   device the ticket was minted for.
3. The first frame must be the hello: `{"type": "hello", "name": "<machine name>"}`. That name is
   what the host's Computers list shows.
4. The socket then carries the host's commands (`execute`, `observe`, `act`, `file`, `browser`,
   `resume`) and the Mac's replies, plus `{"type":"ping"}`/`{"type":"pong"}` heartbeats in both
   directions.

The Mac re-dials on its own with exponential backoff (1 s doubling to 30 s), and re-verifies on wake
and on becoming active. A `4401` (ticket spent, expired or minted for an unknown device) mints a
fresh ticket and retries; a `4403` is the owner's revoke and stops the loop. Turning the switch back
on calls `POST /v1/local-computers/{device_id}/enable` first, so the bin is not a one-way door.

**The credential the app keeps** is the same one the rest of the window uses: one `HostCredential`
per host — the device pair's 300-second access token, or the account session presented as-is. The
`ws_ticket` is *not* a credential: it is spent by the one upgrade that carried it. Both the app's
HTTP routes and the ticket request are built from the address's own credential source, which is why
an account-signed-in Mac works here exactly like a paired one.

When the socket cannot come up, the Computer row says **which route** failed and repeats the host's
own sentence — `Could not get a socket ticket from the host (POST /v1/token): …` — rather than the
old *the host refused the sign-in*, which read as a wrong password.

## 2. What a credential card is, and where the value lives

A **card** is a question the host mints and the owner answers, in one shape used by three things: a
bot's secure entry (`ask_owner` with a secret), the Vault pane's "add a secret", and a sign-in
prompt.

- `POST /v1/credentials/cards` mints one: `{kind, site, fields, masked, store, submit, options, note,
  asked_by, expires_at}`. `ask_owner` mints them for a bot; the Vault panes mint a `store: true` one.
- `GET /v1/credentials/cards` lists what is pending — never a value, and never a `values` field.
- `POST /v1/credentials/cards/{id}/answer` is the owner's answer, `{"values": {"<field>": "…"}}`.
- `POST /v1/credentials/cards/{id}/cancel` withdraws it.
- `POST /v1/credentials/cards/{id}/consume` is how the caller that needs the secret collects it.

**Where the value goes** depends on `store`, and nowhere else:

| card | at answer time | afterwards |
|---|---|---|
| `store: true` (a vault entry) | written straight into the host's vault under `save_as` (or `<site>/<field>`), `0600`, and the card keeps only the **name** | `consume` answers with the name, never the value — a fill asks the vault for it |
| `store: false` (a bot's secret) | kept on the card, which is marked `answered` | the caller consumes it **once**: the card moves to `consumed` and `values` is cleared |

Either way the value is never returned to the app, never echoed in an answer, never in a log line and
never in the conversation — `view()` has no field it could travel in. Cards are a document in the
host's own store (`credentials:cards`), beside the vault; a `store` card's answer exists in the vault
and as a name on the card.

**A card that runs out** is not a maybe. The host checks `expires_at` at answer, read and consume:

- answering it marks the card `expired` (audited as `credentials.expired`) and answers `410` with
  `that card expired at 2026-11-30T20:13:14Z (886s ago); the value is unavailable`;
- a later `GET …/{id}` or `POST …/{id}/consume` answers the same sentence, so the bot that was
  waiting is told the value will never arrive instead of `nothing to collect yet`;
- the owner's pending list drops it, and the app shows `This card expired at 20:13 (886s ago). The
  bot has been told the value is unavailable.` — not *the card may have expired*.

Expiry is 900 s from mint (`ttl_seconds` on the create call can set it, clamped 30 s – 1 h); the
answer carries the absolute `expires_at`, which is what every surface counts down.

The web app is the same path, not a lookalike: `/app/cards` renders the same cards from the same
store, and its form submits into `credentials::answer` — the same expiry check, the same field filter,
the same vault write, the same audit record the apps' `…/answer` route calls.

## 3. What the bot-instruction install writes

Every bot on the host should know how to reach the Mac without being told. That is one skill,
`mac-local-computer`, written by the host itself — the templates and scripts are compiled into
`duned` (`duned/assets/agent-skills/`), so no engine, no Python package and no network is involved.

**Targets.** For every harness-backed bot (`$DUNE_HOME/bots/<bot>/binding.json` exists), the skill and
its siblings are written into that bot's own harness skills root:

```
$DUNE_HOME/bots/<bot>/harness/.claude/skills/<skill>/SKILL.md
```

That directory is the bot's `~/.claude/skills` — the harness child runs with `HOME` (and the XDG
roots) pointed at `$DUNE_HOME/bots/<bot>/harness`, so one bot's copy is unreadable by another. On a
host that also has an engine, the engine's shared root and every `profiles/*/skills` are targets too;
on a Dunebot host with no engine there are none of those, which is why the bot homes are the ones
that matter.

**Scripts.** `duned/assets/agent-skills/bin/*.py` are written to `$DUNE_HOME/bin/` (`0755`), and
`@@CLI@@` in the skill body is rendered to that path. A host that cannot write them reports the
skills that need the CLI as `no-cli` rather than writing a lie.

**When.** On every boot, on `POST /v1/local-computers/skill` (the Computer row's **Install** button),
and for a bot at the moment it is created — a bot made a minute after launch is not blind until the
next restart.

**Idempotent by content.** Identical content is left alone and reported `current`; a changed template
is written and the previous file kept as `SKILL.md.previous`; a skill the owner wrote under that name
is reported `foreign` and never overwritten. A platform the template excludes is `platform-skipped`,
not "missing".

**What the routes answer.** `GET /v1/local-computers/skill` reports the state without writing
anything; `POST` re-runs the install. Both answer the same shape, which is what the row reads:

```json
{
  "host": "macos", "version": "1.0.0", "cli": "/data/bin/local_computer.py",
  "present": true, "up_to_date": true, "installed_for": 3,
  "bots": [{"bot": "aria", "dir": "…/bots/aria/harness/.claude/skills", "state": "current"}],
  "written": 0, "current": 3, "failed": [], "scripts_written": 0,
  "targets": [{"profile": "bot:aria", "dir": "…", "written": 0, "current": 6, "failed": 0}]
}
```

`installed_for` is the number of **bots** whose own home took the skill — the Computer row shows
*Installed for 3 bots*. A directory the host could not read is listed in `errors` instead of being
counted as installed.

## Routes, in one place

| what | route | auth |
|---|---|---|
| mint a socket ticket (device pair, or session bearer with `{}`) | `POST /v1/token` | pair or bearer |
| the Mac's socket | `GET /v1/local-computers/ws?ticket=` | single-use ticket |
| list connected computers | `GET /v1/local-computers` | device |
| execute / observe / act / files / browser / resume | `POST /v1/local-computers/{device_id}/…` | device |
| revoke, and lift a revoke | `DELETE /v1/local-computers/{device_id}`, `POST …/enable` | device |
| skill status / install | `GET|POST /v1/local-computers/skill` | device |
| a credential card | `POST|GET /v1/credentials/cards`, `…/{id}/answer`, `…/cancel`, `…/consume` | device |
| the vault, by name | `GET /v1/vault`, `PATCH|DELETE /v1/vault/{name}` | device |

Every one of these is a `HostRoute` capability (`Sources/DuneKit/HostRoute.swift`) or a route the
routing table already declares as host-served; none of them falls back to an engine RPC.
