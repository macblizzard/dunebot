# App routing: one table for every capability

Dunebot's apps can reach a host two ways: the daemon's HTTP routes (`duned`, always there) and the
agent engine's JSON-RPC socket (`profiles.*`, `session.*`, … — there only when the host runs an
engine). The apps grew up on the socket and learned the daemon's routes one incident at a time, so
"which path does this feature take, and what happens on a host with no engine?" had as many answers
as there were files. It now has one.

The table is `HostRoute` in `Sources/DuneKit/HostRoute.swift`. Every capability the shells use is a
case there, with:

* the **host route** that serves it (`duned/src/main.rs` is the authority for the path),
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
| `memoryRead` | `GET /v1/bots/{bot}/memory` | — (bridge route) | `host` |
| `memoryWrite` | `PUT /v1/bots/{bot}/memory/{name}` | — (bridge route) | `host` |
| `providers` | `GET /v1/harness/providers` | — (HTTP) | `host` |
| `credentials` | `POST /v1/harness/{driver}/credentials` | — (HTTP) | `host` |
| `sessionsList` | `GET /v1/bots/{bot}/messages` | `session.list` | `host` |
| `sessionCreate` | none | `session.create` | `unsupportedOnEngineFreeHost` |
| `sessionArchive` | none | `session.archive` | `unsupportedOnEngineFreeHost` |
| `sessionClose` | none | `session.close` | `engineOnly` |
| `sessionTitle` | none | `session.title` | `unsupportedOnEngineFreeHost` |
| `sessionSteer` | none | `session.steer` | `engineOnly` |
| `sessionCompress` | none | `session.compress` | `unsupportedOnEngineFreeHost` |
| `sessionHidden` | none | `session.set_hidden` | `engineOnly` |
| `skillsManage` | none | `skills.manage` | `engineOnly` |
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
* **`unsupportedOnEngineFreeHost`** — only the engine can, and the capability is *the wrong shape*
  on a host with no engine, which keeps exactly one stored transcript per bot. "New conversation",
  "reset", "archive", "rename" and "compact" are **hidden** there. A call that reaches the client
  anyway is refused with `HostRouteRefusal` — the host's own sentence — never with a socket error.

## What a host with no engine sees

`GET /v1/bots` answering `harness: true`, and an engine route refused, sets `EnginePresence.absent`
once per host. From that moment:

* the composer's menu drops `/new`, `/reset` and `/compact` (`HostCommandGate`), keeps `/help`,
  `/model`, `/reasoning`;
* the Mac's *Compact conversation* row and palette command are gone/disabled, and *Reset
  conversation…* is disabled (`HostRoute.sessionCompress` / `.sessionCreate`);
* the phone's drawer does not draw *Reset chat*;
* the Skills sheet says why it is empty instead of listing nothing;
* the bot list, create, edit, delete, transcript, send, cancel, answer, attach, memory, providers
  and credentials all go over HTTP.

## Adding a capability

1. Add a case to `HostRoute` in `Sources/DuneKit/HostRoute.swift`.
2. Fill in the three switch arms: `hostRoute` (the daemon path, or `nil`), `engineRPC` (the engine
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
* every `HostRoute` case has a docs row and every docs row a case, and each `Support` state has at
  least one capability;
* the presentation rule holds per state (`host` available, `engineOnly` disabled-or-hidden,
  `unsupportedOnEngineFreeHost` hidden on an engine-free host);
* both composers and the session-lifecycle controls consult the table rather than hardcoding the
  verbs, and nothing outside the transport can build an RPC frame (`RPCRequest(`), so a call cannot
  bypass the table.
