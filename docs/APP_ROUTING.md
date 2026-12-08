# App routing: one table for every capability

Dunebot's apps reach the host one way: the daemon's HTTP routes. `duned` is the whole host — it runs
every bot through its own harness and serves the API the shells call — so there is no second
transport to fall back to and no "is this an engine host?" question left to answer. The table below
is the one answer to "what route does this feature take?".

The table is `HostRoute` in `Sources/DuneKit/HostRoute.swift`. Every capability the shells use is a
case there, with:

* the **host route** that serves it (`duned/src/main.rs` is the authority for the path; the
  conversation and instruction routes are described in `docs/CONVERSATIONS.md`),
* a **support state** — `host`, or `unavailable` for a capability this host genuinely cannot serve
  (there is one: closing a conversation).

`AppModel.path(for:bot:)` answers with `HostRoute.Path` (`.host(route)`, `.unavailable(reason)`),
and `AppModel.presentation(of:)` answers with what a shell should draw (`.available`,
`.disabled(reason:)`, `.hidden`). Nothing else decides: a call site does not test a bot's kind or
the host's shape to pick a path for a capability that is in the table.

## The table

| Capability | Host route | Support |
| --- | --- | --- |
| `botsList` | `GET /v1/bots` | `host` |
| `botCreate` | `POST /v1/bots` | `host` |
| `botEdit` | `PATCH /v1/bots/{bot}` | `host` |
| `botDelete` | `DELETE /v1/bots/{bot}` | `host` |
| `transcript` | `GET /v1/bots/{bot}/messages` | `host` |
| `send` | `POST /v1/bots/{bot}/messages` | `host` |
| `cancel` | `POST /v1/bots/{bot}/stop` | `host` |
| `answer` | `POST /v1/bots/{bot}/messages/{turn}/answer` | `host` |
| `attach` | `POST /v1/bots/{bot}/attachments` | `host` |
| `botSoul` | `GET`+`PUT` `/v1/bots/{bot}/instructions` | `host` |
| `botMemory` | `GET`+`PUT` `/v1/bots/{bot}/instructions/{name}` | `host` |
| `providers` | `GET /v1/harness/providers` | `host` |
| `credentials` | `POST /v1/harness/{driver}/credentials` | `host` |
| `sessionsList` | `GET /v1/bots/{bot}/messages` | `host` |
| `sessionCreate` | `POST /v1/bots/{bot}/conversation/reset` | `host` |
| `sessionArchive` | `POST /v1/bots/{bot}/conversation/archive` | `host` |
| `sessionClose` | none | `unavailable` |
| `sessionTitle` | `PATCH /v1/bots/{bot}/conversation` | `host` |
| `sessionSteer` | `POST /v1/bots/{bot}/messages/{turn}/steer` | `host` |
| `sessionCompress` | `POST /v1/bots/{bot}/conversation/compress` | `host` |
| `sessionHidden` | `PATCH /v1/bots/{bot}/conversation` | `host` |
| `skillsManage` | `GET`+`PUT` `/v1/bots/{bot}/instructions` | `host` |
| `routines` | `GET`+`POST` `/v1/routines` (`PATCH`/`DELETE` `/v1/routines/{id}`, `POST /v1/routines/{id}/run`) | `host` |

Two fields share one route on purpose: a title and a hidden flag are fields of the conversation,
not two resources, so `sessionTitle` and `sessionHidden` are one arm.

What the states mean in behaviour, not just in words:

* **`host`** — the daemon route is used for every bot, and the control is always offered. A route
  may still answer a refusal the app shows: a driver that cannot steer answers
  `501 steer_unsupported` with a sentence naming the driver, and the composer keeps the words.
* **`unavailable`** — the host cannot serve the capability at all. A control the owner operates is
  drawn **disabled** with the table's `reason`; plumbing the app runs on its own is **hidden**.
  `sessionClose` is the only case: one endless conversation per bot, and archiving it is the same
  act.

A bot's instructions are one resource with two names: `GET|PUT /v1/bots/{bot}/instructions` carries
the persona and lists the documents, and `GET|PUT /v1/bots/{bot}/instructions/{name}` reads or
replaces one of them (`persona` or a document slug). The `{name}` route is the same capability, so the
table names the resource once.

**A bot's soul is that persona, and its memory is one of those documents.** `botSoul` is the persona
— `binding.json`'s own field, read by `harness::run_turn_with` on every turn, so a save is what the
next turn reads — and `botMemory` is the `memory` document (`user` beside it), which rides the
session's standing block: delivered once with the session's first prompt, again only when the text
changed, or after twelve turns without one (`prompt_delivery`). Both controls the apps draw (the soul
sheet, the memory pane, the `/memory` verb) ask `path(for:)` first.

**Steering is the one refusal the app does not pre-judge.** `sessionSteer` is `host` because the
app must *call* the route: the daemon answers `202` when the running turn queued the correction and
`501 steer_unsupported` — with a sentence naming the driver and saying the correction was not
dropped into the conversation — when it did not. The app shows that sentence and keeps the words in
the composer, so a driver that gains steering needs no app change.

## What the shells see

Every surface the owner operates is a `host` row, so a shell draws it:

* the Mac's *Compact conversation*, *Rename conversation…*, *Archive conversation* and *Previous
  conversations…* rows and palette commands, and *Reset conversation…*;
* the phone's drawer: *Reset chat*, *Name this conversation*, *Archive conversation* and *Previous
  conversations*, and a send into a running turn goes in as a correction (the fallback offer —
  *Cancel and send* / *Send after* — appears only for a driver that cannot steer);
* the Skills sheet is the host's own list — `/v1/bots/{bot}/skills`, the folders its harness loads —
  and the documents are edited where they live: the persona and `soul` in the Soul pane, `memory`
  and `user` in the Memory pane (`/v1/bots/{bot}/instructions`);
* the bot list, create, edit, delete, transcript, send, cancel, answer, attach, memory, providers
  and credentials all go over HTTP.

**Routines are the host's own.** `duned` keeps the roster and the scheduler
(`duned/src/routines_host.rs`), so `GET|POST /v1/routines` (with `PATCH`/`DELETE /v1/routines/{id}`
and `POST /v1/routines/{id}/run`) is `host` on every host.

## Adding a capability

1. Add a case to `HostRoute` in `Sources/DuneKit/HostRoute.swift`.
2. Fill in the `hostRoute` and `isUserControl` arms. Swift's exhaustiveness check fails the build
   until all of them are answered — that is what makes "one place" true rather than aspirational.
3. Add a row to the table above — `Tests/test_app_conversation_wiring.py` compares this file against
   the enum in both directions, so a case without a row (or a row without a case) fails.
4. Route the call site through `AppModel.path(for:bot:)` (or `hostPath(for:)` for a bot-less
   question). Do not test a bot's kind to choose a path.
5. If the daemon needs a new route, add it to `duned/src/main.rs` and name it in `docs/FEATURE_MATRIX.md`;
   `Tests/test_feature_matrix.py` asserts each host route string is one the router serves.

## What the guards pin

`Tests/test_app_conversation_wiring.py` reads the source (Swift does not build on CI-less hosts):

* every `HostRoute` case has a docs row and every docs row a case;
* `AppModel` routes each verb through `path(for:)`/`hostPath(for:)` rather than spelling a path in
  the call site;
* every conversation verb's client call is built on one URL builder, so a route string is not
  spelled in two files.
