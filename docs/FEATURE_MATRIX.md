# The feature matrix: every surface, and the route behind it

This is the inventory the routing tables do not give you. `docs/APP_ROUTING.md` and
`Sources/DuneKit/HostRoute.swift` answer "which path does *this capability* take"; they say nothing
about **which features exist**, which is how a subsystem could own a channel of its own — a socket,
a card, a file drop — and be fixed only after the owner hit it. Three did: the local-computer
channel, the secure-entry card answer, and the install that puts a bot's instructions on disk.

Every user-facing feature in the two native apps, and every page of the web app, is one row here.
A row names:

| column | meaning |
| --- | --- |
| **Feature** | the thing the owner sees or presses, in their words |
| **App trigger** | the file that draws it, and the control |
| **Transport** | how it reaches the host (see the vocabulary below) |
| **Host route** | the `duned` route(s) that serve it, or `MISSING` |
| **State** | whether it works, and on which host |

## How to read this

**The transports.** Seven, and each one has its own way of failing:

* `bridge HTTP` — a `duned` route, device ticket in `Authorization`. Works on every host. The
  route is the file named in the row: `duned/src/<module>.rs`, matched against the router in
  `duned/src/main.rs`.
* `bridge HTTP → engine` — a `duned` route that exists but **proxies the agent engine's JSON-RPC**
  (`cron.manage`, `session.close`, `model.options`, …). The path is real and the app is right to
  call it; on a host with no engine it answers `502`/`503` and nothing else can. These are the rows
  that *look* served and are not.
* `gateway RPC` — the engine socket (`/v1/ws` relay → `profiles.*`, `session.*`, `skills.*`). There
  is no host route at all. `HostRoute` decides whether the control is drawn; if it is drawn on a
  host with no engine, the feature is broken by definition.
* `local-computer channel` — the Mac dials `GET /v1/local-computers/ws` and the **host** sends
  frames down it (`execute`, `observe`, `act`, `file`, `browser`, `resume`). The app is the server
  here; the failure mode is a frame type one end knows and the other does not.
* `card answer` — the secure-entry path: a card is created, polled from `GET
  /v1/credentials/cards`, and answered with `POST …/answer`. Separate from approvals on purpose
  (an approval is a `server_request` on the turn; a card is a document), which is exactly why it went
  unaudited.
* `web (server-rendered)` — a page from `duned/src/web/mod.rs` at `/app`. Checked against *that*
  router, not `main.rs`.
* `client-only` — no host involvement at all (a preference in `UserDefaults`, a Sparkle update, a
  panel). Listed so the inventory is closed, and so a new one is a deliberate choice rather than an
  omission.

**The states.**

* `host` — served by `duned` itself, on any host, engine or not.
* `engineOnly` — needs the agent engine. Either the app calls the socket directly (`gateway RPC`),
  or the host route exists but only proxies the engine (`bridge HTTP → engine`). The control is
  drawn and refused with a sentence; nothing hangs.
* `MISSING` — nothing the owner can reach serves the feature, in one of three ways: there is no
  route at all; a route exists but cannot do the thing (a proxy with no engine behind it, an
  installer writing the wrong directories); or the route is served and no surface calls it
  (the browser's four absent pages). The row says which, what it would take, and the branch that
  owns it when one does.
* `impossible-in-browser` — the surface cannot exist in a browser at all (a macOS panel, a Live
  Activity, a home-screen widget). Not a gap, a fact.
* `client-only` — the work never leaves the device. There is no route by design, and the guard
  asserts these rows name none.

**Reading a `MISSING` row.** The route column may still name a route — the install row does, because
`POST /v1/local-computers/skill` exists and writes to the wrong directories. What makes the row
`MISSING` is that the feature the owner pressed does not happen. A reader who wants the short list
can grep for `| MISSING`.

## Connect, pair, sign in

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| Sign in with an account (username + password) | `Apps/DuneMac/Pairing/AccountSignInSheet.swift`, `Apps/DuneMobile/Views/AccountSignInSheet.swift` — Sign in | bridge HTTP | `POST /v1/account/login` | host |
| Who am I / sign out | same sheets — account row, Sign out | bridge HTTP | `GET /v1/account/session`, `POST /v1/account/logout` | host |
| This account's sessions, and revoking one | `Apps/DuneMac/Views/MacDevicesView.swift`, `Apps/DuneMobile/Views/SettingsScreen.swift` (DevicesScreen) — Revoke | bridge HTTP | `GET /v1/account/sessions`, `DELETE /v1/account/sessions/{session_id}` | host |
| Sign in to a host | `Apps/DuneMac/Pairing/AccountSignInSheet.swift`, `Apps/DuneMobile/Views/AccountSignInSheet.swift` — Sign in | bridge HTTP | `POST /v1/account/login` | host |
| Sign out of a host | same sheets / Settings → Connection — Sign out | bridge HTTP | `POST /v1/account/logout` | host |
| See and revoke the devices signed in | `Apps/DuneMac/Views/MacDevicesView.swift` — Revoke | bridge HTTP | `GET /v1/account/sessions`, `DELETE /v1/account/sessions/{id}` | host |
| The live connection (relay socket) | `Sources/DuneAppKit/AppModel.swift` (`start()`), `Sources/DuneKit/GatewayClientActor.swift` | bridge HTTP (WebSocket) | `GET /v1/ws` | host |
| Connection banner, retry, health | `Sources/DuneUI/ConnectionBanner.swift`, `Apps/DuneMobile/App/AppEnvironment.swift` — Retry | bridge HTTP | `GET /v1/health` | host |
| Paired devices: list, revoke, forget a revoked row | `Apps/DuneMac/Views/MacDevicesView.swift`, `Apps/DuneMobile/Views/SettingsScreen.swift` | bridge HTTP | `GET /v1/devices`, `DELETE /v1/devices/{device_id}`, `DELETE /v1/devices/{device_id}/revoked` | host |

## The bot roster

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The bot list (name, face, live marker, model) | `Apps/DuneMac/Sidebar/BotSidebarView.swift`, `Apps/DuneMobile/Views/BotListScreen.swift` | bridge HTTP | `GET /v1/bots` | host |
| Each row's newest line and unread count | `Sources/DuneKit/EndlessSessionPointer.swift` (`previews`), both lists | bridge HTTP | `GET /v1/bots/previews` | host |
| A bot that is switched off, and switching it back on | `Apps/DuneMac/Sidebar/BotRowMenu.swift`, `Apps/DuneMobile/Views/BotListScreen.swift` — Turn off | bridge HTTP | `GET /v1/bots/disabled`, `POST /v1/bots/{profile}/state` | host |
| Add a bot | `Sources/DuneUI/BotAdminViews.swift` (`AddBotSheet`), `Apps/DuneMobile/Views/BotListScreen.swift` — New bot | bridge HTTP | `POST /v1/bots` | host |
| Read one bot's settings | `Apps/DuneMac/Views/MacBotSettingsSheet.swift`, `Apps/DuneMobile/Views/BotSettingsDoor.swift` | bridge HTTP | `GET /v1/bots/{profile}` | host |
| Rename a bot, change its description, persona or driver | same sheets — the name and description fields | bridge HTTP | `PATCH /v1/bots/{profile}` | host |
| Delete a bot | same sheets — Delete bot | bridge HTTP | `DELETE /v1/bots/{profile}` | host |
| Purge a bot's archived profile from disk | *no app surface* — operator only | bridge HTTP | `POST /v1/bots/{profile}/purge` | host |
| Categories: create, rename, delete, reorder, file a bot | `Apps/DuneMac/Sidebar/SidebarBotList.swift`, `Apps/DuneMobile/Views/BotListScreen.swift` — the category menu | bridge HTTP | `GET /v1/categories`, `POST /v1/categories`, `PATCH /v1/categories`, `DELETE /v1/categories/{name}`, `PATCH /v1/bots/{bot}` | host — one `0600` `categories.json` per host, and a bot's group is the bot's own `category` field (`duned/src/categories.rs`); a host with an engine answers `501 engine_only` and the apps use `bots.categories`, so an engine-backed host is unchanged (`Sources/DuneAppKit/BotCategoryRoutes.swift`) |
| Categories, the old id-keyed contract (an app older than the name-keyed route, and the route the apps fall back to on an `engine_only` host) | `Sources/DuneKit/EndlessSessionPointer.swift` (`BridgeBotSessionPointer`), `duned/src/categories.rs` (a view of the same file) | bridge HTTP | `GET /v1/bot-categories`, `POST /v1/bot-categories`, `PUT /v1/bot-categories/order`, `PATCH /v1/bot-categories/{id}`, `DELETE /v1/bot-categories/{id}`, `PUT /v1/bots/{bot}/category` | host — the same `categories.json`, with the name as the id, so an old client cannot fork the grouping |
| A bot's face (the drawn avatar, shared by every device) | `Apps/DuneMac/Views/MacBotIconPicker.swift`, `Apps/DuneMobile/Views/BotIconPicker.swift` — the face grid | bridge HTTP | `GET /v1/bot-icons`, `PUT /v1/bot-icons/{bot}` | host |
| Search inside every bot's conversation | `Apps/DuneMac/Sidebar/BotSidebarView.swift` (search field), `Apps/DuneMobile/Views/BotListScreen.swift` — Search | bridge HTTP | `GET /v1/search` | engineOnly — the route scans `profiles/*/state.db`; a host with no profiles has nothing to scan and host-owned history is not in it |
| Pin, hide, mute a bot; mark read | `Apps/DuneMac/Sidebar/BotRowMenu.swift`, `Apps/DuneMobile/Views/BotListScreen.swift` | client-only | — | client-only |

## The conversation

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| Open a bot's transcript | `Apps/DuneMac/Workspace/MacBotPanel.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` | bridge HTTP | `GET /v1/bots/{profile}/messages` | host |
| Watch a turn stream in | `Sources/DuneKit/BotEventsClient.swift` — the event stream | bridge HTTP (SSE) | `GET /v1/bots/{profile}/events` | host |
| Is a turn running, and which one | `Apps/DuneMac/Conversation/MacComposerBar.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` — Stop, the steer fallback bar | bridge HTTP | `GET /v1/bots/{profile}/turn` | host |
| Open the bot's harness before the owner types | `Sources/DuneAppKit/AppModel.swift` (`prewarmSelectedConversation`) | bridge HTTP | `POST /v1/bots/{profile}/prewarm` | host |
| Send a message | `Sources/DuneUI/Composer.swift`, `Apps/DuneMac/Conversation/MacComposerBar.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` — Send | bridge HTTP | `POST /v1/bots/{profile}/messages` | host |
| Stop a running turn | both composers — Stop | bridge HTTP | `POST /v1/bots/{profile}/stop`, `POST /v1/bots/{profile}/messages/{turn_id}/cancel` | host — Stop names the **bot**, not a turn id, so a stale or absent `message.start` cannot make it a no-op; the host answers `200 {stopped, reason}` (`stopped: false` means nothing was running, not a failure) and the ladder is `session/cancel`, SIGTERM to the harness's whole process group, five seconds, SIGKILL. The old turn-id route is kept and runs the same ladder |
| Send as correction (steer the live turn) | both composers — `send()` calls the route itself when the driver steers | bridge HTTP | `POST /v1/bots/{profile}/messages/{turn_id}/steer` | host |
| Answer an approval or an owner question | `Apps/DuneMac/Conversation/ApprovalRequestView.swift`, `Apps/DuneMac/Views/MacClarifyCard.swift`, `Apps/DuneMobile/Views/MobileApproval.swift` | bridge HTTP | `POST /v1/bots/{profile}/messages/{turn_id}/answer` | host |
| Attach a file or picture to a turn | `Apps/DuneMac/Conversation/MacAttachmentMenu.swift`, `Apps/DuneMobile/Views/AttachmentMenu.swift` | bridge HTTP | `POST /v1/bots/{profile}/attachments` | host |
| Edit and resend, delete a message | `Apps/DuneMac/Conversation/MessageContextMenu.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` — Edit, Delete | bridge HTTP → engine | `POST /v1/messages/delete`, `POST /v1/messages/truncate` | engineOnly — both routes ask the engine's live registry first and answer `503 engine_unavailable` without one |
| React to a message (quick row, context menu) | `Sources/DuneUI/QuickReactionRow.swift`, `Apps/DuneMac/Conversation/MessageContextMenu.swift` | bridge HTTP | `GET /v1/reactions`, `PUT /v1/reactions` | host |
| Quote a message in the next send | `Sources/DuneKit/ExpandedLongRows.swift` (`reply`), both transcripts | client-only | — | client-only |
| Start a new conversation (`/new`, Reset chat) | `Apps/DuneMac/Conversation/ConversationHeader.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` | bridge HTTP | `POST /v1/bots/{profile}/conversation/reset` | host |
| Name the conversation / hide it | `Apps/DuneMac/Conversation/ConversationHeader.swift` (inline field), `Apps/DuneMobile/Views/ConversationScreen.swift` (name sheet) | bridge HTTP | `PATCH /v1/bots/{profile}/conversation` | host |
| Archive the conversation | `Apps/DuneMac/Workspace/MacBotPanel.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` — Archive | bridge HTTP | `POST /v1/bots/{profile}/conversation/archive` | host |
| The archive, read-only | `Sources/DuneUI/ConversationAdmin.swift` (`ArchivedConversationList`) | bridge HTTP | `GET /v1/bots/{profile}/conversation/archived` | host |
| Compact the conversation (`/compact`) | `Apps/DuneMac/Conversation/MacComposerBar.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` | bridge HTTP | `POST /v1/bots/{profile}/conversation/compress` | host |
| The conversation two devices agree on | `Sources/DuneKit/EndlessSessionPointer.swift` — on open and on reset | bridge HTTP | `GET /v1/bots/{profile}/session` | host |
| What one bot said to another (reply attribution) | `Apps/DuneMac/Conversation/TranscriptScroll.swift`, `Apps/DuneMobile/Views/MobileTranscript.swift` — the from-bot chip | bridge HTTP | `GET /v1/bot-transfers` | host |
| A `card.v1` document inside a message (approval, task, draft-email, infographic, **blocks**) | `Sources/DuneCards/CardView.swift` via `Sources/DuneUI/GenUICard.swift` (`GenUICardsResolver`) | bridge HTTP | `GET /v1/cards/{card_id}` | host — a `blocks` card is validated on arrival (`duned/src/cards.rs`, `docs/BLOCKS.md`) and refused with one sentence naming the block |
| A `card.v1` document inside a message | `Sources/DuneCards/CardView.swift` via `Sources/DuneUI/GenUICard.swift` (`GenUICardsResolver`) | bridge HTTP | `GET /v1/cards/{card_id}` | host |
| A block list inside a card (`kind="blocks"`) | `Sources/DuneCards/BlocksView.swift` (`BlocksCard`), reached through `Sources/DuneCards/CardView.swift` on both apps | bridge HTTP | `GET /v1/cards/{card_id}` | host |
| What a block card may say — every kind, its fields and an example that draws | no app control yet: the catalogue is data for a bot and for `GET /v1/blocks/catalog` | bridge HTTP | `GET /v1/blocks/catalog` | host — `duned/assets/blocks/catalog.json` embedded in `duned/src/blocks_check.rs`, one entry per kind, held to `Sources/DuneCards/BlocksModel.swift` and to the host's `BLOCK_TYPES` by `Tests/test_blocks_catalog.py` |
| Pre-checking a block card before it is written, with the field that failed | no app control yet: the pre-flight a bot (or an app) asks with `POST /v1/blocks/validate` | bridge HTTP | `POST /v1/blocks/validate` | host — the *same* validator the save path runs (`cards::validate_blocks` → `blocks_check::validate_card`); it answers `{ok, problems: [{path, kind, field, message}]}` instead of refusing the write |
| A layout to start a block card from: a report, a dashboard, a tracker, a plan, a comparison, an itinerary | the `agent-blocks` skill's Recipes section | bridge HTTP | `GET /v1/blocks/recipes`, `GET /v1/blocks/recipes/{name}` | host — `duned/assets/blocks/recipes/*.json`, embedded, each one a block list the validator accepts; starting points, not schemas |
| A GenUI surface inside a message | `Sources/DuneUI/GenUICard.swift` — the embedded web view | bridge HTTP | `POST /v1/genui/session`, `GET /v1/genui/host`, `GET /v1/genui/plugin.js`, `GET /v1/genui/assets/{name}` | host |
| A GenUI block and the state it saves | `Tools/genui` bundle served into `GenUICard` | bridge HTTP | `GET /v1/genui/blocks/{block_id}`, `GET /v1/genui/blocks/{block_id}/state` | host |
| The bot's own note (the Notes sheet) | `Sources/DuneUI/BotNotesSheet.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` | bridge HTTP | `GET /v1/bots/{profile}/notes` | host |
| The bot's file workspace (Library) | `Apps/DuneMac/Workspace/MacWorkspaceSheet.swift`, `Apps/DuneMobile/Views/WorkspaceSheet.swift`, `Sources/DuneKit/WorkspaceBrowser.swift` | bridge HTTP | `GET /v1/workspace/{profile}`, `GET /v1/workspace/{profile}/file` | host |
| A picture or file in the transcript | `Sources/DuneUI/AttachmentPictureThumbnail.swift`, `Sources/DuneUI/AttachmentFileRow.swift` | bridge HTTP | `GET /v1/attachments/{attachment_id}`, `GET /v1/attachments`, `GET /v1/attachments/{profile}/{name}` | host |
| Upload a file the transcript will reference | `Sources/DuneKit/MessageAttachments.swift`, `Sources/DuneKit/AttachmentFiles.swift` | bridge HTTP | `POST /v1/attachments` | host |
| Remove an attachment | `Apps/DuneMac/Conversation/MacAttachmentQuickLook.swift` — Delete | bridge HTTP | `DELETE /v1/attachments/{attachment_id}` | host |
| A bot saves a file for the owner | `duned/assets/agent-skills/file-share` (the bot, not the app) — `share_file` | bridge HTTP | `POST /v1/files/{bot}/{name}` | host — raw body, 100 MB cap, answers the signed link and the `file` block |
| The files a bot shared, with a link you can open | `Sources/DuneUI/FilesPane.swift`, used by the Library: `Apps/DuneMac/Workspace/MacWorkspaceSheet.swift` and `Apps/DuneMobile/Views/WorkspaceSheet.swift` — Library ▸ Files <bot> shared with you | bridge HTTP | `GET /v1/files?bot=`, `DELETE /v1/files/{bot}/{name}` | host — the store is `duned/src/files.rs` on the data volume; a row whose answer has no `url` says so; Settings carries no second list |
| Downloading a shared file from its link | the `file` card's Download, the Library pane's Download, the web Library's Download | bridge HTTP (no bearer: the signed link is the credential) | `GET /files/{bot}/{name}` | host — HMAC link, seven days, `Content-Disposition`, `ETag`, `Range`; see `docs/FILES.md` |
| A file the host holds, as a card in the chat | `Sources/DuneCards/BlocksTalk.swift` (`BlocksFileView`), `Sources/DuneCards/BlocksModel.swift`; web `duned/assets/web/blocks.js` | bridge HTTP | `GET /v1/cards/{card_id}` | host — the `file` block is catalogued and validated like every other kind |
| A bot's shared files in the browser's Library | `duned/src/web/library.rs` at `/app/bots/{bot}/library` | web (server-rendered) | `GET /app/bots/{bot}/library`, `GET /app/files`, `GET /app/files/delete`, `POST /app/files/delete` | host — the list reads `GET /v1/files?bot=`; `GET /app/files` redirects to the bot list; Delete is a confirmation page, never a one-click row, and it lands back on the Library |
| A stylesheet or script fixed on a running host, without a new image | none — the operator replaces a file | web (server-rendered) | `POST /v1/web/assets/reload` | host — an override at `<home>/web/<name>` wins over the compiled copy, re-read on change and answered with `X-Dunebot-Asset: volume`; an install with no `/data/web` serves the compiled files unchanged |
| The bot reads a PDF, deck or sheet | `duned/assets/agent-skills/office-files` (the bot, not the app) | bridge HTTP | `POST /v1/office/extract` | host |

## A bot's settings

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The soul / persona editor | `Apps/DuneMac/Views/MacBotSettingsSheet.swift`, `Apps/DuneMobile/Views/BotSettingsDoor.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` (`/soul`) | bridge HTTP | `GET /v1/bots/{profile}/instructions`, `GET /v1/bots/{profile}/instructions/{name}` | host |
| Save the soul | same sheets — Save | bridge HTTP | `PUT /v1/bots/{profile}/instructions`, `PUT /v1/bots/{profile}/instructions/{name}` | host |
| The memory pane (what the bot remembers) | `Sources/DuneUI/BotMemorySheet.swift`, `Sources/DuneUI/BotMemoryEditor.swift` | bridge HTTP | `GET /v1/bots/{profile}/memory`, `GET /v1/bots/{profile}/memory/{name}` | host |
| Save a memory document | same pane — Save | bridge HTTP | `PUT /v1/bots/{profile}/memory/{name}` | host |
| The model the open bot answers with (the composer's chip) | `Sources/DuneUI/ComposerModelPill.swift`, `Apps/DuneMac/Conversation/MacComposerBar.swift` | bridge HTTP | `GET /v1/bots` | host — a host-owned bot's pin is its binding's `model`, in the roster row |
| The composer's model picker: which model answers, and the list to choose from | `Sources/DuneUI/ComposerModelPill.swift`, `Apps/DuneMac/Views/MacModelSheet.swift`, `Apps/DuneMobile/Views/BotModelSheet.swift` | bridge HTTP | `GET /v1/models`, `GET /v1/harness/{driver}/models`, `PATCH /v1/bots/{profile}` | host — the catalogue is read from the driver's own command (`omp models --json`) or cache/config (`driver-cli` / `driver-models` / `driver-config`), with a marked stub when it has told us nothing (for `omp`: an empty list and its own "no provider credential" sentence, never OpenCode's stub); `?bot=` adds the pin, and a model outside an authoritative catalogue is refused with a sentence |
| The engine's own catalogue, for a bot that is an engine profile | `duned/src/providers.rs` — reached only by an app whose bot is the engine's | bridge HTTP → engine | `GET /v1/providers` | engineOnly — derived from the engine's `model.options`; a Dunebot host answers it `502`, and the app takes the host's `GET /v1/models` instead |
| The token counter beside the composer: this turn, and the conversation's total | `Sources/DuneUI/ComposerSessionRow.swift`, `Apps/DuneMac/Conversation/MacComposerBar.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` | bridge HTTP | `GET /v1/bots/{profile}/usage`, `GET /v1/usage` | host — the same numbers ride the `usage` block on a turn's final `message.done` frame, and the totals are the stored `turn_usage` rows |
| Pin a provider + model for an engine profile | same sheets — the pin | gateway RPC (`profiles.configure`) | MISSING | engineOnly |
| Pin a model for a host-owned bot | same sheet, on a bot the daemon owns — the pin | bridge HTTP | `PATCH /v1/bots/{profile}` | host — the binding's `model`, read by the next turn |
| The vision/aux model | same sheets — the aux picker | bridge HTTP | `GET /v1/bots/{profile}/model-settings` | engineOnly — the handler reads and writes `<engine>/profiles/<bot>/config.yaml` and answers `404 no such bot` for a host-owned bot, so the picker cannot serve one. The effort level is separate now: a host accepts it on `PATCH /v1/bots/{profile}` (`effort`, stored in the binding and reported by the roster), and only this sheet's combined route is still the engine's |
| The effort level, pinned on a host-owned bot | same sheets — the effort picker, on a bot the daemon owns | bridge HTTP | `PATCH /v1/bots/{profile}` | host — the binding's `effort` (`minimal` … `none`; `default` clears it), read back from the roster and the settings route. No driver in the table declares an effort key yet, so the value is recorded and surfaced rather than translated into a CLI flag |
| One bot's pinned model, read back by the host | *no app surface* — the apps read the roster instead | bridge HTTP → engine | `GET /v1/bots/{profile}/model` | engineOnly — a `profiles.describe` proxy |
| Pin through the host route | *no app surface* — the apps pin through `PATCH` or the socket | bridge HTTP → engine | `POST /v1/bots/{profile}/model` | engineOnly — a `profiles.configure` proxy, and it never consults a binding |
| Skills this bot has | `Apps/DuneMac/Workspace/MacBotToolsSheet.swift`, `Apps/DuneMobile/Views/BotToolsSheet.swift` — the Skills section | bridge HTTP | `GET /v1/bots/{profile}/skills` | host — a host bot's skills are the folders in the directory **its driver** loads (`harness/.claude/skills` for `opencode`, `harness/.omp/agent/skills` for `omp`), each with the line its `SKILL.md` says about itself and whether it is on |
| Switching a skill off (without deleting it) | the phone's Skills section — the switch per row | bridge HTTP | `PATCH /v1/bots/{profile}/skills/{name}` `{"enabled": bool}` | host — the host renames the skill's marker inside its own folder (`SKILL.md` ⇄ `SKILL.md.disabled`), which is the harness's own rule for what it loads; the text and the description survive, and `GET …/skills` reports `enabled`. An engine profile still uses `skills.manage` |
| MCP servers, on and off | the phone's MCP sheet — the switch per row | bridge HTTP | `GET /v1/bots/{profile}/mcp-servers`, `PATCH /v1/bots/{profile}/mcp-servers/{name}` | host — the host keeps the bot's servers in `harness/mcp-servers.json` and passes only the enabled ones on ACP `session/new`, so off is off in the bot's next session; an engine profile still uses `profiles.configure` |
| The bot's named instruction documents (host bot's Tools sheet) | same sheet, on a host-owned bot | bridge HTTP | `GET /v1/bots/{profile}/instructions`, `PUT /v1/bots/{profile}/instructions/{name}` | host |
| Routines: see, create, pause, resume, run now, delete | `Apps/DuneMac/Workspace/MacBotRoutinesSheet.swift`, `Sources/DuneUI/BotRoutinesSheet.swift`, `Sources/DuneUI/RoutineEditorSheet.swift` — the ＋, the per-row menu | bridge HTTP | `GET /v1/routines`, `POST /v1/routines`, `PATCH /v1/routines/{id}`, `DELETE /v1/routines/{id}`, `POST /v1/routines/{id}/run`; the engine fallback is `GET /v1/bots/{profile}/routines`, `POST /v1/bots/{profile}/routines`, `POST /v1/bots/{profile}/routines/{job_id}/state`, `DELETE /v1/bots/{profile}/routines/{job_id}` | host — the daemon owns the scheduler (`duned/src/routines_host.rs`) and one private 0600 roster (`routines.json` under `$DUNE_HOME`), written atomically; a window missed while the host was off fires once on boot and is recorded `late: true`. An engine profile keeps `cron.manage` through the per-bot proxy, which the app asks only after `engine_only`/404, and the client never speaks `cron.manage` itself |
| Delete a routine | both Routines sheets — a row action, behind a confirm | bridge HTTP | `DELETE /v1/routines/{id}` (an engine id falls through to `DELETE /v1/bots/{profile}/routines/{job_id}`) | host — the row leaves only on a `200`; an unknown id is a `404` with one sentence, so a refused delete cannot drop a schedule that still fires |
| The soul every new bot starts from | `Apps/DuneMac/Views/MacSettingsView.swift` (Bots tab), `Apps/DuneMobile/Views/SettingsScreen.swift` | bridge HTTP | `GET /v1/bot-defaults`, `PUT /v1/bot-defaults/soul` | host |
| Harness logins: one key per driver for the whole host | `Apps/DuneMac/Views/ProvidersSettingsTab.swift`, `Apps/DuneMobile/Views/ProviderLoginsScreen.swift` | bridge HTTP | `GET /v1/harness/providers`, `POST /v1/harness/{driver}/credentials`, `DELETE /v1/harness/{driver}/credentials/{provider}` | host — `opencode` gets a writable `auth.json`; `omp` and `codex` keep their login in a store of their own, so this writer refuses them with `use_provider_route` in one sentence pointing at `/v1/providers/…`, and the `omp` row still reports the agent directory's `models.yml` and `agent.db`, the presence of each provider variable, and the `omp login <provider>` command |
| The Providers panel: the harnesses, their install state and their login | `Apps/DuneMac/Views/ProvidersSettingsTab.swift`, `Apps/DuneMobile/Views/ProviderLoginsScreen.swift` | bridge HTTP | `GET /v1/providers` | host — one row per driver (opencode, omp, codex, dsh) in table order; each carries `installed`, `version`, `transport` (`acp` / `acp-adapter`) and `login:{state, account, setup:{kind,url,code,instructions,providers?}}` |
| Each harness's version, and moving it forward | no app surface yet — the host route the apps will read | bridge HTTP | `GET /v1/harness`, `POST /v1/harness/{driver}/update`, `GET /v1/harness/{driver}/update/{job}` | host — one row per driver with the version the binary printed (`--version`), the image's `DUNEBOT_HARNESS_<ID>_VERSION` pin and a relation; no credential is read or returned. The update installs the newest release into `/data/harness` (on the volume, ahead of `/usr/local/bin` on `PATH`) — npm for `codex`/`dsh` (the full image carries npm for exactly this), the vendor's release binary for `opencode`/`omp` — answers a job that is polled, and closes the driver's warm children so the next turn starts the new binary. A host that genuinely has no `npm` refuses in one sentence |
| Sign in to Codex: a link to open and a code to type | the Providers panel — the Codex row's Sign in | bridge HTTP | `POST /v1/providers/{id}/login`, `GET /v1/providers/{id}/login/{login_id}`, `POST /v1/providers/{id}/login/cancel` | host — `codex login --device-auth` is started, its stdout/stderr is read as it appears, and the link and one-time code are answered in the 202; the poll reads `harness/codex/auth.json` and flips to `ready` with the account it names. A link with no code is answered as a link (never an invented code); a flow that prints neither is refused in one sentence offering the API key, and an unapproved flow stops being `pending` after fifteen minutes |
| Sign in to opencode or omp: pick a provider, paste its key | the Providers panel — the picker, then the key field | bridge HTTP | `PUT /v1/providers/{id}/providers/{provider}`, `DELETE /v1/providers/{id}/providers/{provider}` | host — opencode's key is written to `harness/opencode/auth.json` (0600), omp's is handed to `omp auth import -` (its own encrypted store); Codex's lands in the `auth.json` it already reads; all three are answered as a mask only, never a value |
| The models one harness can run | the Providers panel — a driver's model list | bridge HTTP | `GET /v1/providers/{id}/models`, `GET /v1/models?bot=` | host — each driver's own catalogue: opencode's `models --standalone`, Codex's `debug models --bundled` parsed as `provider/model`, omp's `models --json` (chat entries only, with each `contextWindow`), and a labelled stub when a driver has told us nothing |
| The engine's own provider catalogue (a host with an engine) | no app surface yet — the old `/v1/providers` shape, kept for engine bots | bridge HTTP → engine | `GET /v1/engine/providers` | engineOnly — a `model.options` proxy that answers a host with no engine `502 engine unreachable`; the harness panel is `GET /v1/providers` |
| Approvals: one policy for every bot | `Apps/DuneMac/Views/ApprovalSettingsTab.swift`, `Apps/DuneMobile/Views/SettingsScreen.swift` | bridge HTTP | `GET /v1/bots/approvals` | host |
| Set the approval policy | same tabs — the mode picker | bridge HTTP | `PUT /v1/bots/approvals` | host |

## Secure entry: cards and the vault

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| A bot asks for a password or code; the owner answers a masked card | `Apps/DuneMac/Credentials/CredentialCards.swift`, `Apps/DuneMobile/Views/MobileCredentialCard.swift` | card answer | `GET /v1/credentials/cards`, `GET /v1/credentials/cards/{card_id}` | host |
| Submit the answer | same sheets — Send | card answer | `POST /v1/credentials/cards/{card_id}/answer` | host |
| Dismiss a card | same sheets — Cancel | card answer | `POST /v1/credentials/cards/{card_id}/cancel` | host |
| The bot reads the answer it asked for | `duned/assets/agent-skills/agent-cards` (the bot's script) | card answer | `POST /v1/credentials/cards/{card_id}/consume` | host |
| The Vault pane: names, labels, dates — never a value | `Apps/DuneMac/Credentials/VaultPane.swift`, `Apps/DuneMobile/Views/VaultScreen.swift` | bridge HTTP | `GET /v1/vault` | host |
| Rename a vault item, or replace its value | `Apps/DuneMac/Credentials/VaultEditSheet.swift`, `Apps/DuneMobile/Views/VaultEditSheet.swift` — Save | bridge HTTP | `PATCH /v1/vault/{*name}` | host |
| Delete a vault item | both Vault panes — Delete | bridge HTTP | `DELETE /v1/vault/{*name}` | host |
| Add a secret to the vault | both Vault panes — Add — creates a `store` card and answers it | card answer | `POST /v1/credentials/cards` | host |
| A bot signs in to a site in the browser (the extension fills it) | `browser-extension/`, `duned/src/browser.rs` | bridge HTTP | `POST /v1/browser/act`, `GET /v1/browser/targets`, `GET /v1/browser/ws` | host |

## The local computer (this Mac, serving the bot)

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The switch that lets a bot use this Mac | `Apps/DuneMac/Views/LocalComputerSettingsView.swift` — Computer-use | local-computer channel | `GET /v1/local-computers`, `GET /v1/local-computers/ws` | host |
| The row that says whether the instructions are installed | `Apps/DuneMac/Views/LocalComputerSettingsView.swift` — the status row | bridge HTTP | `GET /v1/local-computers/skill` | host |
| Install the instructions that make a bot able to reach this Mac | same view — Install | bridge HTTP | `POST /v1/local-computers/skill` (writes `profiles/*/skills` and the shared root only) | MISSING — a host-owned bot lives in `<dune>/bots/<id>/harness` and is never a target, so a harness-only host reports *installed* and no bot received anything (owner: fix/local-computer-vault-install) |
| Revoke this Mac / allow it again | same view — the trash button, the switch going back on | bridge HTTP | `DELETE /v1/local-computers/{device_id}`, `POST /v1/local-computers/{device_id}/enable` | host |
| A bot runs a command on this Mac | `Apps/DuneMac/LocalComputer/ComputerActions.swift` via the channel — `execute` frame | local-computer channel | `POST /v1/local-computers/{device_id}/execute` | host |
| …and watches its output as it runs | `Apps/DuneMac/LocalComputer/ProgressReporter.swift` — `progress` frames | local-computer channel | `POST /v1/local-computers/{device_id}/execute-stream` | host |
| A bot looks at the screen | `Apps/DuneMac/LocalComputer/ComputerObserver.swift` — `observe` frame | local-computer channel | `POST /v1/local-computers/{device_id}/observe` | host |
| A bot clicks and types | `Apps/DuneMac/LocalComputer/ComputerTakeover.swift` — `act` frame | local-computer channel | `POST /v1/local-computers/{device_id}/act` | host |
| A bot reads or writes a file here | `Apps/DuneMac/LocalComputer/ComputerFiles.swift` — `file` frame | local-computer channel | `POST /v1/local-computers/{device_id}/file` | host |
| A bot drives a browser here | `Apps/DuneMac/LocalComputer/ComputerBrowser.swift` — `browser` frame | local-computer channel | `POST /v1/local-computers/{device_id}/browser` | host |
| Control handed back after a takeover | `Apps/DuneMac/LocalComputer/ComputerTakeover.swift` — `resume` frame | local-computer channel | `POST /v1/local-computers/{device_id}/resume` | host |
| What the Mac's permissions allow (Accessibility, Screen Recording) | `Apps/DuneMac/LocalComputer/ComputerPermissions.swift` | client-only | — | client-only |

## The bot's computer (a screen on the host)

One screen per bot, running on the host, drawn from either app. `duned` decides once at boot which
side runs it — this host's own Xvfb + x11vnc when nothing answers on the engine socket, the engine's
display hub when something does, a container per bot when `DUNE_DISPLAY_BACKEND=container` — and says
which in one boot line. The two host-side answers exist because the engine is not part of a
harness-only Dunebot host: before this, those routes answered `502 engine unreachable … Connection
refused` on a host that had never had an engine, and the pane sat on "asking the host about the
screen…". What the host needs, and what it says when it has nobody: [`APPS.md`](APPS.md#the-bots-computer-on-a-dunebot-host).

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The bot's desktop pane, with its status | `Sources/DuneUI/BotComputerPane.swift` | bridge HTTP | `GET /v1/display/status`, `GET /v1/display/thumbnail` | host — `duned` starts its own screen (`display_host.rs`: Xvfb + x11vnc per bot) whenever no engine answers on the socket; the picture is one raw RFB frame turned into a PNG here, not a screenshot inside the engine. On a host that *does* have an engine the same routes still translate `display.*`; `DUNE_DISPLAY_BACKEND` forces either |
| Start or stop the bot's desktop | same pane, `Apps/DuneMac/Views/ComputerControlMenu.swift` | bridge HTTP | `POST /v1/display/start`, `POST /v1/display/stop` | host — `start` is idempotent and spawns the screen on this host; when the image cannot run one the refusal is one sentence naming the missing binaries and the install (`display_host::refusal`) |
| Watch the screen live | `Sources/DuneKit/BotComputerViewer.swift`, `Sources/DuneUI/BotComputerWebView.swift` | bridge HTTP | `POST /v1/display/observe`, `GET /v1/display/ws` | host — a single-use ticket and a splice to this host's RFB port; `resume` is a second `observe` against the same `-noreset` screen, so reopening the pane finds the desktop as it was |
| Take over / hand back | `Sources/DuneUI/BotComputerPane.swift` — the take-over switch | bridge HTTP | `POST /v1/display/lease` | host — the holder is this host's own record (there is no second party to arbitrate the one screen); the pane's switch says whose turn it is and no call is refused for "not the holder" |
| A bot clicks or types on its own screen | `duned/assets/agent-skills/bin/dune_desktop.py` and any bundled script (the apps' own input rides the viewer socket) | bridge HTTP | `POST /v1/display/input` | host — one RFB `PointerEvent`/`KeyEvent` per call, sent by `rfb.rs` over loopback; a click is move/press/release, and a point outside the screen is refused before anything is sent |
| The desktop itself: panel, wallpaper, icons, terminal | the pane's frame, and `bot-computer` (bundled skill) | bridge HTTP | `POST /v1/display/start` | host — `desktop.rs` starts openbox + tint2 (launchers, window list, clock) + pcmanfm (icons and the embedded sand-on-dusk wallpaper) + lxterminal, per bot, in `<state>/display/desktop/<bot>/`; every asset is `include_bytes!`, so nothing is fetched and a host with no network gets the same frame |
| A bot drives its own Chromium | `bot-computer` (bundled skill) | bridge HTTP | `GET /v1/bots/{bot}/browser`, `GET …/browser/tabs` | host — the Chromium baked into the full image, one profile per bot on the bot's own screen, CDP on **loopback only** (`bot_browser.rs` + the hand-written client in `cdp.rs`); `status` reports `running`, the window size, the target list and, when the image has no Chromium, one sentence naming `apk add chromium` |
| A bot navigates, reads and clicks a page | `bot-computer` | bridge HTTP | `POST /v1/bots/{bot}/browser/navigate`, `…/screenshot`, `…/click`, `…/type`, `…/keys`, `…/eval` | host — `navigate` starts the browser if needed and waits for `readyState`; `screenshot` is a PNG data URL whose width/height come from the image's own IHDR; `click` takes viewport coordinates and refuses a point outside the page; `type` is `Input.insertText`, `keys` is a real keyDown/keyUp pair |
| A bot signs in without seeing the secret | `bot-computer`, `signin` (cards) | bridge HTTP | `POST /v1/bots/{bot}/browser/fill` | host — the request carries a **vault reference** (`item` + `field`), `duned` resolves it in `secrets.rs` and types it with `Input.insertText`; the value is never in the request, the answer, the log or the audit line, and a refusal names the item and the field |
| A bot opens an app and finds the window | `bot-computer` | bridge HTTP | `GET /v1/bots/{bot}/desktop/windows`, `POST …/desktop/launch`, `POST …/desktop/focus` | host — `xprop -root _NET_CLIENT_LIST` plus `xwininfo` per window for the list (not `wmctrl`: absent from Alpine 3.22), a fixed app table (`terminal`, `files`, `browser`) for `launch` (never a command line), `xdotool windowactivate` for `focus` |
| A bot reads its desktop through the accessibility tree | `desktop-sidecar` (docs/DESKTOP-SIDECAR.md) | bridge HTTP | `GET /v1/bots/{bot}/desktop/health`, `GET /v1/bots/{bot}/desktop/apps`, `GET /v1/bots/{bot}/desktop/snapshot` | host — only where the `dunebot-desktop` sidecar runs: `duned` proxies to it with `DESKTOPD_TOKEN` (`desktop_sidecar.rs`) and answers **503 `desktop_unavailable` naming `DUNED_DESKTOP_URL`** everywhere else, which is what the standalone container does. `health` is 200 only when X, openbox and the AT-SPI bus are all up; `snapshot` is `agent-desktop`'s tree, verbatim |
| A bot clicks a control it found | `desktop-sidecar` | bridge HTTP | `POST /v1/bots/{bot}/desktop/act`, `GET /v1/bots/{bot}/desktop/screenshot` | host — the same sidecar and the same 503. Four verbs only (`click`, `set-value`, `focus`, `select`), each the CLI's own; an unknown verb is a **400 naming it**. In the CLI's default semantic mode **`click` is the one that works** on a Chromium page (measured: a checkbox's `states` gains `checked`); `select` and `focus` come back `POLICY_DENIED` and `set-value` `ACTION_NOT_SUPPORTED` (no AT-SPI `SetValue` on a web field) — the CLI wants `--headed` for those, which this surface does not pass. `screenshot` is the root window as PNG (`import -window root`), unredacted |

| Settings -> Desktop says what this host has, and how to change it | `Apps/DuneMac/Views/MacSettingsView.swift`, `Apps/DuneMobile/Views/SettingsScreen.swift`, `/app/settings` in the browser | bridge HTTP | `GET /v1/desktop` | host — `desktop_report.rs` reports the **bot computer** (probed: `Xvfb`, `x11vnc`, `chromium` on this host's PATH) and the optional **agent desktop** (`DUNED_DESKTOP_URL` set or not), plus the installer's own three commands, quoted from one place so a Swift literal cannot drift from the flag. The two are separate rows because they are separate things: the bot computer ships in every image, the sidecar does not |

## Voice

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| Dictate a message | `Apps/DuneMac/Conversation/MacVoiceController.swift`, `Sources/DuneVoice/VoiceLoopController.swift`, `Apps/DuneMobile/Networking/VoiceService.swift` — the mic | bridge HTTP | `POST /v1/voice/transcribe` | host |
| Read an answer aloud | `Apps/DuneMac/Support/SpeechReader.swift`, `Sources/DuneVoice/VoiceAudio.swift` | bridge HTTP | `POST /v1/voice/synthesize` | host |
| Hands-free loop (VAD, barge-in) | `Sources/DuneVoice/VoiceLoopController.swift` | client-only | — | client-only |

## Notifications

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| Register this device's banner relay | `Apps/DuneMac/Views/NotificationsSettingsTab.swift`, `Apps/DuneMobile/Views/SettingsScreen.swift` — Reply notifications | bridge HTTP | `POST /v1/push/register` | host |
| Which bot is on screen (so its own reply is not bannered) | `Apps/DuneMac/Conversation/ConversationPane.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift` | bridge HTTP | `POST /v1/push/presence` | host |
| Send a test banner | `Sources/DuneUI/PushRelaySettings.swift` — Send test | bridge HTTP | `POST /v1/push/test` | host |
| The face a banner shows | `Sources/DuneUI/PushIcon.swift` — drawn avatars, uploaded | bridge HTTP | `GET /v1/push/icon/{bot}`, `PUT /v1/push/icon/{bot}` | host |
| Mute one bot, or all banners | `Apps/DuneMac/Views/NotificationsSettingsTab.swift`, `Apps/DuneMobile/Views/SettingsScreen.swift` — Quiet bots | client-only | — | client-only |
| The banner itself (UNUserNotificationCenter) | `Apps/DuneMac/Support/ReplyNotifier.swift`, `Apps/DuneMobile/App/ReplyNotifications.swift` | client-only | — | client-only |

## Pets and Live Activity

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The desktop pet, and its balloon | `Apps/DuneMac/Pets/DesktopPetController.swift`, `Apps/DuneMac/Pets/PetBalloonView.swift` | client-only | — | client-only |
| Ask the pet's bot a question and get one answer | `Apps/DuneMac/Pets/PetBalloonView.swift` (Send) → `AppModel.askBot` | bridge HTTP → engine | `POST /v1/bots/{profile}/ask` | engineOnly — `bot_message::run_ask` delivers over the engine socket (`session.resume`/`create`/`prompt.submit`); a host-owned bot 502s |
| Which bots wear a pet, its size and place | `Apps/DuneMac/Pets/PetSettings.swift` | client-only | — | client-only |
| A turn on the lock screen / Dynamic Island | `Apps/DuneLiveActivity/DuneTurnLiveActivity.swift`, `Apps/DuneMobile/Views/LiveActivityCoordinator.swift` | client-only | — | client-only |

## Group chats

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The room list, and opening a room | `Sources/DuneUI/GroupChatViews.swift` (`GroupChatsSheet`), `Apps/DuneMac/Sidebar/BotSidebarView.swift` | bridge HTTP | `GET /v1/rooms` | host — `rooms_host.rs` lists this host's own rooms; an engine host keeps translating `groups.list` (`rooms.rs`, chosen by `categories::engine_owns`) |
| Start a room with 2–6 bots | `Sources/DuneUI/GroupChatViews.swift` (`StartGroupChatSheet`) | bridge HTTP | `POST /v1/rooms` | host — stored in `bridge.db` on a direct host; `groups.create` on an engine host |
| Say something in a room | `Sources/DuneUI/GroupChatViews.swift` (`RoomChatView`) — Send | bridge HTTP | `POST /v1/rooms/{room_id}/send` | host — each member answers through its own harness turn, in roster order, bounded at 90 s; `groups.send` on an engine host |
| A room's log, paging back | same view — the log | bridge HTTP | `GET /v1/rooms/{room_id}/log` | host — `since_seq`, `before` and `limit` from `room_events`; `groups.log` on an engine host |
| Rename a room | `Apps/DuneMac/Workspace/WorkspaceRoot.swift`, `Apps/DuneMobile/Views/BotListScreen.swift` — Rename | bridge HTTP | `POST /v1/rooms/{room_id}/rename` | host — the name lives beside the room; `groups.rename` on an engine host |
| Disband a room | same menus — Disband | bridge HTTP | `POST /v1/rooms/{room_id}/disband` | host — the room leaves the list and its log is kept; `groups.disband` on an engine host |

## Backup, import, update, logs

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| Export every bot's config as JSON | `Sources/DuneUI/BotSettingsPanes.swift` (`BackupPane`), `Apps/DuneMobile/Views/SettingsScreen.swift` | bridge HTTP | `GET /v1/backup` | host |
| Export a zip to hand to another host | same pane — Export archive | bridge HTTP | `GET /v1/backup.zip` | host |
| The import instructions (what another platform's export must look like) | same pane — Import | bridge HTTP | `GET /v1/backup/import-prompt` | host |
| Preview an import, then apply it | `Sources/DuneKit/BotImport.swift`, both Settings screens | bridge HTTP | `POST /v1/backup/import` | host — a bot the import creates is bound and prepared exactly as `POST /v1/bots` would (first installed driver, no model, the imported soul), so it is in `GET /v1/bots` and can start a turn the moment the import answers; a bot that already exists keeps its own binding |
| Restore a JSON backup | `Sources/DuneUI/BotSettingsPanes.swift` (`BackupPane`) | bridge HTTP | `POST /v1/backup/restore` | host — bots, personas and documents restore without an engine; a backup's routines need `cron.manage` and are skipped when it is absent |
| The host has a newer version; install it | `Sources/DuneUI/HostUpdateRow.swift`, `Apps/DuneMac/Views/AboutSettingsTab.swift`, `Apps/DuneMobile/Views/UpdatePrompt.swift` | bridge HTTP | `GET /v1/update`, `POST /v1/update` | host |
| Upload this device's log as a file on the host | `Sources/DuneUI/ClientLogView.swift`, `Sources/DuneKit/ClientLogUpload.swift` — Send log | bridge HTTP | `POST /v1/client-logs` | host |
| The app's own update (Sparkle / App Store) | `Sources/DuneAppKit/Updates/UpdateChecker.swift` | client-only | — | client-only |

## Machine-local settings

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| What the chat draws (reasoning, tool cards, chat ceiling) | `Apps/DuneMac/Views/MacSettingsView.swift` (Chat), `Apps/DuneMobile/Views/SettingsScreen.swift` | client-only | — | client-only |
| Appearance and theme | `Apps/DuneMac/Views/AppearanceSettingsTab.swift`, `Sources/DuneUI/ThemePicker.swift` | client-only | — | client-only |
| Caching: what this device keeps, and clearing it | `Apps/DuneMac/Views/CachingSettingsTab.swift`, `Apps/DuneMobile/Views/CachingSettingsScreen.swift` | client-only | — | client-only |
| Keyboard shortcuts | `Apps/DuneMac/Views/ShortcutsSettingsTab.swift`, `Apps/DuneMac/Shortcuts/ShortcutCenter.swift` | client-only | — | client-only |
| Launch at login | `Apps/DuneMac/Support/LaunchAtLogin.swift` | client-only | — | client-only |
| About, version, build stamp | `Apps/DuneMac/Views/AboutSettingsTab.swift` | client-only | — | client-only |

## The web app (`/app`)

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| Sign in from a browser (code, `?code=` link, paired device, host token) | `duned/src/web/mod.rs` (`login_page`, `login`, `claim`) | web (server-rendered) | `GET /app/login`, `POST /app/login`, `GET /` | host |
| Sign out | `duned/src/web/mod.rs` (`logout`) | web (server-rendered) | `POST /app/logout` | host |
| The bot list — where `/app` lands when the host has no bots, and the rail's + on every page | `duned/src/web/mod.rs` (`bot_list`, `app_root`) | web (server-rendered) | `GET /app/bots`, `GET /app` | host — `/app` signs in to the first bot's conversation, the first row the rail draws (as the Mac opens); an empty host lands on the create form, and a first bot whose binding cannot be read lands on this page with the host's own sentence. The form is otherwise unchanged and the rail's + still opens it |
| The two host keys (Composio, Tailscale) from the page | `duned/src/web/mod.rs` (`integrations_page`) | web (server-rendered) | `POST /app/integrations/{page}`, `POST /app/integrations/{page}/delete` | host |
| Set the host up the first time | `duned/src/web/setup.rs` (`setup_page`, `setup_submit`) | web (server-rendered) | `GET /setup`, `POST /setup` | host |
| See and change how the host is reached | `duned/src/web/setup.rs` (`settings_page`) | web (server-rendered) | `GET /app/settings`, `POST /app/settings/exposure` | host |
| Name the host | same settings page (`host name` form) | web (server-rendered) | `POST /app/settings/name` | host |
| Set the public address bot file links are minted on | same settings page (`public address` form), `duned/src/files.rs` (`set_public_url`) | web (server-rendered) | `POST /app/settings/public-url` | host — used only when a link request arrives over loopback; `DUNED_PUBLIC_URL` wins over the stored value, and no public base means `url: null` with a reason rather than a 127.0.0.1 link |
| Wear one of the app's eight palettes in the browser | `duned/src/web/theme.rs` (`chosen`, `save_theme`) | web (server-rendered) | `POST /app/settings/theme` | host — the palette is a device-local cookie (`dunebot.theme`), the web's mirror of the app's `UserDefaults` key; the colours are `app.css`'s `[data-theme="…"]` blocks, printed from `Sources/DuneUI/Theme.swift` by `Tools/release/web_tokens.py` |
| The bot panel — model, notes, soul/persona, memory, skills, MCP, routines, category and delete, from the bot pill | `duned/src/web/panel.rs` (`page`), `duned/src/web/mod.rs` (`nav`) | web (server-rendered) | `GET /app/bots/{bot}/panel`, `POST /app/bots/{bot}/panel/persona`, `POST /app/bots/{bot}/panel/instructions/{name}`, `POST /app/bots/{bot}/panel/memory/{name}`, `POST /app/bots/{bot}/panel/notes`, `POST /app/bots/{bot}/panel/skills/{name}`, `POST /app/bots/{bot}/panel/mcp/{name}`, `POST /app/bots/{bot}/panel/mcp/{name}/delete`, `POST /app/bots/{bot}/panel/category` | host — every row calls the same handler the JSON route calls (ticket-minted internal call); the delete row opens the existing confirm page |
| Search every bot's conversation from the sidebar | `duned/src/web/search.rs` (`page`), `duned/src/store.rs` (`search_harness`) | web (server-rendered) | `GET /app/search` | host — reads `harness_messages` through the store's one reader, current conversations only; results grouped by bot with empty, short and no-results states |
| Fold the sidebar to a strip of faces, and pin a bot to the top | `duned/src/web/rail.rs`, `duned/src/web/pins.rs`, `duned/src/web/roster.rs` (`order_rows`) | web (server-rendered) | `POST /app/rail`, `POST /app/pins` | host — both are device-local cookies (`dunebot.rail`, `dunebot.pins`), the web's mirror of the app's `UserDefaults` keys; ordering is the one `order_rows`, pinned first |
| Create a bot, and delete one (with a confirm page) | `duned/src/web/mod.rs` (`create_bot`, `delete_bot`) | web (server-rendered) | `POST /app/bots`, `GET /app/bots/{bot}/delete`, `POST /app/bots/{bot}/delete` | host |
| A bot's conversation, and older pages of it | `duned/src/web/mod.rs` (`conversation`, `?before=`) | web (server-rendered) | `GET /app/bots/{bot}` | host |
| Send from the page | `duned/src/web/mod.rs` (`send`), `duned/src/web/assets.rs` | web (server-rendered) | `POST /app/bots/{bot}/send` | host |
| Stop the turn from the page | `duned/src/web/mod.rs` (`composer_markup`, `stop_turn`), `duned/src/web/turn.rs` (`Registry::stop`) | web (server-rendered) | `POST /app/bots/{bot}/stop` | host — the composer's square while a turn runs posts the bot-addressed route; the turn is registered in the same hub an app's turn is, so Stop ends it through the one process-group ladder and the page returns to an idle composer even when nothing was running |
| React to a message from the page | `duned/src/web/mod.rs` (`message_markup`, `react`), `Sources/DuneUI/QuickReactionRow.swift` | web (server-rendered) | `POST /app/bots/{bot}/react` | host — the six-emoji picker and the chip under the words are plain form posts; the write goes through the same `reactions::Registry` and `plan_put` validation `PUT /v1/reactions` uses, so a reactor in a browser is the one the Mac and the phone see |
| The model picker and the token counter on the page | `duned/src/web/mod.rs` (`composer_markup`, `set_model`), `duned/src/web/assets.rs` | web (server-rendered) | `POST /app/bots/{bot}/model`, `GET /app/bots/{bot}` | host — the picker is a form post (the page's CSP allows no inline handler) whose refusal comes back as `?notice=` carrying the host's sentence; the counter is server-rendered from `turn_usage` and moves with the turn's `turn_done` frame |
| Watch the reply stream in | `duned/src/web/assets.rs` (one `EventSource`) | web (server-rendered) | `GET /app/bots/{bot}/events/{turn_id}` | host |
| Group chats in the rail, and a room's conversation | `duned/src/web/rooms.rs` (`rail_section`, `page`), `duned/src/web/mod.rs` (`nav`) | web (server-rendered) | `GET /app/rooms/{room}` | host — the rail's section is drawn under the bots on every page from `GET /v1/rooms`' own reader, and the page is the bot conversation's view: the owner's line on the right, every answer naming its speaker. Unread is this browser's (`localStorage`, keyed by host and room), so the dot is drawn by the page's script and cleared when the room is opened |
| Make a group chat from the browser | `duned/src/web/rooms.rs` (`new_page`, `create`) | web (server-rendered) | `GET /app/rooms/new`, `POST /app/rooms` | host — the roster and the name go through `rooms::validated_members` and `rooms::create_value`, the same checks and the same body `POST /v1/rooms` runs, so a browser cannot make a room the apps would refuse |
| Send into a group chat, and watch its log arrive | `duned/src/web/rooms.rs` (`send`, `events`) | web (server-rendered) | `POST /app/rooms/{room}/send`, `GET /app/rooms/{room}/events` | host — the fan-out is spawned (it can take most of a minute) and the page tails the room's log over SSE, one frame per line; the words arrive as data and are drawn as text nodes, never as markup |
| Rename a group chat, and delete it (with a confirm page) | `duned/src/web/rooms.rs` (`rename`, `delete_confirm`, `delete`) | web (server-rendered) | `POST /app/rooms/{room}/rename`, `GET /app/rooms/{room}/delete`, `POST /app/rooms/{room}/delete` | host — both from the room's own header; the delete is a question first and then a `disband`, the `/v1/rooms/{room}/disband` write, which hides the room and keeps its log |
| An approval or owner question as a form | `duned/src/web/mod.rs` (`approval_form`, `approval_answer`) | web (server-rendered) | `GET /app/bots/{bot}/approvals/{key}`, `POST /app/bots/{bot}/approvals/{key}` | host |
| Upload, list and download a bot's attachments | `duned/src/web/mod.rs` (`attachments_page`, `upload_attachment`, `download_attachment`) | web (server-rendered) | `GET /app/bots/{bot}/attachments`, `POST /app/bots/{bot}/attachments`, `GET /app/bots/{bot}/attachments/{id}` | host |
| Answer a credential or clarify card in the browser | `duned/src/web/mod.rs` (`cards_page`, `card_answer`, `card_cancel`) | web (server-rendered) | `GET /app/cards`, `POST /app/cards/{id}/answer`, `POST /app/cards/{id}/cancel` | host |
| Harness provider logins from the browser | `duned/src/web/mod.rs` (`providers_page`, `set_provider`, `delete_provider`) | web (server-rendered) | `GET /app/providers`, `POST /app/providers`, `POST /app/providers/delete` | host |
| Each harness's version, its image pin, and the one Update verb, on the login page | `duned/src/web/harness_update.rs` (`versions`, `board`, `start`, `job`), `duned/src/harness/update.rs` (`rows`, `start`, `read_job`), `duned/src/web/assets.rs` (the 2 s job poll) | web (server-rendered) + `fetch` | `GET /app/harness`, `POST /app/harness/{driver}/update`, `GET /app/harness/{driver}/update/{job}` | host — the cards draw the host's own `update::rows` beside each login, so the installed number and the image's pin cannot disagree with the apps; the Update button is drawn only where the host says `updatable`, a null `update_available` reads as "no image version to compare against" and never "up to date", and the install is `update::start` behind the page's session and CSRF token rather than a second implementation; a refusal is the host's sentence in `detail`, and no credential is read on this path |
| A card inside a message, drawn in the browser | `duned/assets/web/blocks.js` (every type in `docs/BLOCKS.md`, and the `approval`, `task` and `draft-email` kinds), `duned/src/web/mod.rs` (`scan_cards`, `card_slot`, `message_markup`) | web (server-rendered) | `GET /app/bots/{bot}/cards/{id}` | host — the same validated document `GET /v1/cards/{card_id}` serves an app, resolved by bot instead of by session because a browser has a cookie; `actions`/`tiles`/`form` and an approval's or task's buttons send through the composer's own form, and a draft-email is copied, never sent |
| The page's embedded CSS, script and mark | `duned/src/web/assets.rs` | web (server-rendered) | `GET /app/assets/{file}` | host |
| The vault in the browser | *no page* — the routes exist | web (server-rendered) | MISSING | MISSING — `/v1/vault` is served; the browser has no surface for it (docs/WEB-APP.md `web-vault`) |
| Dictation and read-aloud in the browser | *no page* — the routes exist | web (server-rendered) | MISSING | MISSING — `/v1/voice/*` is served; the page has no recorder or player (`web-voice`) |
| The bot's computer in the browser — its status, Start and Stop, the newest frame, and Take over / Hand back | `duned/src/web/computer.rs` (`page`, `start`, `stop`, `frame`, `lease`, `input`), `duned/src/web/assets.rs` (the 2 s frame swap, input and unload hand-back) | web (server-rendered) | `GET /app/bots/{bot}/computer`, `POST /app/bots/{bot}/computer/start`, `POST /app/bots/{bot}/computer/stop`, `GET /app/bots/{bot}/computer/frame`, `POST /app/bots/{bot}/computer/lease`, `POST /app/bots/{bot}/computer/input` | host — every answer is the `/v1/display/*` handler the apps' pane already calls (`display::status`/`start`/`stop`/`thumbnail`/`lease`/`input`), reached with a ticket minted for the request, so one implementation serves both surfaces; the frame is `display_host`'s PNG decoded and served from this origin because the page's CSP allows no `data:` URL; a host that cannot run a screen prints `display_host::refusal`'s sentence and draws no controls. Take over is the **same single-holder lease** the Mac's pane uses (`POST /v1/display/lease`, viewer id in an HttpOnly cookie), so one holder record serves both; while this browser holds it, a press on the scaled frame is turned back into screen pixels from the real geometry and sent to `POST /v1/display/input`, a key is sent as its character, and a press without the lease is refused with one sentence. The page hands back on the button and on unload, renews while held, and the host expires an abandoned human lease |
| The bot's library in the browser — its files in its harness home, read-only | `duned/src/web/library.rs` (`page`), `duned/src/harness/binding.rs` (`harness_home`) | web (server-rendered) | `GET /app/bots/{bot}/library` | host — lists `harness::binding::harness_home` with name, size, time and kind; every path component is checked and `..`, an absolute path, an empty component or a symlink is refused with a sentence rather than normalised away; a text file under 256 KiB is shown in a `<pre>` and anything binary or larger is listed only; no upload, rename or delete |
| What a new bot starts from — the default soul, edited in the browser | `duned/src/web/defaults.rs` (`page`, `save_soul`), `duned/src/bridge_routes.rs` (`get_defaults`, `put_defaults_soul`, `default_soul`) | web (server-rendered) | `GET /app/defaults`, `POST /app/defaults/soul` | host — one form for the one default the host keeps (`bot_defaults.soul`, the document the Mac's "What a new bot starts from" pane writes and `bot_admin::create` seeds a new bot from); persona and memory are per bot, and the page says so and links the bot panel instead of drawing a field that writes nowhere |
| The owner's categories, created, renamed, reordered and deleted in the browser | `duned/src/web/categories.rs` (`page`, `create`, `rename`, `delete`, `move_group`), `duned/src/categories.rs` (`create`, `rename`, `reorder`, `delete`, `engine_owns`) | web (server-rendered) | `GET /app/categories`, `POST /app/categories`, `POST /app/categories/rename`, `POST /app/categories/delete`, `POST /app/categories/move` | host — every write is `categories.rs`'s own verb on `categories.json` (`0600`, atomic, case-insensitive duplicate check), a move rewrites the whole order with `reorder`, and a deleted group's bots fall back to Uncategorized; on a host whose engine owns the groups (`engine_owns`) the page is one sentence and no forms, because every write there answers `501 engine_only` |
| The host's routines, added, edited, paused and deleted in the browser | `duned/src/web/routines.rs` (`page`, `bot_page`, `create`, `update`, `toggle`, `delete`), `duned/src/routines_host.rs` (`create_routine`, `patch_routine`, `delete_routine`, `routine_row`) | web (server-rendered) | `GET /app/routines`, `POST /app/routines`, `POST /app/routines/update`, `POST /app/routines/toggle`, `POST /app/routines/delete`, `GET /app/bots/{bot}/routines` | host — every form calls the handler the JSON route calls (ticket-minted internal call), so the schedule is validated and fired by one implementation; the row is `routine_row`'s document with the prompt added from the record (the wire omits it), and the page says a routine only fires while `duned` is up and that a missed window runs once, late |
| A bot's skills in the browser — list, install a bundled one, remove an installed one | `duned/src/web/skills.rs` (`page`, `install`, `remove`, `toggle`), `duned/src/bot_skills.rs` (`list`, `install_bundled`, `remove`, `set_enabled`), `duned/src/skills.rs` (`BUNDLED_SKILLS`, `render`, `write_skill`) | web (server-rendered) | `GET /app/bots/{bot}/skills`, `POST /app/bots/{bot}/skills/install`, `POST /app/bots/{bot}/skills/remove`, `POST /app/bots/{bot}/skills/toggle` | host — the list is `GET /v1/bots/{bot}/skills`'s document, an install writes `skills::render`'s bytes through `skills::write_skill` (the boot install's own two calls, for one name), and a removal deletes the owner's directory after checking it is one; a bundled skill is read-only on the page and says so, because the host rewrites it at every boot |
| A bot's MCP servers in the browser — list, add, switch and remove | `duned/src/web/mcp.rs` (`page`, `add`, `toggle`, `remove`), `duned/src/bot_mcp.rs` (`list`, `create`, `set_enabled`, `delete`) | web (server-rendered) | `GET /app/bots/{bot}/mcp`, `POST /app/bots/{bot}/mcp/add`, `POST /app/bots/{bot}/mcp/toggle`, `POST /app/bots/{bot}/mcp/remove` | host — the page calls the same `…/mcp-servers` handlers the apps call (ticket-minted), so the shape rules (one transport, one of `command`\|`url`) and the `0600` file are one implementation; `env`/`headers` values go in and only their key names come back, and the page says a switch reaches the next session, not a running turn |
| Pictures inline in the browser | *no markup* — the shelf is a table | web (server-rendered) | MISSING | MISSING — `duned/src/web/mod.rs` lists name/MIME/size; no `<img>` (`web-thumbnails`) |
| A pet on the browser's wallpaper | — | web (server-rendered) | — | impossible-in-browser |
| A Live Activity from a browser tab | — | web (server-rendered) | — | impossible-in-browser |

## Plumbing that is not a feature

| Feature | App trigger | Transport | Host route | State |
| --- | --- | --- | --- | --- |
| The engine handshake (`client.capabilities`, `ping`) | `Sources/DuneKit/GatewayClientActor.swift` (`advertiseCapabilities`) | gateway RPC | MISSING | engineOnly — no host route by definition; hidden, not disabled |
| An engine server request (`theme.pick`, `tour`, `setup_beat`) | `Apps/DuneMac/Support/ServerRequestPresentation.swift`, `Apps/DuneMac/Views/MacUnknownRequestCard.swift` | gateway RPC | MISSING | engineOnly |
| A bot's harness login, read by every bot on the host | `Sources/DuneKit/HostCredential.swift`, `duned/src/harness/credentials.rs` | bridge HTTP | `GET /v1/harness/providers` | host |
| An operator drops a message into a bot's conversation | *no app surface* — `duned bot message` | bridge HTTP | `POST /v1/bots/{profile}/message` | host |
| An integration's tools, listed for the app | `Apps/DuneMac/Views/IntegrationsTab.swift` | bridge HTTP | `GET /v1/integrations` | host |
| A bot runs one of your connected integrations | `duned/assets/agent-skills/integrations` (the bot) | bridge HTTP | `POST /v1/integrations/run` | host |
| Connect an integration (hosted sign-in, or an API key) | `Apps/DuneMac/Views/IntegrationsTab.swift`, `Apps/DuneMobile/Views/IntegrationsScreen.swift` — Connect | bridge HTTP | `POST /v1/integrations/{slug}/connect`, `POST /v1/integrations/{slug}/key-connect`, `GET /v1/integrations/{slug}/key-fields`, `GET /v1/integrations/{slug}/tools` | host |
| Rename or disconnect one account of an integration | same tabs — the account row | bridge HTTP | `POST /v1/integrations/{slug}/alias`, `POST /v1/integrations/{slug}/disconnect` | host |
| The Composio key, entered in the app | `Apps/DuneMac/Views/IntegrationsTab.swift`, `Apps/DuneMobile/Views/IntegrationsScreen.swift`, `duned/src/web/mod.rs` — key field | bridge HTTP | `GET /v1/integrations/composio`, `POST /v1/integrations/composio`, `DELETE /v1/integrations/composio` | host |
| The Tailscale API key, entered in the app | same Integrations tabs — key field | bridge HTTP | `GET /v1/integrations/tailscale`, `POST /v1/integrations/tailscale`, `DELETE /v1/integrations/tailscale` | host |

## What the audit found

Written down here because the rows alone do not say it:

* **No call is a path or verb typo.** All 46 route literals `EndlessSessionPointer` sends were
  matched verb-for-verb against the router, and every literal `/v1` path in either app resolves to
  a route `main.rs` registers. The failures below are not typos; they are routes that answer on a
  host the feature is not running on.
* **Five subsystems are served by a route that cannot serve them.** They look hosted and are not:
  routines (`cron.manage`), message edit/delete (`session.close`), search (`profiles/*/state.db`),
  the vision/aux picker (a profile's `config.yaml`), and the pet's ask (`session.*` over the
  socket). Three have left this list by becoming host features: the **model catalogue**
  (`GET /v1/models`, read from the driver the host actually runs, with the pin in the binding's
  `model`), the **bot's computer**, which now starts its own Xvfb + x11vnc (`display_host.rs`)
  when no engine answers, and **group chats**, which a direct host now stores and orchestrates
  itself (`rooms_host.rs`) instead of translating every `groups.*` verb to a socket that is not
  there. Each remaining one is a row above, marked `engineOnly`, because "the route exists" and
  "the feature works" are different facts, and the owner has been told the first while hitting the
  second.
* **The ninth is `MISSING` in the strict sense**: the install of a bot's instructions never
  reaches a host-owned bot. `skills::targets` enumerates `profiles/*` and the shared root; a harness bot lives
  in `<dune>/bots/<id>/harness`. A harness-only host therefore reports *installed* with nothing
  installed — the shape of bug this file exists to stop.
* **`docs/WEB-APP.md`'s parity table is behind the code.** It says the browser has no bot
  administration and no provider logins; `duned/src/web/mod.rs` serves both (`POST /app/bots`,
  `/app/bots/{bot}/delete`, `/app/providers`). The web rows above are read from the router, not from
  that table.

## How to add a feature

The rule is one commit, both ends, and the row:

1. **Decide the transport first**, and write the row before the code. If the answer is "the engine
   socket", the feature is `engineOnly` and the app must draw it disabled on a host with no engine —
   `HostRoute` is where that sentence lives. If the answer is "a new `duned` route", the route and
   its handler are part of the same commit as the control that calls it.
2. **Add the capability to `Sources/DuneKit/HostRoute.swift`** (a case, three switch arms) and its
   row to `docs/APP_ROUTING.md`; `Tests/test_engine_routes.py` compares the two in both directions.
3. **Add the route to `duned/src/main.rs`** — the router there is the only route table; a handler
   nobody routed is a handler nobody can reach, and a route with no matrix row fails
   `Tests/test_feature_matrix.py`.
4. **Add the row here**, naming the app file that draws it and every route it calls. If the route
   exists but the capability behind it does not (a proxy to an engine, a writer that ignores half
   its targets), the row says `MISSING` and the state cell names what it would take.
5. **If the feature owns a channel of its own** — a socket, a card, a frame type — put the
   cross-end assertion in `Tests/test_feature_matrix.py` beside the three that exist: the
   local-computer frame list, the card-answer write, and the skill-install target list. A channel
   is exactly where the two ends drift, because neither compiler sees the other.

**What the guard cannot see.** It reads sources, because Swift does not build on every host that
runs the suite. It proves a route exists, that a `host` row names one, that a `gateway RPC` row is
not claimed as `host`, and that the three channels agree frame-for-frame and file-for-file. It
cannot prove a handler does what its doc comment says — for that, the row's evidence is the handler
it names, and the reader follows it.

| The bot's own Chromium: read its state and its tabs | `Sources/DuneUI/BotComputerPane.swift` (browser tab), `duned/assets/agent-skills/bot-computer/SKILL.md` for the bot | bridge HTTP | `GET /v1/bots/{bot}/browser`, `GET /v1/bots/{bot}/browser/tabs` | host — one Chromium per bot inside that bot's display, driven by `duned`'s own CDP client (`cdp.rs`), loopback only |
| The bot's own Chromium: drive a page | `duned/assets/agent-skills/bot-computer/SKILL.md`, the pane's address bar | bridge HTTP | `POST /v1/bots/{bot}/browser/navigate`, `GET /v1/bots/{bot}/browser/screenshot`, `POST /v1/bots/{bot}/browser/screenshot` | host |
| The bot's own Chromium: act on a page | `duned/assets/agent-skills/bot-computer/SKILL.md` | bridge HTTP | `POST /v1/bots/{bot}/browser/click`, `POST /v1/bots/{bot}/browser/type`, `POST /v1/bots/{bot}/browser/keys`, `POST /v1/bots/{bot}/browser/eval` | host |
| The bot's own Chromium: type a password the bot never sees | `duned/assets/agent-skills/bot-computer/SKILL.md`, vault item | bridge HTTP | `POST /v1/bots/{bot}/browser/fill` | host — the value is resolved server-side and inserted over CDP; it is never in the request, the answer, the log or the bot's context |
| The bot's desktop: what windows are open, and launch one | `Sources/DuneUI/BotComputerPane.swift`, `duned/assets/agent-skills/bot-computer/SKILL.md` | bridge HTTP | `GET /v1/bots/{bot}/desktop/windows`, `POST /v1/bots/{bot}/desktop/launch` | host — `xprop`/`xwininfo`/`xdotool` against that bot's own X display |
| The bot's desktop: raise one window | `duned/assets/agent-skills/bot-computer/SKILL.md` | bridge HTTP | `POST /v1/bots/{bot}/desktop/focus` | host — `xdotool windowactivate` inside that bot's own display |
