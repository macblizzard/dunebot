# Recorded gateway fixtures (M0)

Captured on 5 Nov 2026 from a real `tui_gateway` process
(`python -m tui_gateway.entry`, Hermes Agent **v0.22.6**, `/usr/local/lib/hermes-agent`) over stdio,
in a throwaway `HERMES_HOME`. These are observed bytes, not documentation — where they disagree with
the docs, **the fixtures win**, and this file records the disagreement.

Recorder: `Tools/record_fixtures.py` (same script shape; drives the gateway and appends every frame).

## 1. The event envelope (important)

The docs describe events as `message.delta`, `tool.start`, … — but on the wire every event arrives
as a notification whose **method is `event`**, with the real name inside `params.type`:

```json
{"jsonrpc":"2.0","method":"event","params":{"type":"gateway.ready","payload":{…}}}
```

Consequences for `DuneKit`:

- `JSONRPCCodec` must keep decoding the notification method (`event`) — it does.
- The event model must unwrap **two** levels: `params.type` (name) and `params.payload` (body).
- A client that switches on `method == "message.delta"` will never fire. This is exactly the bug
  fixtures exist to prevent.

## 2. `client.capabilities` is mandatory, and its answer is a contract

Request:

```json
{"jsonrpc":"2.0","id":2,"method":"client.capabilities","params":{"server_requests":true}}
```

Response (observed, full list):

```json
{"result":{"server_requests":["approval","clarify","display.install.sudo","preview.act",
"preview.read","secret","setup_beat","sudo","terminal.read","theme.apply","theme.pick","tour",
"vault.code","vault.save_login","vault.unlock_prompt","window.read"],
"declines_not_shown":true,"canonical_clarify_batch":true}}
```

So the six methods we must implement in v1 are a subset: `approval`, `clarify`, `sudo`, `secret`,
`vault.code`, `terminal.read`. The rest can be answered `-32601` and the agent fails fast.

## 3. The unknown-method answer

```json
{"jsonrpc":"2.0","id":4,"error":{"code":-32601,"message":"unknown method: no.such.method — not available on this Hermes backend"}}
```

Codes confirmed: **-32601** unknown method, **-32700** parse error (from `entry.py`),
**-32000** handler crash, and the engine's own **4009 session busy / 4004 / 4018 / 4029 / 4033** family for
rewind safety.

## 4. `session.list` can be slow or silent — timeouts are mandatory

`session.list {limit:5}` produced **no response frame at all** within the 60 s probe window on a cold,
unconfigured profile, while `ping`, `client.capabilities`, `gateway.capabilities` and the error case
all answered immediately. Two lessons:

1. Every call needs a **timeout** (recommend 30 s default, 120 s for `session.list` on first attach),
   surfacing a retry affordance instead of a spinner forever.
2. Never treat "no reply" as "empty list" — an empty list is an explicit `result`, absence is not.

## 5. Startup ordering

`gateway.ready` is written **before** any request is read. A client that sends frames before receiving
`gateway.ready` is fine (the loop is already reading), but `client.capabilities` must be sent once
per connection *after* ready, before any prompt that could raise an approval.

---

## 6. The approval contract (from the engine's source, not from a recording)

Source of truth: `tui_gateway/server.py::_approval_request_payload` and `_emit_approval_request`
(the engine, v0.22.6). See `fixtures/approval.ndjson`. This closes QA finding #5 ("approval payload
shapes unverified") — the shapes are now read from the code that builds them.

**The frame** (`srq-<12 hex>` is the real id format, not `srq-7`):

```json
{"jsonrpc":"2.0","id":"srq-9f2c1a4b77e0","method":"approval","params":{
  "request_id":"apr-73","command":"rsync -a --delete ...","description":"--delete removes 1 file",
  "choices":["once","session","always","deny"],"allow_session":true,"allow_permanent":true}}
```

**`choices` is server-computed, ordered, and authoritative.** The builder starts at `["once"]`, appends
`"session"` unless `smart_denied` or `allow_session is False`, appends `"always"` unless
`allow_permanent is False`, then always appends `"deny"`. Therefore:

- the client must render one button per entry in `params.choices` — **never a hardcoded
  Allow once / Always / Deny triple**. A smart-denied command legitimately offers only two choices.
- the client must not invent labels for choices it does not know; show the raw token.

**The answer** is `{"choice": <one of params.choices>, "all": <bool>}`; `all: true` resolves every
queued approval of the same shape at once.

**Not answering is not denying.** If the client replies `-32601` (or never replies), the engine
*withdraws* the queue entry and tells the agent "the attached client cannot answer approval requests
(update the Dunebot app)". A withdrawal is not consent and not refusal. The UI must therefore keep
three visually distinct outcomes: **allowed**, **denied**, **withdrawn/expired** — never render a
withdrawal as a deny.

**`command` and `description` arrive redacted** (`_redact_approval_command`), because a credential-shaped
value must not echo to a client. Render exactly what you receive; never reconstruct the command from
the tool call.

**Withdrawal event**: `request.cancel` with `{"id","method","reason"}`.

---

## 7. Every profile-scoped method takes `profile`, not just `session.list`

Measured on a live multiplexed gateway (15 bots), and the cause of a real mis-delete during this
deployment: `session.delete` resolves its database from `params["profile"]`
(`_profile_db(params, writer=True)`). Called without it, it searches the gateway's *default*
profile and answers `4007 session not found` — which looks like a missing row, not a wrong scope.

So any session-level method that touches storage must carry the bot's id:

```
session.list   {limit, include_hidden: true, profile}
session.create {profile}            # binds the session's profile_home for its whole life
session.delete {session_id, profile}
session.title / session.archive / session.close …
```

Calls that act on an already-attached session (`prompt.submit`, `session.resume`,
`session.interrupt`) do not need it: the session carries its own `profile_home`.

Two related facts from the same session:

- `session.create` returns a **runtime** id immediately, and a `stored_session_id` once the session
  is persisted. No row exists until a turn writes one, so a create followed by `session.list` shows
  no change — that is correct, not a failure.
- `session.delete` refuses a session the gateway still holds live (`4023 cannot delete an active
  session`), even after `session.close`, until the owning process drops it. Restart the gateway (or
  let the turn fully settle) before deleting.

## 8. The harness turn stream (`fixtures/bot-events.sse`)

**Not a recording.** Everything above is bytes a real gateway sent; this one is written from the
contract in `docs/HARNESS.md` (*The turn pipeline*), because no `duned` on this host has a harness
child to run a turn with. It is here so the client's framing and decoding can be exercised from a
file instead of from an invented one-line string, and it is labelled for what it is — the point of
this directory is that a fixture never quietly becomes a claim about the wire.

What it carries, in order: `message.start` (the turn id), two `message.delta` chunks, a
`tool.update` pair (running → completed), a `server_request` with the six-kind card vocabulary, a
`request.cancel` withdrawal, `message.done`, and `turn.idle`, with two `: keepalive` comments where
axum's `KeepAlive` would write them. It deliberately has **no `id:` lines**: the current route
numbers no frames, so `Last-Event-ID` is a client-side promise kept for the day it does.

`Tests/test_bot_events_client.py` parses it with a line-for-line mirror of `SSEFrameParser`, one
byte at a time, and asserts each frame's name and payload.

---

## 9. The published update feeds (`fixtures/updates/`)

**Recorded bytes.** `curl -sL` against the two documents the apps' update checker reads, on
1 Dec 2026, while `0.1.715` (build `716`) was the newest release:

```
https://github.com/macblizzard/dunebot-releases/releases/latest/download/altstore.json  -> altstore-0.1.715.json
https://github.com/macblizzard/dunebot-releases/releases/latest/download/mac.json       -> mac-0.1.715.json
```

They are here because the *decode* is what the tests prove, and a test cannot curl from CI. The pair
is worth keeping byte-identical to what was served, because the shapes disagree in ways that matter:
`altstore.json` is a document of documents (`apps[].versions[]`) whose `buildVersion` is a **string**
and whose notes are `localizedDescription` on the *version*; `mac.json` is one object whose `build` is
a **number** and whose notes are `notes`. A parser that knew one shape would go quiet the day the other
was served.

`Tests/test_updates_end_to_end.py` decodes these with a line-for-line mirror of
`UpdateChecker.update(in:)` — and, when a network is present, re-fetches the same URLs and requires
the live document to still decode and to be **at least** this new. A feed that moves forward is not a
failure; the fixture is the floor, not a claim about today.

The Mac's own feed is *not* here, because it does not exist: `SUFeedURL` points at
`https://macblizzard.github.io/dunebot-downloads/appcast.xml`, which answers **404** (GitHub Pages,
"Site not found" — the `dunebot-downloads` repository is gone). That is why the app's own checker, not
Sparkle, is what reports an update on macOS.

---

## 10. The `omp` model listing (`omp-models.json`)

**Recorded bytes.** The stdout of

```sh
ANTHROPIC_API_KEY=fixture-not-a-key GEMINI_API_KEY=fixture-not-a-key omp models --json
```

from `omp 19.4.0`, run with a throwaway `HOME` and `PI_CODING_AGENT_DIR`. The two keys are
**placeholders**: `omp models` lists only what a provider credential makes *available*, so without one
the answer is `{"models":[]}` and there would be nothing to replay. Nothing was sent to either
provider — the catalogue is bundled with the CLI — and no real secret is in this file.

What the document is: `{"models":[{"provider","kind","id","selector","name","contextWindow",
"maxTokens","reasoning","thinking","input","cost","pricingStatus","compat"}]}`, 69 entries, all
`kind: "chat"`, across `anthropic` and `google`. `omp models --kind all` returns the same shape with
`tiny`, `stt`, `image` and `embedding` rows as well; `duned` keeps only `chat`, because a
speech-to-text model cannot answer a turn.

Why it is here: `duned/src/model_catalogue.rs::parse_omp_models_json` turns this into the picker's
options, and `contextWindow` into the composer's denominator. The test
`omp_models_json_is_parsed_from_the_recorded_answer` reads **this file**, so the parser is checked
against what the CLI printed rather than against a sketch of it — the same rule as §1: where a
fixture and the docs disagree, the fixture wins.

Same caveat as §8 in the other direction: this is a *recording*, but of one command on one day. A
future `omp` that renames `contextWindow` would still parse (the model list is built from
`provider`/`id`), and would lose only the window — which is why the parser treats a missing window as
"the driver did not say" rather than guessing one.
