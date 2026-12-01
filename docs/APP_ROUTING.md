# App routing: one table for every capability

Dunebot's apps can reach a host two ways: the daemon's HTTP routes (`duned`, always there) and the
agent engine's JSON-RPC socket (`profiles.*`, `session.*`, … — there only when the host runs an
engine). The apps grew up on the socket and learned the daemon's routes one incident at a time, so
"which path does this feature take, and what happens on a host with no engine?" had as many answers
as there were files. It now has one.

The table is `HostRoute` in `Sources/DuneKit/HostRoute.swift`. Every capability the shells use is a
case there, with:

* the **host route** that serves it (`duned/src/main.rs` is the authority for the path; the
  conversation and instruction routes are described in `docs/CONVERSATIONS.md`),
* the **engine RPC** it used to be,
* a **support state** — `host`, `engineOnly`, or `unsupportedOnEngineFreeHost`.

`AppModel.path(for:bot:)` answers with `HostRoute.Path` (`.host`, `.engine`, `.unavailable`), and
`AppModel.presentation(of:)` answers with what a shell should draw (`.available`,
`.disabled(reason:)`, `.hidden`). Nothing else decides: no file tests `enginePresence` or
`harnessOwns` to pick a path for a capability that is in the table.

## The table

| Capability | Host route | Engine RPC | Support |
| --- | --- | --- | --- |
| `botsList` | `GET /v1/bots` | `profiles.list` | `host` |
| `botCreate` | `POST /v1/bots` | `profiles.create` | `host` |
| `botEdit` | `PATCH /v1/bots/{bot}` | `profiles.configure` | `host` |
| `botDelete` | `DELETE /v1/bots/{bot}` | — (bridge purge) | `host` |
| `transcript` | `GET /v1/bots/{bot}/messages` | `session.resume`, `session.history` | `host` |
| `send` | `POST /v1/bots/{bot}/messages` | `prompt.submit` | `host` |
| `cancel` | `POST /v1/bots/{bot}/messages/{turn}/cancel` | `session.interrupt` | `host` |
| `answer` | `POST /v1/bots/{bot}/messages/{turn}/answer` | — (JSON-RPC response) | `host` |
| `attach` | `POST /v1/bots/{bot}/attachments` | `file.attach`, `image.attach_bytes` | `host` |
| `botSoul` | `GET`+`PUT` `/v1/bots/{bot}/instructions` | `profiles.configure` | `host` |
| `botMemory` | `GET`+`PUT` `/v1/bots/{bot}/instructions/{name}` | — (bridge route) | `host` |
| `providers` | `GET /v1/harness/providers` | — (HTTP) | `host` |
| `credentials` | `POST /v1/harness/{driver}/credentials` | — (HTTP) | `host` |
| `sessionsList` | `GET /v1/bots/{bot}/messages` | `session.list` | `host` |
| `sessionCreate` | `POST /v1/bots/{bot}/conversation/reset` | `session.create` | `host` |
| `sessionArchive` | `POST /v1/bots/{bot}/conversation/archive` | `session.archive` | `host` |
| `sessionClose` | none | `session.close` | `engineOnly` |
| `sessionTitle` | `PATCH /v1/bots/{bot}/conversation` | `session.title` | `host` |
| `sessionSteer` | `POST /v1/bots/{bot}/messages/{turn}/steer` | `session.steer` | `host` |
| `sessionCompress` | `POST /v1/bots/{bot}/conversation/compress` | `session.compress` | `host` |
| `sessionHidden` | `PATCH /v1/bots/{bot}/conversation` | `session.set_hidden` | `host` |
| `skillsManage` | `GET`+`PUT` `/v1/bots/{bot}/instructions` | `skills.manage` | `host` |
| `routines` | `GET`+`POST` `/v1/routines` (`PATCH`/`DELETE` `/v1/routines/{id}`, `POST /v1/routines/{id}/run`) | — (the bridge's `/v1/bots/{bot}/routines` proxies `cron.manage`) | `host` |
| `capabilities` | none | `client.capabilities` | `engineOnly` |

What the three states mean in behaviour, not just in words:

* **`host`** — the daemon route is used for any bot the daemon owns (a harness bot, on any host) and
  for every bot on a host with no engine. An engine-held bot keeps the engine RPC where one exists,
  because the daemon's `PATCH /v1/bots/{bot}` edits a *binding* and such a bot has none. The control
  is always offered.
* **`engineOnly`** — only the engine can. On a host with no engine the control stays visible and
  **disabled**, with the table's `reason` as its explanation (a bot's skill index lives in a profile
  the engine reads). Plumbing the app runs on its own (the handshake, `session.set_hidden`) is
  **hidden** instead — there is nothing for a person to press.
* **`unsupportedOnEngineFreeHost`** — only the engine can, and the capability would be *the wrong
  shape* on a host with no engine, so it is **hidden** there and a call that reaches the client is
  refused with `HostRouteRefusal` — the host's own sentence — never with a socket error.

  **Nothing is in this state today.** The daemon grew the conversation verbs
  (`duned/src/conversation.rs`) and the instructions routes (`duned/src/instructions.rs`), so
  "new conversation", "rename", "archive" and "compact" are the host's own work on a host with one
  stored transcript per bot. The state stays declared for the next capability that genuinely has no
  equivalent, and `Tests/test_engine_routes.py` asserts the set is empty so nothing drifts back into
  it silently.

A bot's instructions are one resource with two names: `GET|PUT /v1/bots/{bot}/instructions` carries
the persona and lists the documents, and `GET|PUT /v1/bots/{bot}/instructions/{name}` reads or
replaces one of them (`persona` or a document slug). The `{name}` route is the same capability, so the
table names the resource once.

**A bot's soul is that persona, and its memory is one of those documents.** `botSoul` is the persona
— `binding.json`'s own field, read by `harness::run_turn_with` on every turn, so a save is what the
next turn reads — and `botMemory` is the `memory` document (`user` beside it), which the route
replays into the turn's context. Both controls the apps draw (the soul sheet, the memory pane, the
`/memory` verb) ask `path(for:)` first, so a host with no engine never reaches
`profiles.configure`. The bridge's `/v1/bots/{bot}/memory` is a *different* store with a stricter
name rule, which is where the two `memoryRead`/`memoryWrite` rows used to point; it is not what the
apps read any more.

**Steering is the one refusal the app does not pre-judge.** `sessionSteer` is `host` because the
app must *call* the route: the daemon answers `202` when the running turn queued the correction and
`501 steer_unsupported` — with a sentence naming the driver and saying the correction was not
dropped into the conversation — when it did not. The app shows that sentence and keeps the words in
the composer, so a driver that gains steering needs no app change.

## What a host with no engine sees

`GET /v1/bots` answering `harness: true`, and an engine route refused, sets `EnginePresence.absent`
once per host. From that moment:

* nothing is dropped from the composer's menu: `/new`, `/reset` and `/compact` are the daemon's own
  routes (`HostCommandGate` filters on the table, and the table says available);
* the Mac's *Compact conversation*, *Rename conversation…*, *Archive conversation* and *Previous
  conversations…* rows and palette commands are drawn, and *Reset conversation…* is enabled;
* the phone's drawer draws *Reset chat*, *Name this conversation*, *Archive conversation* and
  *Previous conversations*, and a send into a running turn goes in as a correction (the fallback
  offer — *Cancel and send* / *Send after* — appears only for a driver that cannot steer);
* the Skills sheet is the host's own list — `/v1/bots/{bot}/skills`, the folders its harness loads —
  instead of an engine index it cannot reach, and the documents are edited where they live: the
  persona and `soul` in the Soul pane, `memory` and `user` in the Memory pane
  (`/v1/bots/{bot}/instructions`); MCP still needs the engine and says so;
* the bot list, create, edit, delete, transcript, send, cancel, answer, attach, memory, providers
  and credentials all go over HTTP.

`sessionClose` and `capabilities` are the two that remain `engineOnly`: closing a session is a
socket frame, and the handshake is one by definition.

**Routines are the host's own, with one fallback.** `duned` keeps the roster and the scheduler
(`duned/src/routines_host.rs`), so `GET|POST /v1/routines` (with `PATCH`/`DELETE /v1/routines/{id}`
and `POST /v1/routines/{id}/run`) is `host` on every host, engine or not. An engine profile's schedules are still the engine's `cron.manage` — but through the bridge's
per-bot proxy route, not this client's socket, so the table declares **no** RPC for the capability
and the call sites ask `/v1/routines` first and fall back to `/v1/bots/{bot}/routines` only on
`503 engine_only` or `404` (`EndlessSessionPointer.isHostFirstFallback`, one predicate for all four
verbs). The doc's `routines` row names the host route the daemon serves; the fallback is HTTP too.

## Adding a capability

1. Add a case to `HostRoute` in `Sources/DuneKit/HostRoute.swift`.
2. Add the engine RPC it replaces (`engineRPC`) and its support state (`support`). A capability
   the daemon serves is `host` — with its route string in `hostRoute` — even when the route can
   answer a refusal (`501 steer_unsupported`): the app calls it and shows the host's sentence.
3. Fill in the three switch arms: `hostRoute` (the daemon path, or `nil`), `engineRPC` (the engine
   method, or `nil`), and `support`. Swift's exhaustiveness check fails the build until all three
   are answered — that is what makes "one place" true rather than aspirational.
3. Decide `isUserControl` (does a person press something?) and the `reason` sentence, because those
   are what the disabled state says.
4. Add a row to the table above — `Tests/test_engine_routes.py` compares this file against the enum
   in both directions, so a case without a row (or a row without a case) fails.
5. Route the call site through `AppModel.path(for:bot:)` (or `hostPath(for:)` for a bot-less
   question). Do not test `enginePresence` or `harnessOwns` to choose a path.
6. If the daemon needs a new route, add it to `duned/src/main.rs` and name it in the table; the same
   test asserts each host route string is one the router serves.

## What the guards pin

`Tests/test_engine_routes.py` reads the source (Swift does not build on CI-less hosts):

* `perform("…")` and `performRead("…")` nowhere, `perform(` only in `GatewayClientActor.swift`;
* `EngineRPC(` only in `HostRoute.swift` — the wire names live in one file;
* every `EngineRPC` the table declares is used by the adapter, and every RPC the adapter uses is
  declared (both directions);
* every `HostRoute` case has a docs row and every docs row a case, `host` and `engineOnly` are both
  exercised, and **nothing** is in `unsupportedOnEngineFreeHost` — the state is declared for the next
  capability with no equivalent, and a capability that drifts back into it fails the suite;
* the presentation rule holds per state (`host` available, `engineOnly` disabled-or-hidden,
  `unsupportedOnEngineFreeHost` hidden on an engine-free host);
* both composers and the session-lifecycle controls consult the table rather than hardcoding the
  verbs, and nothing outside the transport can build an RPC frame (`RPCRequest(`), so a call cannot
  bypass the table.
