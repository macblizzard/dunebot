# Security model and threat model

The client puts a phone on a host that can run shell commands, read a vault and edit files. The whole
security design is one sentence: **the tailnet is the wall, the device is the identity, and the client
can only answer questions the agent asks — never give itself permission.**

This document states the trust boundaries, the invariants that hold them up, the threats those
invariants are for, and the evidence (a test, or an explicit gap) for each one.

> **The Python bridge this document was first written about has been removed.** Its code lived in a
> `Bridge/` directory that is no longer in this repository. The host service now is `duned/`
> (Rust); its contract, its routes and its own tests are [`DUNED.md`](DUNED.md). §1's boundaries
> and §3's threats are the ones that hold today; §2 states the controls the current service is
> tested on.

Scope: `duned`, the service that runs on the host today, the `wss://` path into it, and the
approval semantics the client relies on. The Swift apps' own storage (a this-device-only Keychain
item, or a `0600` file on the unsigned Mac build) is described where it matters, but not audited
here.

## 1. Trust boundaries

```
┌── iPhone / Mac ─────────────┐
│ Ed25519 key in Keychain     │
│ refresh token in Keychain   │
│  ── 30 s WS ticket ─────────┼── wss ──► tailscale serve (serve-root, TLS 1.3)
└─────────────────────────────┘              │
                                             ▼
                                    127.0.0.1:8788  duned (Rust; loopback only, one auth gate,
                                                    audit)
                                             │
                                             ▼
                                    one ACP child per turn: opencode · omp · codex · dsh
                                    (stdio, no listening port; opt-in per bot)
```

The Mac build ships unsigned and has no keychain entitlement, so it keeps those same items in a
`0600` file under `~/Library/Application Support/Dunebot/`, excluded from backups; the phone uses the
Keychain alone.

| Boundary | Crossing it requires | What is on the other side |
|---|---|---|
| Public internet → tailnet | Tailscale identity + ACL | nothing (no public ingress exists) |
| Tailnet → duned | TLS to `tailscale serve`, then a **single-use 30 s ticket** or a session bearer | accounts, devices, bots, conversations, `/v1/*` |
| duned → harness child | ACP over stdio, one process per turn | the bot's own turn, under the service account |
| Harness → duned | a permission request or an `ask_owner` question | a human decision, routed to the owner's devices |
| App → duned | a session bearer or a single-use ticket | the routes that account or device owns |

Three consequences worth stating plainly:

- **A compromised device is a compromised *user*, not a compromised host.** No route runs a command
  on a device's behalf; the worst a stolen phone can do is drive the bots the owner could drive
  anyway, and answer approvals — which is why approvals are rendered, not auto-accepted.
- **A compromised host service is already root on the box.** Loopback-only, token-gated and audited,
  but it adds no privilege; the point is that it does not *widen* what an attacker on the host can do.
- **The tailnet is the outer wall.** Every control below assumes an attacker who is already on the
  tailnet or has stolen a device; controls that assume "nobody can reach the port" are marked as such.

## 2. Invariants, and where each one is enforced today

The controls are properties of `duned`, pinned by its own code and tests:

- **Loopback only.** The daemon refuses any bind but `127.0.0.1`/`::1` unless the container or the
  Tailscale overlay explicitly allows another address (`duned/src/main.rs`). The browser channel is
  a second loopback listener.
- **One gate for every authenticated route.** `routes::require_device` accepts the host's local
  token, a single-use ticket, a reusable access token, or an account session, and nothing else.
  An unknown, expired or spent token is refused `401` before the handler runs.
- **A ticket is single use.** The apps mint a fresh 30 s ticket per request; it is consumed on use
  and worthless afterwards.
- **The audit log has no field that can hold a payload.** `audit.rs` writes device, method, bytes,
  duration, direction, outcome and a reason, and validates every string against a token pattern; a
  credential pasted into a free-form field lands in the log as the word `invalid`.
- **A credential answers with its name, never its value.** Cards, vault reads and MCP-server
  listings return the key or the name; the value is written where it is used and never returned.

For the service that runs today the evidence is its own code and tests:

```bash
cd duned && cargo test                 # the unit and route tests, in duned/src
scripts/smoke-duned.sh                 # end-to-end: real HTTP against a running daemon, PASS per check
```

`scripts/smoke-duned.sh` is the end-to-end script listed in `docs/QA.md`; it drives live HTTP against
a state directory of its own. Where a number is quoted below, check it against `duned/src` before
quoting it.

## 3. Threat model

Format: **threat → what the attacker wants → control → residual risk**. The code named above is the
evidence; this table is the reasoning.

| # | Threat | Goal | Control | Residual risk |
|---|---|---|---|---|
| T1 | A host on the tailnet that was never signed in | drive a bot | every authenticated route needs a session bearer or a single-use ticket from `POST /v1/token`; an account needs the password | a tailnet member can still reach `/v1/health` and `/v1/push/icon/<profile>.png` (see the surface map) |
| T2 | Password guessing at `POST /v1/account/login` | get a session | argon2id (64 MiB, t=3, p=1) with a per-user and per-source gate (`accounts.rs`) | the gate is per address; a distributed attempt is bounded by the hash cost, not by a global counter |
| T3 | Stolen `bridge.db` (backup, misconfigured permissions, root on host) | mint tokens | every token is stored as a hash, never in plaintext | root on the host is game over regardless (A1) |
| T4 | Stolen session or refresh token (malware on the phone, backup extraction) | impersonate the device | the bearer is the credential and is checked on every request; revocation refuses the next one | see **G1**: no signed assertion. Mitigation today is revocation |
| T5 | Replay of a captured ticket | hijack a request | 30 s lifetime, consumed on first use; TLS prevents capture in transit | a ticket captured *from the phone's memory* within 30 s is usable once — that requires code execution on the device |
| T6 | Compromised app asks for more than the UI shows | shell access | no route runs a shell command for a caller; a prompt goes to the bot's own harness, and a destructive tool call still needs the approval the owner sees (T8) | a compromised app can still ask the bot to act, which is what a paired app is for |
| T7 | The bot's harness asks the owner for something it cannot render | stall the turn, or phish the user | an owner request is one of the typed methods (`approval`, `clarify`, `sudo`, `secret`, `vault.code`, `terminal.read`) and is rendered as a card; unknown kinds are refused | the human is the control |
| T8 | Approval fatigue / social engineering (the real risk) | get a destructive action approved | approvals are shown with tool + input + reason; **nothing auto-approves**; the client cannot widen permissions | the human is the control. Show the command, not just the tool name |
| T9 | Oversize upload / memory exhaustion | DoS the host | attachments are capped and documents are extracted with page, sheet and character bounds | many small requests are still work; no per-route rate limit and no bandwidth quota (**G2**) |
| T10 | Prompt text or tool output leaks into logs / journald / a bug report | read the user's data | `audit.rs` has no field for a payload and validates every free-form field against a token pattern; the request log records method and status, not bodies | an operator can raise the log level, which prints more about a request but never its body |
| T12 | Revoked (lost/stolen) session keeps acting | persist access | the token is refused on its next request and is not accepted for a new ticket | a request already in flight when the revoke lands completes |
| T13 | A second device forges an answer to an approval it never saw | approve something the user never saw | an answer is addressed to one owner request id in one turn's hub; a stale or wrong id answers `409 request_not_waiting` | the devices of one owner are one principal by design; there is no second authenticator |

Accepted risks (by design, not bugs):

- **A1** Anyone who is root on the host owns the bots; `duned` adds no privilege.
- **A2** Any signed-in device can read every bot's conversation. There is no per-bot ACL; the user
  model is "my devices, my bots".
- **A4** The tailnet ACL is not enforced by this code. If a device is on the tailnet and not blocked by
  ACLs, it can reach `/v1/health` and attempt claims (T2 covers the cost).

## 4. Gaps

Each is a real difference between the design and the implementation, with the impact and the fix.

**G1 — no proof-of-possession on the token exchange (medium).** `POST /v1/token` accepts
`{device_id, refresh_token}`; the Ed25519 key recorded at pairing is stored but never used to verify
a signed assertion. A stolen refresh token is therefore a bearer credential. *Fix:* sign
`{device_id, timestamp, nonce}` with the device key, verify with the stored public key, reject clock
skew > 60 s, and rate-limit per device. Until then, keep the refresh token in the Keychain with
`kSecAttrAccessibleWhenUnlockedThisDeviceOnly` and rely on revocation. The unsigned Mac build cannot
use the Keychain, so there it lives in the `0600` file described above.

**G2 — authenticated request budget (low).** Every authenticated `/v1` route now shares a
per-principal fixed-window limit, configurable with `DUNED_AUTH_REQUESTS_PER_MINUTE` (default 300 per
minute, accepted range 30–3600). A `429` response includes a retry delay. The host's own loopback token
is exempt, because it is a `0600` file that stands behind the scripts the daemon runs itself rather
than a credential that travels; the browser app's `/app` pages keep their own session gate and are not
counted here. This is a general request budget, not a per-route bandwidth limit; upload sizes and
expensive routes still need their own bounds.

## 5. Operating it

**Start** (systemd; the unit is written by `setup/install.sh`):

```bash
sudo systemctl start duned
tailscale serve --bg http://127.0.0.1:8788        # serve-root, no port
```

duned refuses any bind but loopback, and refuses a published port equal to the browser channel's.

**The container's tailnet profile** (`deploy/docker/compose.tailnet.yaml`) is this boundary done by
the sidecar instead of a published port: `duned` publishes nothing, the `tailscale serve` sidecar is
the only peer, and `DUNED_TRUST_PROXY=tailscale` makes the sign-in throttle key on the forwarded
client address rather than the sidecar's one address. The flag defaults off and changes nothing when
absent — it is set only by that overlay (`deploy/docker/README.md`, §4).

**Revoke a device:** `DELETE /v1/devices/{id}` (or the app's device list). Kills the refresh token and
any unused ticket, and every later request from it is refused. A revoke is the way to cut a device
off; it answers 404 for an id this host does not have, rather than the 200 it used to give a typo.

**Forget a revoked device:** `DELETE /v1/devices/{id}/revoked` (or `DELETE
/v1/account/sessions/{id}/revoked` for a signed-in phone, whose device list is the sessions list).
This is the second step and only the second step: the row, its session, its uploaded files and its
banner target go in one transaction, and any access token still in memory for it goes too. A device
that still has access is refused — revoke it first — so a mis-tap cannot lock a device out and erase
the evidence in one go.

**Read the audit log:** one JSON object per line, written beside `bridge.db` in the state directory.
Fields: `ts, event, device, method, bytes, duration_ms, direction, outcome, reason, close_code`. Event
names are a closed set (`duned/src/audit.rs`), so a typo fails a test instead of shipping silently.
Look for `ticket_rejected`, `client_request_rejected`, `server_request_declined` and `frame_too_large`
— those are the four signals that something is probing the host.

**Incident: a device is compromised.** Revoke it, check the audit for requests from that `device`
around the compromise window, and review which approvals were answered in that window — the host
records that an approval was answered, never what the prompt said.

## 6. What is deliberately absent

No telemetry, no cloud relay, no public ingress, no second copy of your data, no
"danger-full-access" default, no auto-approve, no per-device passwords, and no way for the client to
escalate its own permissions. duned is a single Rust binary small enough to read in an afternoon,
which is the point.


## Surface map: what is reachable without a device ticket

Every `/v1/**` route consumes a **single-use 30 s ticket** in `Authorization: Bearer …`, except the
handful below. They are unauthenticated on purpose and bounded on purpose; anything added here needs
the same reasoning written next to it.

| Route | Why it is open | What it is bounded by |
|---|---|---|
| `GET /v1/health` | liveness for the installer and `duned healthcheck` | returns `{status, protocol_version}` only — no device count, no version of anything else |
| `POST /v1/account/login` | the owner signs in | argon2id verification, a per-user and per-source gate, and `429` with `Retry-After` at the limit |
| `POST /v1/token` | trades a device refresh token or a session bearer for a ticket | a SHA-256 match against `device_id` + token, or an account session; refused for a revoked device |
| `GET /v1/push/icon/{profile}.png` | Bark fetches the image itself and holds no credential | only a bot's *face* and whether that bot exists; the profile name is `^[a-z0-9][a-z0-9_-]{0,63}$` |
| `WS /v1/display/ws` | noVNC cannot set a header on its socket | accepts, *then* redeems a single-use 60 s display ticket and re-checks the device; a bad ticket closes `4401` |

`POST /v1/bots/{profile}/message` is different again: it takes **no ticket**, because it is an
operator command for the agent on the host, and it is refused `404` for any caller that arrived
through a proxy (the same loopback rule as the other on-host routes). Its optional `attachments` changed nothing
about that: they are bytes in the body under a name that must be a single path component, the
extracted text is appended to the same message, and there is no field that names a file on disk.

`POST /v1/office/extract` takes a device ticket, **or** no credential at all on direct loopback (a
bot on this host asking about a document). It is a converter, not a reader of the filesystem: the
filename header is reduced to a label (`../../etc/passwd` → `passwd`), nothing is opened by name, and
the answer is text bounded at 8 MiB in and 24 000 characters out. It therefore adds no reach a
`prompt.submit` does not already have — a paired device can ask its own bot to read the same file —
and an unauthenticated caller from anywhere but loopback gets the same `404 not found` as an unknown
route.

The host's own reading of an `@file:` reference follows the same rule: it is resolved against the
bot's profile directory only (absolute, canonicalised, and left untouched when it lands anywhere
else), the bytes are capped, and the reference itself is never rewritten — so the only file the host
reads on a device's behalf is a document inside that bot's own profiles, which is the file the same
device just sent.

## Known residual risks (2026-11 audit)

Written down because each is a real gap that is *not* hidden by the route list:

- **The Bark relay endpoint is device-supplied.** Registration and every delivery resolve the host,
  reject private/reserved addresses by default, pin the resolved addresses for the request, and refuse
  redirects. Owners who deliberately run Bark on a private network can opt in with
  `DUNED_ALLOW_PRIVATE_BARK=1`; that restores the SSRF reach for those relay requests, so set it only
  when paired devices are trusted. Other authenticated routes are not subject to this opt-in.
- **`access_token` is reusable until it expires.** `POST /v1/token` returns an access token (300 s by
  default) as well as the single-use `ws_ticket`, and `require_device` accepts it without spending
  it. The apps use the ticket; a long-lived caller may use the access token. A leaked one works
  until it expires or the device is revoked.
- **Two processes on the same state are not coordinated.** The store takes an in-process lock and
  publishes with an atomic rename, which covers the one service a host runs. A second `duned`
  pointed at the same state directory (`/var/lib/duned`) is unsupported.

## Bot-to-bot messages

`POST /v1/bots/{profile}/message` lets the agent on the host speak into another bot's chat, in the
session the apps open. It is **loopback only** (off-host it answers 404, like any unknown route), it
mints no ticket and writes no device row, and it refuses a profile with no stored conversation
rather than creating one nobody can find. The audit log records the pair and whether a reply came
back — never the words, which are the owner's conversation. A paired device does not need this
route: it types into the chat itself, and letting a phone impersonate another bot would hand it a
privilege it has no use for.

## Threat model, stated plainly (2026-11 audit)

Three things this host does *not* defend against, written down because a reader of the route list
could otherwise conclude the opposite:

- **A signed-in device is a root-equivalent credential.** No route runs a shell command for a caller,
  but a prompt reaches the bot's own harness, whose tool loop can run commands — including
  approvals, which `duned` routes back to the device that submitted the prompt. Treat a device
  ticket like an SSH key to the host, not like a scoped API key. The smallest real fix is a
  host-side confirmation for `approval`/`sudo`; until then, revoke a device you no longer control
  immediately.
- **The Ed25519 key is recorded, not verified.** A pairing claim stored the device's public key, and
  `/v1/token` exchanges the refresh token without a challenge, so the key proves nothing today: a
  stolen refresh token is usable from any host. Either implement nonce + signature on `/v1/token`,
  or treat the refresh token as the whole credential (which is what the code does).
- **Device revocation is a shared secret's power.** Any signed-in device can revoke any other. That adds
  no reach a ticket does not already have (see the first point) — it is listed so nobody mistakes the
  device list for an authorisation boundary.

## Bot management (paired device)

A signed-in device can create, disable and delete bots, and rewrite any bot's persona and
instruction documents. This is a deliberate widening of the device's reach, and it is small in
practice because such a device is already root-equivalent (see the threat model above). What the new
verbs add is *authority over other bots*, not reach outside the host.

- **The persona** is written through `PUT /v1/bots/{bot}/instructions/persona` and capped at 32 KiB
  (`binding::MAX_PERSONA_BYTES`); a named document is capped at 64 KiB. A persona is injected into
  every turn of that bot, so an accidental megabyte paste would be paid for on every message it ever
  answers.
- **Disable** marks the bot disabled in the service's own documents store (`bots_disabled` in
  `/var/lib/duned/bridge.db`), and a disabled bot refuses `POST /v1/bots/{profile}/message`:
  otherwise another bot could make a disabled bot answer. It does **not** yet stop that bot's
  scheduled jobs — that is the next piece of the routines work, and until it lands a disabled bot's
  routines still fire.
- **Delete** archives the profile to `/var/lib/duned/deleted-bots` first, then removes the
  directory itself and refuses to report success if the directory is still there. The archive is a
  mistake-catcher, not a backup contract.
- `duned` runs under `ProtectSystem=strict` with `/var/lib/duned` as its only `ReadWritePaths`
  entry and `ProtectHome=no`, because a bot's harness home is under the service account's home by
  default (`deploy/duned.service`). A write into a profile — a restored SOUL.md, a bot's skill —
  lands there as that same UID.

## A bot's MCP servers: `env` and `header` values are write-only

MCP servers a bot is given can carry credentials: `env` for a `stdio` entry, `headers` for an
`http` one. They go in with the request and are **written where they are needed and answered
never** — `POST /v1/bots/{bot}/mcp-servers` (`duned/src/bot_mcp.rs`) accepts them, the bot's own
`mcp-servers.json` holds them, and every response carries the key **names** (`env_keys`,
`header_keys`) and no value: the create, the list, the switch, the delete, and every refusal, which
names the key and the rule instead of what was typed into it. There is no field on either app a value
could be decoded into, so a sheet can say *"1 key set: TOKEN"* and cannot print the token.

The values live in `bots/{bot}/harness/mcp-servers.json` (`0600`, atomic write, beside the binding)
and are reproduced in exactly one place: the ACP `session/new` entry handed to the bot's own child
process, which is the process that has to hold them. That is deliberate — a credential an MCP server
is never given is not a credential — and it is the reason the file is 0600 and the answer is not.
A value is refused rather than truncated when it is too long (> 8 KiB), when its key is not a name
this host can hand a child (`TOKEN`, not `not a key`), and when a header value spans more than one
line. Secrets in a bot's store are not this document's only boundary, but they are the one this route
touches, so the rule is stated here: **in, never out.**

## Bot computer (shared desktop)

One headless desktop serves every bot on the host, on purpose: one Xvnc, one Chromium user-data-dir,
one control lease. The consequences, stated rather than implied:

- **Logins are shared.** A site signed into during a takeover is signed in for every bot on that
  host, and in every later session until the site expires it. That is the feature; it also means a
  bot can act on any site you signed in to.
- **The lease is a tool-level fence, not an OS one.** While a human holds it, `computer_use` and the
  browser tools are refused (`human_has_control`), but a process the agent starts by hand against
  the published `DISPLAY` is inside the documented same-user boundary.
- **The viewer path.** `/v1/display/*` is device-authenticated with the same single-use ticket as
  every other route; `observe` mints a display ticket (60 s, single use, bound to device + profile)
  and holds it inside the process. The socket carries its ticket in the query
  string because noVNC cannot set a header — the same trade-off the dashboard makes, with the same
  one-minute lifetime. Revoking a device closes an open viewer.
- **Audit** records `display_open` / `display_close` with device, profile, close code and byte
  count — never frame content, because a screen shows passwords.
