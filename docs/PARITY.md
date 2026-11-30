# Feature parity: today's apps + agent engine → these apps + a harness

Every user-facing feature the Dunebot apps have today, who owns it now, and what it takes to keep it once `duned` runs a coding-agent harness (ACP) instead of the agent engine it runs today.

**This file is generated.** The list lives in `Tools/parity/build_parity.py`; `docs/parity.json` is the same records. `python3 Tools/parity/build_parity.py` rewrites both, and `Tests/test_parity_doc.py` fails if they disagree with each other or with the generator.

## How to read it

| Owner today | What that means |
|---|---|
| `app` | a client surface only — the Swift apps, or the browser app duned serves at `/app` |
| `daemon` | duned owns it (Rust, SQLite, files, or a translator route) |
| `engine` | the agent engine owns it — the seam is a JSON-RPC method over /v1/ws |
| `harness` | would come from OpenCode/omp itself |
| `host` | a host capability (shell, browser, desktop, notifications) |

| Status | What that means |
|---|---|
| `WORKS_AS_IS` | nothing to build; the app and duned already do this and neither depends on the engine |
| `NEEDS_APP_WORK` | the host side is done — a client surface must call it (the Swift apps still take the relay, or a browser page is missing) |
| `NEEDS_DAEMON_WORK` | duned must gain, lose or rewrite code before this survives |
| `NEEDS_HARNESS_ADAPTER` | the ACP gateway must negotiate, map or supply something per driver |
| `NEEDS_HOST_CAPABILITY` | a machine capability must be exposed to the harness (MCP tool, OS service) |
| `AT_RISK` | the harness has no equivalent and the feature may not survive at all |
| `DROP` | deliberately retired |

Where the owner is `engine`, the **Seam** column names the JSON-RPC method or route the feature rides today — that is the thing that has to be re-implemented or re-pointed. The relay's allow-list is `CLIENT_METHODS` in `duned/src/relay.rs`; the harness's own capabilities are the `Capabilities` structs in `duned/src/harness/drivers.rs`.

## Totals

**111 features.** `WORKS_AS_IS` 66 · `NEEDS_APP_WORK` 10 · `NEEDS_DAEMON_WORK` 20 · `NEEDS_HARNESS_ADAPTER` 3 · `NEEDS_HOST_CAPABILITY` 5 · `AT_RISK` 7

| Status | Count |
|---|---|
| `WORKS_AS_IS` | 66 |
| `NEEDS_APP_WORK` | 10 |
| `NEEDS_DAEMON_WORK` | 20 |
| `NEEDS_HARNESS_ADAPTER` | 3 |
| `NEEDS_HOST_CAPABILITY` | 5 |
| `AT_RISK` | 7 |
| `DROP` | 0 |

`DROP` has no rows: nothing on this list is being dropped.

## Onboarding & pairing

Finding the host, proving you own it, and coming back after a restart.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `boot-gate` | Boot screen, launch gate and the reconnecting banner | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/BootScreen.swift; Sources/DuneUI/ConnectionBanner.swift; Sources/DuneAppKit/LaunchGateView.swift; Sources/DuneKit/LaunchReadiness.swift |
| `pair-code` | Add a host and pair with a six-digit code | `daemon` | `WORKS_AS_IS` | none | duned/src/routes.rs (pair_start, pair_claim, token); Apps/DuneMobile/Views/PairingSheet.swift; Apps/DuneMac/Pairing/PairingClaim.swift |
| `pair-devices` | Device list, revoke a device, unpair | `daemon` | `WORKS_AS_IS` | none | duned/src/routes.rs (devices, revoke, delete_revoked_device); Apps/DuneMac/Views/MacDevicesView.swift; Apps/DuneMac/Pairing/MacDeviceService.swift |
| `pair-qr` | Pair by QR code (scan on the phone, show on the Mac) | `daemon` | `WORKS_AS_IS` | none | Apps/DuneMobile/Views/QRScannerView.swift; Sources/DuneUI/QRCodeView.swift; Sources/DuneAppKit/PairingLink.swift; Apps/DuneMobile/Views/PairAnotherDeviceSheet.swift |
| `pair-token` | Advanced: pair with a hand-issued device token and WS URL | `daemon` | `WORKS_AS_IS` | none | Apps/DuneMac/Pairing/BridgeTokenExchange.swift; Apps/DuneMac/Pairing/UnpairedGatewayClient.swift; docs/APPS.md |

## Bots & identity

The roster: creating, naming, sorting, drawing and deleting the things you talk to.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `bot-avatar-editor` | Drawn-face editor: 12 shapes, 4 materials, eyes, colour, paste a definition | `daemon` | `WORKS_AS_IS` | none | Sources/DuneUI/OpenBotAvatar/OpenBotAvatarEditor.swift; Sources/DuneUI/OpenBotAvatar/OpenBotAvatarPresets.swift; duned/src/bot_avatar.rs; Sources/DuneUI/OpenBotAvatar/Glass/ |
| `bot-categories` | Bot groups: create, rename, reorder, move between | `daemon` | `WORKS_AS_IS` | none | duned/src/bridge_routes.rs (categories, order, patch, delete); Sources/DuneAppKit/BotGrouping.swift; Apps/DuneMac/Sidebar/BotCategorySheet.swift |
| `bot-create` | Add a bot from the roster | `engine` | `NEEDS_DAEMON_WORK` | duned mints the bot itself (dirs, binding.json, session) instead of calling profiles.create | Sources/DuneUI/BotAdminViews.swift; Sources/DuneAppKit/AppModel.swift (createBot); duned/src/relay.rs CLIENT_METHODS |
| `bot-disable-delete` | Hide, disable (pauses schedules) and delete a bot, with an archive first | `daemon` | `WORKS_AS_IS` | none | duned/src/bot_admin.rs; duned/src/bridge_routes.rs (bots/disabled); Sources/DuneUI/BotAdminViews.swift |
| `bot-face-states` | The eight activity words, on the badge, the face, the header and the pet | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/BotStateBadge.swift; Sources/DuneKit/BotStateWord.swift; Sources/DuneKit/BotActivityTracker.swift; Sources/DuneUI/BotAvatarMotion.swift |
| `bot-icons` | Bot icon: a picture, or a shape and a palette | `daemon` | `WORKS_AS_IS` | none | duned/src/bridge_routes.rs (bot-icons); duned/src/bot_avatar.rs; Sources/DuneUI/BotIconGallery.swift; Apps/DuneMobile/Views/BotIconPicker.swift |
| `bot-list` | Bot list with each bot's newest line, unread dot and counts | `daemon` | `WORKS_AS_IS` | none | duned/src/previews.rs (build — the harness branch); duned/src/store.rs (harness_preview, harness_unread); Apps/DuneMobile/Views/BotListScreen.swift; Apps/DuneMac/Sidebar/SidebarBotList.swift |
| `bot-persona` | A bot's soul / persona text | `app` | `NEEDS_APP_WORK` | the persona is a field in the bot's binding.json and the turn prepends it (or sends systemPrompt when the driver advertised one); the apps' editor still writes the engine's soul through profiles.configure | duned/src/harness/binding.rs (persona); duned/src/harness_turn.rs (persona prepended, context injected); duned/src/bridge_routes.rs (put_defaults_soul); Sources/DuneUI/BotSettingsPanes.swift |
| `bot-search` | Filter the roster from the sidebar | `app` | `WORKS_AS_IS` | none | Sources/DuneAppKit/SidebarSearch.swift; Sources/DuneKit/BotSearch.swift; Apps/DuneMac/Views/MacSidebarSearchField.swift |
| `bot-sessions-sheet` | A bot's conversation list: switch, archive, close | `engine` | `NEEDS_DAEMON_WORK` | duned owns the session index and its archive flag instead of translating session.list/archive | Apps/DuneMobile/Views/BotSessionsSheet.swift; Apps/DuneMac/Sidebar/BotSessionsSheet.swift; duned/src/bot_sessions.rs |
| `bot-settings` | Per-bot settings panes (identity, model, tools, computer, pet) | `daemon` | `NEEDS_DAEMON_WORK` | re-point the panes from profiles.configure/describe at the binding file and duned's own records | Sources/DuneUI/BotSettingsPanes.swift; Apps/DuneMac/Views/MacBotSettingsSheet.swift; Apps/DuneMobile/Views/BotSettingsDoor.swift; duned/src/bridge_routes.rs |

## Chat, streaming & rendering

One conversation: how a turn arrives, how it is drawn, and how it is kept.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `chat-endless` | Endless conversation: one chat per bot that rolls instead of overflowing | `daemon` | `NEEDS_DAEMON_WORK` | keep the stored pointer, but mint and retire sessions in duned; session.create/archive no longer exist | Sources/DuneKit/EndlessSessionPointer.swift; duned/src/bot_sessions.rs; docs/ENDLESS-CHAT.md; Sources/DuneAppKit/AppModel.swift |
| `chat-image-viewer` | Paged image viewer with zoom | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/ImageViewer.swift; Sources/DuneUI/AttachmentPictureThumbnail.swift |
| `chat-interrupt` | Stop a turn that is running | `app` | `NEEDS_APP_WORK` | the daemon's POST /v1/bots/{bot}/messages/{turn_id}/cancel ships — ACP session/cancel, then SIGTERM and SIGKILL after the grace; the apps' stop button still calls session.interrupt on the relay, so it never reaches a harness turn | duned/src/harness_turn.rs (cancel_turn); duned/src/harness/mod.rs (session/cancel, CANCEL_GRACE, kill ladder); Sources/DuneAppKit/AppModel.swift (interrupt); Sources/DuneKit/GatewayClientActor.swift (session.interrupt) |
| `chat-message-actions` | Copy, edit-and-resend, delete a message | `daemon` | `NEEDS_DAEMON_WORK` | the soft-retire writes engine columns (active/compacted); it becomes a write to duned's own rows | duned/src/messages.rs; Sources/DuneKit/MessageRetire.swift; Sources/DuneUI/MessageMenuRow.swift |
| `chat-paging` | Older history pages in a very long conversation | `app` | `NEEDS_APP_WORK` | GET /v1/bots/{bot}/messages?before=&limit= pages duned's own rows and returns a cursor (the web app already walks it with ?before=); the apps' earlier-history row still pages session.resume, so nothing on that path asks the new route | duned/src/harness_turn.rs (get_messages, PageQuery); duned/src/store.rs (harness_page, Page); duned/src/web/mod.rs (conversation `?before=`); Sources/DuneUI/EarlierHistoryRow.swift |
| `chat-reactions` | One emoji per message, agreed by every device | `daemon` | `WORKS_AS_IS` | none | duned/src/reactions.rs; Sources/DuneKit/Reactions.swift; Sources/DuneUI/QuickReactionRow.swift |
| `chat-render` | Markdown, tables, code with syntax colour, diffs, very long messages | `app` | `WORKS_AS_IS` | none | Sources/DuneRender/*.swift; Sources/DuneUI/LongMessageBody.swift; Apps/DuneMac/Conversation/MacBlockView.swift; Apps/DuneMac/Conversation/MacCodePalette.swift |
| `chat-search` | Search across every bot's messages | `daemon` | `NEEDS_DAEMON_WORK` | query duned's own store; search.rs today opens each profile's engine state.db read-only | duned/src/search.rs; Sources/DuneKit/ConversationSearch.swift; Sources/DuneKit/TranscriptSearchState.swift |
| `chat-session-verbs` | /compress, /branch, /undo, /context as composer commands | `engine` | `AT_RISK` | these are engine session surgery; ACP exposes no compress, branch, undo or usage call, and a harness turn is one child per prompt **Mitigation:** drop from the catalogue or forward as text for a harness that honours it; compaction becomes the harness's own policy, so /compress at best reports what it did | Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneAppKit/AppModel.swift; duned/src/relay.rs CLIENT_METHODS; duned/src/harness/mod.rs |
| `chat-steer` | Send while the bot is busy — steer, queue or redirect the running turn | `engine` | `AT_RISK` | ACP v1 has no mid-turn injection: a prompt is one frame and the turn ends on its own, and the harness turn route refuses a second send with 409 turn_running rather than queueing it **Mitigation:** queue in duned and submit as the next prompt — that loses steer and redirect, and today nothing is even queued (the second send is refused); steer proper needs a harness that accepts input mid-turn | Sources/DuneUI/Composer.swift; Sources/DuneAppKit/AppModel.swift (steer, submitTurn → .unknown); duned/src/harness_turn.rs (claim, turn_running); duned/src/harness/mod.rs |
| `chat-streaming` | A reply that streams in as it is written | `daemon` | `WORKS_AS_IS` | none | duned/src/harness_turn.rs (post_message, events — one turn per bot, message.delta); duned/src/harness/mod.rs (run_turn_with); Sources/DuneKit/BotEventsClient.swift; Sources/DuneAppKit/AppModel.swift (submitTurn, observeHarnessEvents) |
| `chat-thinking` | Thinking / reasoning deltas, folded under the reply | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/acp.rs (SessionUpdate::class — agent_thought_chunk vs agent_message_chunk, by discriminator); duned/src/harness/mod.rs (update_event: thought text on `thought`, never `text`); duned/src/harness_turn.rs (message.thought, never accumulated); Sources/DuneKit/BotEventsClient.swift (message.thought → .thinkingDelta); Sources/DuneAppKit/AppModel.swift (thinkingDelta → reasoningText, a reasoning row beside the answer); duned/tests/harness_turn.rs (reasoning_streams_beside_the_answer_and_never_into_it); docs/HARNESS.md (Where each session/update goes) |
| `chat-todo-strip` | The agent's task checklist, pinned above the composer | `engine` | `NEEDS_HARNESS_ADAPTER` | TodoBoard parses a {todos:[…]} tool payload; opencode's todo tool must be mapped to that exact shape | Sources/DuneUI/TaskChecklistView.swift; Sources/DuneKit/TodoBoard.swift; duned/src/harness/mcp_host.rs (tool list) |
| `chat-tool-cards` | Tool call cards, grouped into one collapsible run | `daemon` | `WORKS_AS_IS` | none | duned/src/harness_turn.rs (tool.update from every tool_call* update); duned/src/harness/mod.rs (update events); Sources/DuneKit/BotEventsClient.swift (BotEventDecoder — tool.update → .tool); Sources/DuneUI/ToolCard.swift; Sources/DuneUI/ToolRunGroup.swift |
| `chat-transcript-store` | The transcript itself: kept, reopened and shared by both apps | `app` | `NEEDS_APP_WORK` | duned's own harness_messages table stores a harness bot's turns and GET /v1/bots/{bot}/messages serves them paged; the apps still reopen a conversation with session.resume, so a harness bot's history never reaches them | duned/src/store.rs (harness_messages, append_harness_message, harness_page); duned/src/harness_turn.rs (get_messages); Apps/DuneAppKit/AppModel.swift |

## Composer & input

The box you type in and the things bolted to it.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `comp-attachments` | Attach pictures and files from the composer | `app` | `NEEDS_APP_WORK` | POST /v1/attachments stores the bytes and the turn already turns an @image:/@file: line in the prompt into an ACP content block (or an honest text notice); the composer still calls file.attach/image.attach_bytes on the relay, so a harness bot receives nothing | duned/src/routes.rs (upload_attachment, download_attachment, delete_attachment); duned/src/harness/images.rs; Sources/DuneAppKit/AppModel.swift (attach, outgoing with refs); Sources/DuneKit/GatewayClientActor.swift (file.attach, image.attach_bytes) |
| `comp-model-pill` | The model pill: provider/model, and the picker behind it | `engine` | `NEEDS_DAEMON_WORK` | duned already reads model.options; the pick must write the binding's model into the driver's config file | Sources/DuneUI/ComposerModelPill.swift; duned/src/providers.rs; duned/src/harness/binding.rs; Apps/DuneMac/Views/MacModelSheet.swift |
| `comp-prefs` | Composer preferences and drafts, per device | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/ComposerPreferences.swift; Sources/DuneKit/SentAttachment.swift; Sources/DuneKit/CanonicalBotChat.swift |
| `comp-session-row` | The session row: which conversation, which model, how full | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/ComposerSessionRow.swift; Sources/DuneUI/StatusChip.swift; Sources/DuneUI/TokenCount.swift |
| `comp-slash` | Slash commands: the catalogue, completion and hints | `engine` | `NEEDS_DAEMON_WORK` | DuneCommandCatalogue is a static list of 67 engine commands; duned must serve its own catalogue | Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneUI/DuneCommandsHelpSheet.swift; Sources/DuneKit/ShortcutDocument.swift |
| `comp-text` | The composer: multiline text, send, attachment tray | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/Composer.swift; Sources/DuneUI/ComposerTextView.swift; Apps/DuneMac/Conversation/MacComposerBar.swift |

## Attachments & documents

Bytes in and bytes out of a turn.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `att-bot-files` | A bot hands a file back, linked in the reply | `daemon` | `NEEDS_DAEMON_WORK` | the route and the row exist; the bundled office-files skill must be installed into each harness home | duned/src/workspace.rs; duned/src/skills.rs; Sources/DuneUI/DuneFileLinkCard.swift; Sources/DuneKit/AttachmentFiles.swift |
| `att-office` | Excel, Word and PDF: text extracted on the host and sent with the turn | `daemon` | `WORKS_AS_IS` | none | duned/src/office.rs; duned/src/bot_message.rs (documents on a delivery); Apps/DuneMac/Conversation/MacAttachmentQuickLook.swift |
| `att-thumbnails` | Thumbnails and full-size pictures in a transcript, cached on the device | `daemon` | `WORKS_AS_IS` | none | duned/src/parity_gaps.rs (attachment_file); duned/src/attachment_refs.rs; Sources/DuneKit/AttachmentImageStore.swift; Apps/DuneMobile/Views/AttachmentThumbnail.swift |
| `att-upload` | Upload a file to the host (25 MiB, raw body) | `daemon` | `WORKS_AS_IS` | none | duned/src/routes.rs (upload_attachment, download_attachment, delete_attachment); duned/src/attachments.rs |
| `att-vision` | A picture the model can actually see | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/images.rs (route: image_blocks or text_fallback, with the reason); duned/src/harness/mod.rs (the attachments event); duned/src/harness/mcp_host.rs (fs_read bytes/base64); duned/tests/fixtures/fake_acp.py; docs/HARNESS.md (Images the model can see) |

## Cards & rich surfaces

The three renderers a bot can paint outside plain markdown.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `card-a2ui` | A2UI surfaces, with a switch to turn drawing off | `daemon` | `WORKS_AS_IS` | none | Sources/DuneA2UI/A2UISurfaceView.swift; Sources/DuneA2UI/A2UISurfaceSettings.swift; duned/src/main.rs (genui routes) |
| `card-agent` | Agent cards (card.v1): approval, task, draft-email, infographic | `daemon` | `NEEDS_DAEMON_WORK` | the route, the snapshot and the renderer all work; the skill that teaches a bot to write the marker must land in the harness home | duned/src/cards.rs; Sources/DuneCards/CardView.swift; Sources/DuneCards/CardMarker.swift; Sources/DuneCards/InfographicCard.swift |
| `card-genui` | genui boards: the host page, the plugin bundle, saved block state | `daemon` | `WORKS_AS_IS` | none | duned/src/genui.rs; Sources/DuneUI/GenUICard.swift; Sources/DuneKit/GenUIBlocks.swift; setup/plugins/dune-genui |
| `card-theme` | A theme card the agent can push at the app (theme.pick) | `engine` | `AT_RISK` | the engine emitted this server request; a harness agent never will, because it has no way to address the app **Mitigation:** duned can emit the same server request itself on a bot's first turn (it already holds every app socket); the card and the handler keep working unchanged | Apps/DuneMac/Conversation/ApprovalRequestView.swift (theme.pick); duned/src/relay.rs (server_request_allowed); Sources/DuneUI/ThemePicker.swift |

## Decisions & secure entry

Every place a turn stops and needs the owner.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `dec-approvals` | The approvals inbox and the dangerous-command card | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/owner.rs (ask_permission, OwnerApprover, allow-once/always/deny); duned/src/harness/acp.rs (PermissionRequest); duned/src/harness_turn.rs (attach_owner_stream, answer_request); Apps/DuneMac/Conversation/ApprovalInbox.swift; Apps/DuneMobile/Views/MobileApproval.swift; docs/HARNESS.md (driver table: omp asks nothing) |
| `dec-clarify` | A clarify card: the bot asks a question with options and waits | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/owner.rs (ask — the blocking wait, the timeout, request.cancel); duned/src/harness/mcp_host.rs (ask_owner, kind `clarify`); duned/src/harness_turn.rs (server_request / request.cancel); Apps/DuneMac/Views/MacClarifyCard.swift; duned/src/web/mod.rs (cards_page) |
| `dec-cred-cards` | Login cards: the bot asks, the owner answers, the bot consumes — once | `daemon` | `WORKS_AS_IS` | none | duned/src/credentials.rs; duned/src/secrets.rs; Apps/DuneMac/Credentials/CredentialCards.swift; Apps/DuneMobile/Views/MobileCredentialCard.swift |
| `dec-secret` | A secret request: the owner pastes a key the bot needs | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/owner.rs (secret_result, OwnerGrant — Debug redacts, the value never rides a result); duned/src/harness/mcp_host.rs (ask_owner kind `secret`, use_secret, DUNE_OWNER_SECRET); duned/src/web/mod.rs (masked field); Apps/DuneMac/Conversation/ApprovalRequestView.swift |
| `dec-sudo` | A sudo prompt for a command that needs root | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/owner.rs (kind `sudo`, the `password` field); duned/src/harness/mcp_host.rs (use_secret runs one argv with the value in its environment, never in argv); docs/HARNESS.md (the secret rule) |
| `dec-terminal` | Terminal read-back: the live tail of a command on the owner's screen | `engine` | `AT_RISK` | there is no PTY behind a harness turn: the engine streamed a live tail, while ask_owner kind `terminal.read` can only ask the owner to read their own screen and answer **Mitigation:** keep the two replacements that do work — the tool card's tool.update output for shell_exec, and the terminal.read card for the question what does your screen say — and say the live tail itself is retired | duned/src/harness/mcp_host.rs (kind `terminal.read`); duned/src/harness/owner.rs; Apps/DuneMobile/Views/MobileApproval.swift (terminal.read); Sources/DuneUI/ToolCard.swift (shell_exec output) |
| `dec-vault-code` | A vault code card: one-time code entry for a stored login | `daemon` | `WORKS_AS_IS` | none | duned/src/harness/owner.rs (kind `vault.code`, the `code` field becomes the grant); duned/src/harness/mcp_host.rs (use_secret spends it once); duned/src/vault.rs; duned/src/secrets.rs; Apps/DuneMac/Conversation/ApprovalRequestView.swift |

## Work surfaces

Schedules, memory, notes, secrets, skills, files.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `work-library` | Library: files a bot wrote, and files you sent it | `daemon` | `WORKS_AS_IS` | none | duned/src/workspace.rs; Sources/DuneKit/WorkspaceBrowser.swift; Apps/DuneMac/Workspace/MacWorkspaceSheet.swift; Apps/DuneMobile/Views/WorkspaceSheet.swift |
| `work-mcp` | MCP servers: on or off, per bot | `engine` | `NEEDS_DAEMON_WORK` | duned becomes the MCP aggregator it already half-is: it passes mcpServers on session/new, so the per-bot toggle is its own record | duned/src/harness/mcp_host.rs; duned/src/harness/mod.rs (session/new mcpServers); Apps/DuneMac/Workspace/MacBotToolsSheet.swift |
| `work-memory` | The memory editor: MEMORY.md and USER.md, with a character budget | `daemon` | `NEEDS_DAEMON_WORK` | the editor and its 409 are daemon-owned; the engine injected the file into the turn, so duned must now do that | duned/src/bot_docs.rs; Sources/DuneUI/BotMemoryEditor.swift; Sources/DuneUI/BotMemorySheet.swift; Sources/DuneKit/BotMemory.swift |
| `work-notes` | A bot's notes file, edited from the app | `daemon` | `WORKS_AS_IS` | none | duned/src/bot_docs.rs (notes_get, notes_put); Sources/DuneUI/BotNotesSheet.swift; Sources/DuneKit/BotNotes.swift |
| `work-routines` | Routines: scheduled prompts, with pause, resume and delete | `engine` | `NEEDS_DAEMON_WORK` | cron.manage is the engine's cron store; duned must own a scheduler and fire a harness turn on the tick | duned/src/routines.rs; Sources/DuneUI/BotRoutinesSheet.swift; Sources/DuneUI/RoutineEditorSheet.swift; Sources/DuneKit/Routines.swift |
| `work-skills` | The Skills page: what this bot can do, and a switch per skill | `engine` | `NEEDS_HARNESS_ADAPTER` | skills.manage enumerates <profile>/skills/; the adapter must project the harness's own skill/agent dirs into that page and honour the toggle | duned/src/skills.rs; duned/src/skills_dialect.rs; Apps/DuneMac/Workspace/MacBotToolsSheet.swift; Apps/DuneMobile/Views/BotToolsSheet.swift |
| `work-subagents` | Subagents: /review, and the agents list | `engine` | `AT_RISK` | the engine spawned and supervised subagents; v1 ACP has no session fork, so there is no way to ask for one **Mitigation:** a harness-native task tool if its ACP surface ever exposes one (opencode has one internally); otherwise the feature is a second bot the owner addresses directly | Sources/DuneUI/DuneCommandCatalogue.swift (review, agents); duned/src/relay.rs CLIENT_METHODS (agents.list, subagent.list) |
| `work-vault` | The Vault pane: list, rename, replace, delete — never a value on screen | `daemon` | `WORKS_AS_IS` | none | duned/src/vault.rs; duned/src/secrets.rs; Apps/DuneMac/Credentials/VaultPane.swift; Apps/DuneMobile/Views/VaultScreen.swift |

## Host capabilities

Speech, the shared screen, the owner's Mac, the browser, banners.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `host-browser-fill` | Sign-in fill: the bot asks, the extension types into the page | `daemon` | `NEEDS_HOST_CAPABILITY` | the extension channel is daemon-owned and needs no credential; the *bot's* way in is a tool that does not exist yet | duned/src/browser.rs; browser-extension/; duned/src/main.rs (second listener, loopback only) |
| `host-desktop` | Bot computer: the shared live screen, with observe and take-over | `engine` | `NEEDS_HOST_CAPABILITY` | the engine ran Xvfb + RFB behind display.*; duned must host the desktop and the viewer socket itself | duned/src/display.rs; duned/src/harness/mcp_host.rs; Sources/DuneUI/BotComputerPane.swift; Sources/DuneUI/BotComputerWebView.swift; Apps/DuneMac/LocalComputer/ComputerTakeover.swift |
| `host-local-computer` | The owner's Mac offers itself as a machine bots may drive | `daemon` | `NEEDS_HOST_CAPABILITY` | all six routes work; the bot reached them through an engine skill and a shell script, so they must become MCP tools | duned/src/local_computers.rs; Apps/DuneMac/LocalComputer/LocalComputerService.swift; Apps/DuneMac/LocalComputer/ComputerActions.swift; duned/src/skills.rs |
| `host-notify-local` | A banner and a badge while the app is open | `app` | `WORKS_AS_IS` | none | Sources/DuneAppKit/ReplyNotifications.swift; Apps/DuneMac/Support/ReplyNotifier.swift; Apps/DuneMobile/App/ReplyNotifications.swift |
| `host-notify-push` | A push banner when the app is closed (the Bark relay) | `daemon` | `NEEDS_DAEMON_WORK` | the watcher polls each profile's engine state.db on a ~10 s timer; it must poll duned's own store | duned/src/push.rs; Sources/DuneUI/PushRelaySettings.swift; Apps/DuneMobile/Views/SettingsScreen.swift |
| `host-screenshot` | A picture of the shared screen inside the chat and the bot's own view | `engine` | `NEEDS_HOST_CAPABILITY` | display.thumbnail is the engine's; a harness agent also needs a computer_use/screenshot MCP tool to see anything at all | duned/src/display.rs (thumbnail); Apps/DuneMac/LocalComputer/ComputerObserver.swift; Sources/DuneKit/BotComputerViewer.swift |
| `host-shell-fs` | Shell and file access for the agent on the host | `host` | `NEEDS_HARNESS_ADAPTER` | the harness brings its own tools; duned's seven MCP tools overlap them, and only these are confined to the bot's workspace and bounded by the turn's token | duned/src/harness/mcp_host.rs (host_time, fs_list, fs_read, shell_exec, bot_state, ask_owner, use_secret); docs/HARNESS.md |
| `host-voice-loop` | Hands-free mode: VAD, endpointing, barge-in, stop phrase, spoken replies | `app` | `WORKS_AS_IS` | none | Sources/DuneVoice/VoiceLoopController.swift; Sources/DuneVoice/VoiceVAD.swift; Sources/DuneVoice/VoiceLoopStatusBar.swift; Apps/DuneMac/Conversation/MacVoiceController.swift |
| `host-voice-stt` | Voice dictation: speech to text, per request | `daemon` | `WORKS_AS_IS` | none | duned/src/voice.rs (transcribe, Groq whisper-large-v3); Apps/DuneMobile/Networking/VoiceService.swift; Apps/DuneMobile/Views/VoiceController.swift |
| `host-voice-tts` | Read a reply aloud | `daemon` | `WORKS_AS_IS` | none | duned/src/voice.rs (synthesize, ElevenLabs); Apps/DuneMac/Support/SpeechReader.swift |

## Multi-party

Rooms, and one bot talking to another.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `multi-bot-to-bot` | One bot messages another, in the conversation the owner sees | `daemon` | `NEEDS_DAEMON_WORK` | delivery opens the engine socket, resumes the pointer and submits a prompt; it must run a harness turn instead | duned/src/bot_message.rs; duned/src/transfers.rs; Sources/DuneKit/BotAsk.swift |
| `multi-pet-ask` | The desktop pet's fast ask, in its own bounded session | `daemon` | `NEEDS_DAEMON_WORK` | the route works but answers by submitting an engine prompt; it needs a short-lived harness session per ask | duned/src/bot_message.rs (post_ask, pet session rotation); Sources/DuneKit/PetChat.swift; Apps/DuneMac/Pets/PetBalloonView.swift |
| `multi-rooms` | Group rooms: roster, log, send, rename, disband | `engine` | `AT_RISK` | the engine hosted rooms and its driver chose which members answered; nothing in ACP orchestrates N agents **Mitigation:** duned becomes the room orchestrator: fan one send out to N harness turns in parallel and interleave the logs — a real build, and the only way to keep rooms | duned/src/rooms.rs; Sources/DuneUI/GroupChatViews.swift; Sources/DuneKit/Rooms.swift; Sources/DuneKit/CanonicalBotChat.swift |
| `multi-transfers` | The bot-to-bot transfer log | `daemon` | `WORKS_AS_IS` | none | duned/src/transfers.rs; Sources/DuneKit/BotActivityTracker.swift |

## Lifecycle & diagnostics

Updates, backup, settings, themes, shortcuts, logs.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `life-backup` | Backup: export, zip, import prompt, restore, import | `daemon` | `NEEDS_DAEMON_WORK` | the document is daemon-owned except routines, which it reads through cron.manage; that source goes away | duned/src/backup.rs; duned/src/parity_gaps.rs (backup_zip, import-prompt, read_zip); Sources/DuneKit/BotImport.swift |
| `life-client-logs` | A device's log, saved on the host | `daemon` | `WORKS_AS_IS` | none | duned/src/client_logs.rs; Sources/DuneUI/ClientLogView.swift; Sources/DuneKit/ClientLogUpload.swift |
| `life-health` | Health, version and the About row | `daemon` | `WORKS_AS_IS` | none | duned/src/routes.rs (health); Apps/DuneMac/Views/AboutSettingsTab.swift; Sources/DuneKit/LaunchReadiness.swift |
| `life-integrations` | Integrations: connect a Google account through Composio and run its tools | `daemon` | `NEEDS_HOST_CAPABILITY` | the connect/run routes are daemon-owned REST; a bot reaching a tool needs an MCP tool that calls /v1/integrations/run | duned/src/integrations.rs; Apps/DuneMac/Views/IntegrationsTab.swift; Apps/DuneMobile/Views/IntegrationsScreen.swift; Sources/DuneKit/Integrations.swift |
| `life-live-activity` | Live Activity and the Dynamic Island, one card per turn | `app` | `NEEDS_DAEMON_WORK` | the card is fed by turn events (start, tool, stream, done); those must come from duned's own turn pipeline | Apps/DuneLiveActivity/DuneTurnLiveActivity.swift; Apps/DuneMobile/Views/LiveActivityCoordinator.swift; Sources/DuneKit/BotAvatarActivity.swift |
| `life-pets` | Desktop pets: the bot on your wallpaper, with a balloon and a badge | `app` | `WORKS_AS_IS` | none | Apps/DuneMac/Pets/DesktopPetController.swift; Apps/DuneMac/Pets/DesktopPetPanel.swift; Apps/DuneMac/Pets/PetSettings.swift; docs/PETS.md |
| `life-settings` | Settings: appearance, caching, notifications, computer, integrations, about | `app` | `WORKS_AS_IS` | none | Apps/DuneMac/Views/MacSettingsView.swift; Apps/DuneMobile/Views/SettingsScreen.swift; Apps/DuneMac/Views/CachingSettingsTab.swift; Apps/DuneMac/Views/NotificationsSettingsTab.swift |
| `life-shortcuts` | Keyboard shortcuts: one table, re-recordable, plus the ⌘K palette | `app` | `WORKS_AS_IS` | none | Sources/DuneKit/ShortcutRegistry.swift; Apps/DuneMac/Shortcuts/ShortcutCenter.swift; Apps/DuneMac/Palette/CommandPaletteView.swift; Apps/DuneMac/Views/ShortcutsSettingsTab.swift |
| `life-themes` | Palettes: Midnight, Parchment and the rest | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/Theme.swift; Sources/DuneUI/ThemePicker.swift; Apps/DuneMac/Views/AppearanceSettingsTab.swift |
| `life-update-app` | The app notices a newer build and offers it | `daemon` | `WORKS_AS_IS` | none | duned/src/update.rs; Sources/DuneAppKit/Updates/UpdateChecker.swift; Sources/DuneUI/HostUpdateRow.swift; Apps/DuneMobile/Views/UpdatePrompt.swift |
| `life-update-host` | duned updates itself, checksum-verified, with a rollback | `daemon` | `WORKS_AS_IS` | none | duned/src/update.rs; Apps/DuneMac/Views/AboutSettingsTab.swift; Apps/DuneMac/Support/UpdateReminder.swift |
| `life-workspace` | The Mac's three-pane window: sidebar, conversation, bot panel | `app` | `WORKS_AS_IS` | none | Apps/DuneMac/Workspace/WorkspaceRoot.swift; Apps/DuneMac/Workspace/WorkspaceStore.swift; Apps/DuneMac/Workspace/MacBotPanel.swift; Apps/DuneMac/DuneMacApp.swift |

## Usage & context

How full the window is, and what the session is doing with it.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `work-usage` | The context gauge: 540k/1M tokens, and /context's breakdown | `engine` | `AT_RISK` | ACP reports no token usage; the number in the pill comes from the engine's session.usage **Mitigation:** show the model alone (the pill already does before the first turn) and count what duned can see — prompt bytes and turns — labelled as an estimate, never as a context window | Sources/DuneUI/ComposerModelPill.swift; Sources/DuneUI/TokenCount.swift; Sources/DuneKit/TranscriptBuildMeter.swift |

## Web app

The browser client duned serves at `/app`: the surfaces it has, and the ones it does not.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `web-approvals` | An approval or owner question as a real form the turn waits on | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (approval_form, approval_answer); duned/src/web/turn.rs (Approvals as the turn's Approver, answer_text); duned/src/harness/owner.rs (one OwnerHub, one timeout) |
| `web-attachments` | Upload, list and download a bot's files from the browser (25 MB) | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (attachments_page, upload_attachment, download_attachment); duned/src/web/store.rs (Shelf, safe_name) |
| `web-bot-admin` | Create, edit and delete a bot from the browser | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (bot_list_page, create_bot, edit_bot_page, edit_bot, delete_bot); duned/src/bot_admin.rs (create, edit, delete — the API's own implementation); Apps/DuneMac/Sidebar/BotRowMenu.swift |
| `web-bots` | The roster, and one conversation page per bot | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (bots, roster, nav, bot_list, conversation); duned/src/web/store.rs (Transcript::preview, unread); duned/src/harness/binding.rs (bound_bots) |
| `web-cards` | Secure entry from the browser: credential and clarify cards | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (cards_page, card_markup, card_answer, card_cancel, field_is_masked); duned/src/credentials.rs; duned/src/secrets.rs |
| `web-chat` | Send from the page and watch the reply stream in | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (send, events — SSE, whole turn replayed from n=1); duned/src/web/turn.rs (run: one harness turn per bot, owner hub attached); duned/src/web/assets.rs (the EventSource script) |
| `web-computer` | The bot's computer: live screen, observe and take-over, in the browser | `app` | `NEEDS_APP_WORK` | the display routes and the RFB socket exist on the daemon (/v1/display/status, /start, /stop, /thumbnail, /v1/display/ws); the web app draws no viewer and has no observe/take-over switch | duned/src/display.rs (status, start, stop, thumbnail, /v1/display/ws); duned/src/main.rs (the routes); duned/src/web/mod.rs (no display route); Sources/DuneUI/BotComputerPane.swift |
| `web-conversation-controls` | Title, reset, archive, compress context, stop a turn | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (set_title, reset_conversation, compact_conversation, cancel_turn, archive_page); duned/src/web/store.rs (archive, compact, Meta); duned/src/web/turn.rs (Turn::cancel — the harness CancelFlag); Apps/DuneMac/Conversation/ConversationHeader.swift |
| `web-live-activity` | A turn on the lock screen and in the Dynamic Island | `app` | `NEEDS_APP_WORK` | a browser tab has no Live Activity and no Dynamic Island; the tab title carries the unread count and the roster carries the dot, which is the nearest a page can come | Apps/DuneLiveActivity/DuneTurnLiveActivity.swift; Apps/DuneMobile/Views/LiveActivityCoordinator.swift; duned/src/web/assets.rs (document.title on focus, no OS surface) |
| `web-paging` | Older pages of a long conversation in the browser | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (conversation, `?before=`); duned/src/web/store.rs (page, Page — dense seq, backwards walk) |
| `web-pets` | The desktop pet on the browser's own wallpaper | `app` | `NEEDS_APP_WORK` | a pet is a macOS panel and an iOS widget; the page has no pet, no balloon and no badge — the bot list's live marker is the only activity a browser sees | Apps/DuneMac/Pets/DesktopPetController.swift; duned/src/web/mod.rs (bot_list `live` only); docs/PETS.md |
| `web-push` | A notification while the tab is closed | `daemon` | `NEEDS_DAEMON_WORK` | the roster has an unread dot, a count and a tab-title count, refreshed from GET /app/unread when the tab returns; a closed tab still learns nothing, because the daemon sends no Web Push subscription | duned/src/push.rs (spawn_watcher, state.db); duned/src/web/mod.rs (unread, unread_json — the pull, not a push); duned/src/store.rs (harness_unread) |
| `web-routines` | Routines: see, pause, resume and edit a bot's scheduled prompts | `daemon` | `NEEDS_DAEMON_WORK` | no routine store of duned's own exists yet (rows `work-routines`); the web app has no routines surface at all, so a browser user cannot see or edit a schedule | duned/src/routines.rs (cron.manage passthrough); duned/src/web/mod.rs (no routines page); Sources/DuneUI/BotRoutinesSheet.swift |
| `web-search` | Search bot names and what they have said | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (search_page); Apps/DuneMac/Sidebar/SidebarBotList.swift |
| `web-settings` | Settings: providers, connection, appearance, notifications, sign out | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (settings_page); Apps/DuneMac/Settings/SettingsView.swift |
| `web-shell` | The two-pane shell: a sidebar and a conversation pane, collapsing to one | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (nav, shell, face, roster); duned/assets/web/app.css (the --sidebar/--head/--measure tokens); Apps/DuneMac/Sidebar/BotSidebarView.swift; Apps/DuneMac/Conversation/ConversationPane.swift |
| `web-shortcuts` | The keyboard a browser allows: send, newline, stop, focus search | `app` | `WORKS_AS_IS` | none | duned/src/web/assets.rs (keydown: Enter, Shift+Enter, Cmd/Ctrl+Enter, Escape, slash); Sources/DuneMac/Palette/CommandPaletteView.swift |
| `web-signin` | Sign in from a browser: pairing code, a ?code= link, a paired device, or the host token | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (login_page, login, claim, verify_device); duned/src/pairing.rs (the same store POST /v1/pair/claim redeems); duned/src/local_token.rs |
| `web-thumbnails` | Pictures drawn inline in the transcript | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (message_markup: an img per image attachment); duned/src/web/store.rs (Shelf); Sources/DuneUI/AttachmentPictureThumbnail.swift |
| `web-tools` | Tool cards and the folded reasoning row in the transcript | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (message_markup: tool, reasoning, system rows); duned/src/web/turn.rs (Segment, record_segments); Sources/DuneUI/ToolCard.swift |
| `web-unread` | Unread counts on the roster and in the tab title | `app` | `WORKS_AS_IS` | none | duned/src/web/mod.rs (unread_json, roster); duned/src/web/store.rs (Meta::last_read, unread); Sources/DuneUI/UnreadBadge.swift |
| `web-vault` | The Vault pane in the browser: list, rename, replace, delete | `app` | `NEEDS_APP_WORK` | GET/PATCH/DELETE /v1/vault exist and never return a value; the page has no vault surface, so a secret can be answered in a card but never looked at | duned/src/vault.rs (list, edit_item, delete_item); duned/src/main.rs (the routes); duned/src/web/mod.rs (no vault page); Apps/DuneMac/Credentials/VaultPane.swift |
| `web-voice` | Dictation, hands-free mode and read-aloud in the browser | `app` | `NEEDS_APP_WORK` | duned's voice routes are ready (POST /v1/voice/transcribe, /v1/voice/synthesize); the page has no recorder, no VAD loop, no barge-in and no read-aloud, so a browser user types or nothing | duned/src/voice.rs (transcribe, synthesize); duned/src/main.rs (the two routes); duned/src/web/assets.rs (no MediaRecorder, no Audio, no speech API); Sources/DuneVoice/VoiceLoopController.swift |

## Appendix: the engine seam, in one list

17 features are engine-owned today. Each rides a JSON-RPC method (or an engine→app server request) that must be re-implemented in duned, mapped onto ACP, or retired — this is the worklist a harness adapter is measured against.

| Feature | Status | Seam |
|---|---|---|
| `bot-create` | `NEEDS_DAEMON_WORK` | profiles.create, profiles.list, profiles.describe |
| `bot-sessions-sheet` | `NEEDS_DAEMON_WORK` | session.list, session.active_list, session.archive, session.close, session.title |
| `chat-session-verbs` | `AT_RISK` | session.compress, session.branch, session.undo, session.usage |
| `chat-steer` | `AT_RISK` | prompt.submit busy policy, session.steer |
| `chat-todo-strip` | `NEEDS_HARNESS_ADAPTER` | the engine's todo_list tool, read back out of the transcript |
| `comp-model-pill` | `NEEDS_DAEMON_WORK` | model.options, profiles.configure (model pin) |
| `comp-slash` | `NEEDS_DAEMON_WORK` | commands.catalog, complete.slash, complete.path |
| `card-theme` | `AT_RISK` | engine→app request theme.pick |
| `dec-terminal` | `AT_RISK` | engine→app request terminal.read |
| `work-mcp` | `NEEDS_DAEMON_WORK` | profiles.describe (mcp_servers[]), profiles.configure |
| `work-routines` | `NEEDS_DAEMON_WORK` | cron.manage (list / add / pause / resume / remove) |
| `work-skills` | `NEEDS_HARNESS_ADAPTER` | skills.manage (list/search), profiles.describe (skills[]), profiles.configure |
| `work-subagents` | `AT_RISK` | agents.list, subagent.list, the engine's delegate_task tool |
| `host-desktop` | `NEEDS_HOST_CAPABILITY` | display.status/start/stop/observe/lease.acquire/lease.release, /v1/display/ws (RFB) |
| `host-screenshot` | `NEEDS_HOST_CAPABILITY` | display.thumbnail, the engine's computer_use tool |
| `multi-rooms` | `AT_RISK` | groups.create/list/log/send/rename/disband |
| `work-usage` | `AT_RISK` | session.usage |

## Appendix: everything at risk, with the only way it survives

7 features cannot be provided by ACP v1 as it stands. Each names the mitigation that would keep it — or the sentence to tell the owner if it goes.

### `chat-session-verbs` — /compress, /branch, /undo, /context as composer commands

- **Why:** these are engine session surgery; ACP exposes no compress, branch, undo or usage call, and a harness turn is one child per prompt
- **Seam:** session.compress, session.branch, session.undo, session.usage
- **Mitigation:** drop from the catalogue or forward as text for a harness that honours it; compaction becomes the harness's own policy, so /compress at best reports what it did
- **Evidence:** Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneAppKit/AppModel.swift; duned/src/relay.rs CLIENT_METHODS; duned/src/harness/mod.rs

### `chat-steer` — Send while the bot is busy — steer, queue or redirect the running turn

- **Why:** ACP v1 has no mid-turn injection: a prompt is one frame and the turn ends on its own, and the harness turn route refuses a second send with 409 turn_running rather than queueing it
- **Seam:** prompt.submit busy policy, session.steer
- **Mitigation:** queue in duned and submit as the next prompt — that loses steer and redirect, and today nothing is even queued (the second send is refused); steer proper needs a harness that accepts input mid-turn
- **Evidence:** Sources/DuneUI/Composer.swift; Sources/DuneAppKit/AppModel.swift (steer, submitTurn → .unknown); duned/src/harness_turn.rs (claim, turn_running); duned/src/harness/mod.rs

### `card-theme` — A theme card the agent can push at the app (theme.pick)

- **Why:** the engine emitted this server request; a harness agent never will, because it has no way to address the app
- **Seam:** engine→app request theme.pick
- **Mitigation:** duned can emit the same server request itself on a bot's first turn (it already holds every app socket); the card and the handler keep working unchanged
- **Evidence:** Apps/DuneMac/Conversation/ApprovalRequestView.swift (theme.pick); duned/src/relay.rs (server_request_allowed); Sources/DuneUI/ThemePicker.swift

### `dec-terminal` — Terminal read-back: the live tail of a command on the owner's screen

- **Why:** there is no PTY behind a harness turn: the engine streamed a live tail, while ask_owner kind `terminal.read` can only ask the owner to read their own screen and answer
- **Seam:** engine→app request terminal.read
- **Mitigation:** keep the two replacements that do work — the tool card's tool.update output for shell_exec, and the terminal.read card for the question what does your screen say — and say the live tail itself is retired
- **Evidence:** duned/src/harness/mcp_host.rs (kind `terminal.read`); duned/src/harness/owner.rs; Apps/DuneMobile/Views/MobileApproval.swift (terminal.read); Sources/DuneUI/ToolCard.swift (shell_exec output)

### `work-subagents` — Subagents: /review, and the agents list

- **Why:** the engine spawned and supervised subagents; v1 ACP has no session fork, so there is no way to ask for one
- **Seam:** agents.list, subagent.list, the engine's delegate_task tool
- **Mitigation:** a harness-native task tool if its ACP surface ever exposes one (opencode has one internally); otherwise the feature is a second bot the owner addresses directly
- **Evidence:** Sources/DuneUI/DuneCommandCatalogue.swift (review, agents); duned/src/relay.rs CLIENT_METHODS (agents.list, subagent.list)

### `multi-rooms` — Group rooms: roster, log, send, rename, disband

- **Why:** the engine hosted rooms and its driver chose which members answered; nothing in ACP orchestrates N agents
- **Seam:** groups.create/list/log/send/rename/disband
- **Mitigation:** duned becomes the room orchestrator: fan one send out to N harness turns in parallel and interleave the logs — a real build, and the only way to keep rooms
- **Evidence:** duned/src/rooms.rs; Sources/DuneUI/GroupChatViews.swift; Sources/DuneKit/Rooms.swift; Sources/DuneKit/CanonicalBotChat.swift

### `work-usage` — The context gauge: 540k/1M tokens, and /context's breakdown

- **Why:** ACP reports no token usage; the number in the pill comes from the engine's session.usage
- **Seam:** session.usage
- **Mitigation:** show the model alone (the pill already does before the first turn) and count what duned can see — prompt bytes and turns — labelled as an estimate, never as a context window
- **Evidence:** Sources/DuneUI/ComposerModelPill.swift; Sources/DuneUI/TokenCount.swift; Sources/DuneKit/TranscriptBuildMeter.swift
