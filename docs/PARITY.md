# Feature parity: today's apps + agent engine → these apps + a harness

Every user-facing feature the Dunebot apps have today, who owns it now, and what it takes to keep it once `duned` runs a coding-agent harness (ACP) instead of the agent engine it runs today.

**This file is generated.** The list lives in `Tools/parity/build_parity.py`; `docs/parity.json` is the same records. `python3 Tools/parity/build_parity.py` rewrites both, and `Tests/test_parity_doc.py` fails if they disagree with each other or with the generator.

## How to read it

| Owner today | What that means |
|---|---|
| `app` | app-only — Swift, no host code involved |
| `daemon` | duned owns it (Rust, SQLite, files, or a translator route) |
| `engine` | the agent engine owns it — the seam is a JSON-RPC method over /v1/ws |
| `harness` | would come from OpenCode/omp itself |
| `host` | a host capability (shell, browser, desktop, notifications) |

| Status | What that means |
|---|---|
| `WORKS_AS_IS` | nothing to build; the app and duned already do this and neither depends on the engine |
| `NEEDS_DAEMON_WORK` | duned must gain, lose or rewrite code before this survives |
| `NEEDS_HARNESS_ADAPTER` | the ACP gateway must negotiate, map or supply something per driver |
| `NEEDS_HOST_CAPABILITY` | a machine capability must be exposed to the harness (MCP tool, OS service) |
| `AT_RISK` | the harness has no equivalent and the feature may not survive at all |
| `DROP` | deliberately retired |

Where the owner is `engine`, the **Seam** column names the JSON-RPC method or route the feature rides today — that is the thing that has to be re-implemented or re-pointed. The relay's allow-list is `CLIENT_METHODS` in `duned/src/relay.rs`; the harness's own capabilities are the `Capabilities` structs in `duned/src/harness/drivers.rs`.

## Totals

**88 features.** `WORKS_AS_IS` 40 · `NEEDS_DAEMON_WORK` 24 · `NEEDS_HARNESS_ADAPTER` 7 · `NEEDS_HOST_CAPABILITY` 5 · `AT_RISK` 12

| Status | Count |
|---|---|
| `WORKS_AS_IS` | 40 |
| `NEEDS_DAEMON_WORK` | 24 |
| `NEEDS_HARNESS_ADAPTER` | 7 |
| `NEEDS_HOST_CAPABILITY` | 5 |
| `AT_RISK` | 12 |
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
| `bot-list` | Bot list with each bot's newest line, unread dot and counts | `daemon` | `NEEDS_DAEMON_WORK` | read previews and unread from a transcript store duned owns, not the engine's state.db | duned/src/previews.rs; duned/src/bridge_routes.rs; Apps/DuneMobile/Views/BotListScreen.swift; Apps/DuneMac/Sidebar/SidebarBotList.swift |
| `bot-persona` | A bot's soul / persona text | `engine` | `NEEDS_HARNESS_ADAPTER` | no driver advertises sessionCapabilities.systemPrompt, so the persona is prepended to every prompt | duned/src/bridge_routes.rs (put_defaults_soul); duned/src/harness/binding.rs; docs/HARNESS.md; Sources/DuneUI/BotSettingsPanes.swift |
| `bot-search` | Filter the roster from the sidebar | `app` | `WORKS_AS_IS` | none | Sources/DuneAppKit/SidebarSearch.swift; Sources/DuneKit/BotSearch.swift; Apps/DuneMac/Views/MacSidebarSearchField.swift |
| `bot-sessions-sheet` | A bot's conversation list: switch, archive, close | `engine` | `NEEDS_DAEMON_WORK` | duned owns the session index and its archive flag instead of translating session.list/archive | Apps/DuneMobile/Views/BotSessionsSheet.swift; Apps/DuneMac/Sidebar/BotSessionsSheet.swift; duned/src/bot_sessions.rs |
| `bot-settings` | Per-bot settings panes (identity, model, tools, computer, pet) | `daemon` | `NEEDS_DAEMON_WORK` | re-point the panes from profiles.configure/describe at the binding file and duned's own records | Sources/DuneUI/BotSettingsPanes.swift; Apps/DuneMac/Views/MacBotSettingsSheet.swift; Apps/DuneMobile/Views/BotSettingsDoor.swift; duned/src/bridge_routes.rs |

## Chat, streaming & rendering

One conversation: how a turn arrives, how it is drawn, and how it is kept.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `chat-endless` | Endless conversation: one chat per bot that rolls instead of overflowing | `daemon` | `NEEDS_DAEMON_WORK` | keep the stored pointer, but mint and retire sessions in duned; session.create/archive no longer exist | Sources/DuneKit/EndlessSessionPointer.swift; duned/src/bot_sessions.rs; docs/ENDLESS-CHAT.md; Sources/DuneAppKit/AppModel.swift |
| `chat-image-viewer` | Paged image viewer with zoom | `app` | `WORKS_AS_IS` | none | Sources/DuneUI/ImageViewer.swift; Sources/DuneUI/AttachmentPictureThumbnail.swift |
| `chat-interrupt` | Stop a turn that is running | `engine` | `NEEDS_HARNESS_ADAPTER` | session/cancel is ACP's own verb and every driver claims it; map it to prompt.cancel's UX | duned/src/harness/acp.rs; duned/src/harness/drivers.rs (session_cancel); Sources/DuneAppKit/AppModel.swift (interrupt) |
| `chat-message-actions` | Copy, edit-and-resend, delete a message | `daemon` | `NEEDS_DAEMON_WORK` | the soft-retire writes engine columns (active/compacted); it becomes a write to duned's own rows | duned/src/messages.rs; Sources/DuneKit/MessageRetire.swift; Sources/DuneUI/MessageMenuRow.swift |
| `chat-paging` | Older history pages in a very long conversation | `daemon` | `NEEDS_DAEMON_WORK` | page out of duned's own store; the relay's rewrite of session.resume has nothing to rewrite | duned/src/history.rs; Sources/DuneKit/TranscriptPaging.swift; Sources/DuneUI/EarlierHistoryRow.swift |
| `chat-reactions` | One emoji per message, agreed by every device | `daemon` | `WORKS_AS_IS` | none | duned/src/reactions.rs; Sources/DuneKit/Reactions.swift; Sources/DuneUI/QuickReactionRow.swift |
| `chat-render` | Markdown, tables, code with syntax colour, diffs, very long messages | `app` | `WORKS_AS_IS` | none | Sources/DuneRender/*.swift; Sources/DuneUI/LongMessageBody.swift; Apps/DuneMac/Conversation/MacBlockView.swift; Apps/DuneMac/Conversation/MacCodePalette.swift |
| `chat-search` | Search across every bot's messages | `daemon` | `NEEDS_DAEMON_WORK` | query duned's own store; search.rs today opens each profile's engine state.db read-only | duned/src/search.rs; Sources/DuneKit/ConversationSearch.swift; Sources/DuneKit/TranscriptSearchState.swift |
| `chat-session-verbs` | /compress, /branch, /undo, /context as composer commands | `engine` | `AT_RISK` | these are engine session surgery; ACP exposes no compress, branch, undo or usage call **Mitigation:** drop from the catalogue or forward as text for a harness that honours it; compaction becomes the harness's own policy, so /compress at best reports what it did | Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneAppKit/AppModel.swift; duned/src/relay.rs CLIENT_METHODS |
| `chat-steer` | Send while the bot is busy — steer, queue or redirect the running turn | `engine` | `AT_RISK` | ACP v1 has no mid-turn injection: a prompt is one frame and the turn ends on its own **Mitigation:** queue in duned and submit as the next prompt (loses steer/redirect); per-driver, since a harness that offers a queue is the only real fix | Sources/DuneUI/Composer.swift; Sources/DuneAppKit/AppModel.swift (steer); Sources/DuneKit/GatewayClientActor.swift |
| `chat-streaming` | A reply that streams in as it is written | `engine` | `NEEDS_DAEMON_WORK` | map ACP session/update agent_message_chunk onto message.delta/message.complete and persist the result | duned/src/relay.rs; duned/src/harness/acp.rs; Sources/DuneKit/GatewayEventDecoder.swift; Sources/DuneAppKit/AppModel.swift |
| `chat-thinking` | Thinking / reasoning deltas, folded under the reply | `engine` | `NEEDS_HARNESS_ADAPTER` | map the ACP agent_thought_chunk update kind onto reasoning.delta; no driver has been seen to send one | Sources/DuneKit/GatewayEventDecoder.swift; Sources/DuneRender/IncrementalMarkdown.swift; duned/src/harness/acp.rs |
| `chat-todo-strip` | The agent's task checklist, pinned above the composer | `engine` | `NEEDS_HARNESS_ADAPTER` | TodoBoard parses a {todos:[…]} tool payload; opencode's todo tool must be mapped to that exact shape | Sources/DuneUI/TaskChecklistView.swift; Sources/DuneKit/TodoBoard.swift; duned/src/harness/mcp_host.rs (tool list) |
| `chat-tool-cards` | Tool call cards, grouped into one collapsible run | `engine` | `NEEDS_DAEMON_WORK` | emit tool.start/progress/complete from ACP tool_call and tool_call_update updates | Sources/DuneUI/ToolCard.swift; Sources/DuneUI/ToolRunGroup.swift; Sources/DuneRender/ToolOutputVirtualizer.swift; docs/HARNESS.md |
| `chat-transcript-store` | The transcript itself: kept, reopened and shared by both apps | `engine` | `NEEDS_DAEMON_WORK` | the single largest build: duned must own a transcript store — today eight modules read the engine's state.db | duned/src/history.rs; duned/src/previews.rs; duned/src/search.rs; duned/src/messages.rs; duned/src/push.rs; duned/src/cards.rs |

## Composer & input

The box you type in and the things bolted to it.

| ID | Feature | Owner today | Status | Work required | File evidence |
|---|---|---|---|---|---|
| `comp-attachments` | Attach pictures and files from the composer | `daemon` | `NEEDS_DAEMON_WORK` | duned stores the bytes already; the turn must carry the reference instead of file.attach/image.attach_bytes | Apps/DuneMobile/Views/AttachmentPicker.swift; Apps/DuneMac/Conversation/MacAttachmentMenu.swift; Sources/DuneKit/MessageAttachments.swift; duned/src/routes.rs (upload_attachment) |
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
| `att-vision` | A picture the model can actually see | `engine` | `AT_RISK` | both drivers report images:false and the gateway sends text blocks only, so the model never receives pixels **Mitigation:** OCR the picture on the host into the prompt (lossy, no layout), or wait for a driver that negotiates ACP image content blocks — probe reports it the day one does | duned/src/harness/drivers.rs (Capabilities.images); docs/HARNESS.md ("Images, audio, embedded resources"); Sources/DuneKit/ImageTranscoding.swift |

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
| `dec-approvals` | The approvals inbox and the dangerous-command card | `engine` | `NEEDS_HARNESS_ADAPTER` | opencode asks session/request_permission (omp does not); the gateway must surface it as an approval the app answers | Apps/DuneMac/Conversation/ApprovalInbox.swift; Apps/DuneMac/Conversation/ApprovalRequestView.swift; Apps/DuneMobile/Views/MobileApproval.swift; duned/src/harness/acp.rs |
| `dec-clarify` | A clarify card: the bot asks a question with options and waits | `engine` | `AT_RISK` | ACP has no question/answer request; a harness agent that needs an answer just ends its turn **Mitigation:** a duned MCP host tool (ask_owner) that posts the same server request and blocks on the answer — the app UI is unchanged, the agent must be told to call it | Apps/DuneMac/Views/MacClarifyCard.swift; Sources/DuneKit/GatewayClientActor.swift (clarify.respond); Sources/DuneAppKit/AppModel.swift |
| `dec-cred-cards` | Login cards: the bot asks, the owner answers, the bot consumes — once | `daemon` | `WORKS_AS_IS` | none | duned/src/credentials.rs; duned/src/secrets.rs; Apps/DuneMac/Credentials/CredentialCards.swift; Apps/DuneMobile/Views/MobileCredentialCard.swift |
| `dec-secret` | A secret request: the owner pastes a key the bot needs | `engine` | `AT_RISK` | the request is an engine server request; nothing in ACP carries it **Mitigation:** reuse the credential cards duned already owns (request → answer → consume once) and expose them as an MCP tool | Apps/DuneMac/Conversation/ApprovalRequestView.swift; Sources/DuneKit/VaultItems.swift; duned/src/credentials.rs (the parallel card system) |
| `dec-sudo` | A sudo prompt for a command that needs root | `engine` | `AT_RISK` | no harness knows about sudo on this host; the shell tool it runs is unprivileged **Mitigation:** drop to a documented 'run it in a terminal' path, or add a duned MCP tool that runs one argv under a fixed sudoers rule and reports its exit | Sources/DuneUI/ApprovalCard.swift; Apps/DuneMac/Support/ServerRequestPresentation.swift; duned/src/harness/mcp_host.rs (shell_exec) |
| `dec-terminal` | Terminal read-back: the live tail of a command on the owner's screen | `engine` | `AT_RISK` | terminal.read is an engine request carrying engine-owned PTY state **Mitigation:** the tool card already renders stdout/stderr from shell_exec; keep that and retire the live tail | Apps/DuneMobile/Views/MobileApproval.swift (terminal.read); Sources/DuneKit/GatewayClientActor.swift |
| `dec-vault-code` | A vault code card: one-time code entry for a stored login | `engine` | `AT_RISK` | engine server request; no harness equivalent **Mitigation:** fold into the credential-card mechanism (a card with a single `code` field), which duned already owns end to end | Sources/DuneKit/GatewayClientActor.swift (vault.code); duned/src/vault.rs; duned/src/secrets.rs |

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
| `host-shell-fs` | Shell and file access for the agent on the host | `host` | `NEEDS_HARNESS_ADAPTER` | the harness brings its own tools; duned's five MCP tools overlap them, and only these are confined to the bot's workspace | duned/src/harness/mcp_host.rs (host_time, fs_list, fs_read, shell_exec, bot_state); docs/HARNESS.md |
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

## Appendix: the engine seam, in one list

29 features are engine-owned today. Each rides a JSON-RPC method (or an engine→app server request) that must be re-implemented in duned, mapped onto ACP, or retired — this is the worklist a harness adapter is measured against.

| Feature | Status | Seam |
|---|---|---|
| `bot-create` | `NEEDS_DAEMON_WORK` | profiles.create, profiles.list, profiles.describe |
| `bot-persona` | `NEEDS_HARNESS_ADAPTER` | profiles.configure (soul), profiles.describe |
| `bot-sessions-sheet` | `NEEDS_DAEMON_WORK` | session.list, session.active_list, session.archive, session.close, session.title |
| `chat-interrupt` | `NEEDS_HARNESS_ADAPTER` | prompt.cancel, session.interrupt |
| `chat-session-verbs` | `AT_RISK` | session.compress, session.branch, session.undo, session.usage |
| `chat-steer` | `AT_RISK` | prompt.submit busy policy, session.steer |
| `chat-streaming` | `NEEDS_DAEMON_WORK` | prompt.submit → message.delta / message.interim / message.complete |
| `chat-thinking` | `NEEDS_HARNESS_ADAPTER` | reasoning.delta, thinking.delta |
| `chat-todo-strip` | `NEEDS_HARNESS_ADAPTER` | the engine's todo_list tool, read back out of the transcript |
| `chat-tool-cards` | `NEEDS_DAEMON_WORK` | tool.start, tool.progress, tool.complete |
| `chat-transcript-store` | `NEEDS_DAEMON_WORK` | session.resume, session.history, session.events.since (engine's profiles/<bot>/state.db) |
| `comp-model-pill` | `NEEDS_DAEMON_WORK` | model.options, profiles.configure (model pin) |
| `comp-slash` | `NEEDS_DAEMON_WORK` | commands.catalog, complete.slash, complete.path |
| `att-vision` | `AT_RISK` | image.attach_bytes (a host path the app must never reach directly) |
| `card-theme` | `AT_RISK` | engine→app request theme.pick |
| `dec-approvals` | `NEEDS_HARNESS_ADAPTER` | engine→app request approval; app→engine approval.respond |
| `dec-clarify` | `AT_RISK` | engine→app request clarify; app→engine clarify.respond |
| `dec-secret` | `AT_RISK` | engine→app request secret |
| `dec-sudo` | `AT_RISK` | engine→app request sudo |
| `dec-terminal` | `AT_RISK` | engine→app request terminal.read |
| `dec-vault-code` | `AT_RISK` | engine→app request vault.code |
| `work-mcp` | `NEEDS_DAEMON_WORK` | profiles.describe (mcp_servers[]), profiles.configure |
| `work-routines` | `NEEDS_DAEMON_WORK` | cron.manage (list / add / pause / resume / remove) |
| `work-skills` | `NEEDS_HARNESS_ADAPTER` | skills.manage (list/search), profiles.describe (skills[]), profiles.configure |
| `work-subagents` | `AT_RISK` | agents.list, subagent.list, the engine's delegate_task tool |
| `host-desktop` | `NEEDS_HOST_CAPABILITY` | display.status/start/stop/observe/lease.acquire/lease.release, /v1/display/ws (RFB) |
| `host-screenshot` | `NEEDS_HOST_CAPABILITY` | display.thumbnail, the engine's computer_use tool |
| `multi-rooms` | `AT_RISK` | groups.create/list/log/send/rename/disband |
| `work-usage` | `AT_RISK` | session.usage |

## Appendix: everything at risk, with the only way it survives

12 features cannot be provided by ACP v1 as it stands. Each names the mitigation that would keep it — or the sentence to tell the owner if it goes.

### `chat-session-verbs` — /compress, /branch, /undo, /context as composer commands

- **Why:** these are engine session surgery; ACP exposes no compress, branch, undo or usage call
- **Seam:** session.compress, session.branch, session.undo, session.usage
- **Mitigation:** drop from the catalogue or forward as text for a harness that honours it; compaction becomes the harness's own policy, so /compress at best reports what it did
- **Evidence:** Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneAppKit/AppModel.swift; duned/src/relay.rs CLIENT_METHODS

### `chat-steer` — Send while the bot is busy — steer, queue or redirect the running turn

- **Why:** ACP v1 has no mid-turn injection: a prompt is one frame and the turn ends on its own
- **Seam:** prompt.submit busy policy, session.steer
- **Mitigation:** queue in duned and submit as the next prompt (loses steer/redirect); per-driver, since a harness that offers a queue is the only real fix
- **Evidence:** Sources/DuneUI/Composer.swift; Sources/DuneAppKit/AppModel.swift (steer); Sources/DuneKit/GatewayClientActor.swift

### `att-vision` — A picture the model can actually see

- **Why:** both drivers report images:false and the gateway sends text blocks only, so the model never receives pixels
- **Seam:** image.attach_bytes (a host path the app must never reach directly)
- **Mitigation:** OCR the picture on the host into the prompt (lossy, no layout), or wait for a driver that negotiates ACP image content blocks — probe reports it the day one does
- **Evidence:** duned/src/harness/drivers.rs (Capabilities.images); docs/HARNESS.md ("Images, audio, embedded resources"); Sources/DuneKit/ImageTranscoding.swift

### `card-theme` — A theme card the agent can push at the app (theme.pick)

- **Why:** the engine emitted this server request; a harness agent never will, because it has no way to address the app
- **Seam:** engine→app request theme.pick
- **Mitigation:** duned can emit the same server request itself on a bot's first turn (it already holds every app socket); the card and the handler keep working unchanged
- **Evidence:** Apps/DuneMac/Conversation/ApprovalRequestView.swift (theme.pick); duned/src/relay.rs (server_request_allowed); Sources/DuneUI/ThemePicker.swift

### `dec-clarify` — A clarify card: the bot asks a question with options and waits

- **Why:** ACP has no question/answer request; a harness agent that needs an answer just ends its turn
- **Seam:** engine→app request clarify; app→engine clarify.respond
- **Mitigation:** a duned MCP host tool (ask_owner) that posts the same server request and blocks on the answer — the app UI is unchanged, the agent must be told to call it
- **Evidence:** Apps/DuneMac/Views/MacClarifyCard.swift; Sources/DuneKit/GatewayClientActor.swift (clarify.respond); Sources/DuneAppKit/AppModel.swift

### `dec-secret` — A secret request: the owner pastes a key the bot needs

- **Why:** the request is an engine server request; nothing in ACP carries it
- **Seam:** engine→app request secret
- **Mitigation:** reuse the credential cards duned already owns (request → answer → consume once) and expose them as an MCP tool
- **Evidence:** Apps/DuneMac/Conversation/ApprovalRequestView.swift; Sources/DuneKit/VaultItems.swift; duned/src/credentials.rs (the parallel card system)

### `dec-sudo` — A sudo prompt for a command that needs root

- **Why:** no harness knows about sudo on this host; the shell tool it runs is unprivileged
- **Seam:** engine→app request sudo
- **Mitigation:** drop to a documented 'run it in a terminal' path, or add a duned MCP tool that runs one argv under a fixed sudoers rule and reports its exit
- **Evidence:** Sources/DuneUI/ApprovalCard.swift; Apps/DuneMac/Support/ServerRequestPresentation.swift; duned/src/harness/mcp_host.rs (shell_exec)

### `dec-terminal` — Terminal read-back: the live tail of a command on the owner's screen

- **Why:** terminal.read is an engine request carrying engine-owned PTY state
- **Seam:** engine→app request terminal.read
- **Mitigation:** the tool card already renders stdout/stderr from shell_exec; keep that and retire the live tail
- **Evidence:** Apps/DuneMobile/Views/MobileApproval.swift (terminal.read); Sources/DuneKit/GatewayClientActor.swift

### `dec-vault-code` — A vault code card: one-time code entry for a stored login

- **Why:** engine server request; no harness equivalent
- **Seam:** engine→app request vault.code
- **Mitigation:** fold into the credential-card mechanism (a card with a single `code` field), which duned already owns end to end
- **Evidence:** Sources/DuneKit/GatewayClientActor.swift (vault.code); duned/src/vault.rs; duned/src/secrets.rs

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
