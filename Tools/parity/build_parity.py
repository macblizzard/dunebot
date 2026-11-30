#!/usr/bin/env python3
"""Generate `docs/PARITY.md` and `docs/parity.json` from one list.

Both files are rendered from `FEATURES` below, so they cannot drift: the markdown table
and the JSON array are two views of the same records. `--check` re-renders in memory and
fails if either file on disk differs, which is what `Tests/test_parity_doc.py` calls.

Run from the repository root:

    python3 Tools/parity/build_parity.py          # write both files
    python3 Tools/parity/build_parity.py --check  # exit 1 if stale
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MD_PATH = ROOT / "docs" / "PARITY.md"
JSON_PATH = ROOT / "docs" / "parity.json"

# ---------------------------------------------------------------------------------------------
# The two vocabularies. The test asserts every record uses one of these spellings.
# ---------------------------------------------------------------------------------------------

STATUSES = (
    "WORKS_AS_IS",
    "NEEDS_APP_WORK",
    "NEEDS_DAEMON_WORK",
    "NEEDS_HARNESS_ADAPTER",
    "NEEDS_HOST_CAPABILITY",
    "AT_RISK",
    "DROP",
)

OWNERS = ("app", "daemon", "engine", "harness", "host")

STATUS_MEANING = {
    "WORKS_AS_IS": "nothing to build; the app and duned already do this and neither depends on the engine",
    "NEEDS_APP_WORK": "the host side is done — a client surface must call it (the Swift apps still take the relay, or a browser page is missing)",
    "NEEDS_DAEMON_WORK": "duned must gain, lose or rewrite code before this survives",
    "NEEDS_HARNESS_ADAPTER": "the ACP gateway must negotiate, map or supply something per driver",
    "NEEDS_HOST_CAPABILITY": "a machine capability must be exposed to the harness (MCP tool, OS service)",
    "AT_RISK": "the harness has no equivalent and the feature may not survive at all",
    "DROP": "deliberately retired",
}

OWNER_MEANING = {
    "app": "a client surface only — the Swift apps, or the browser app duned serves at `/app`",
    "daemon": "duned owns it (Rust, SQLite, files, or a translator route)",
    "engine": "the agent engine owns it — the seam is a JSON-RPC method over /v1/ws",
    "harness": "would come from OpenCode/omp itself",
    "host": "a host capability (shell, browser, desktop, notifications)",
}

AREAS = (
    ("Onboarding & pairing", "Finding the host, proving you own it, and coming back after a restart."),
    ("Bots & identity", "The roster: creating, naming, sorting, drawing and deleting the things you talk to."),
    ("Chat, streaming & rendering", "One conversation: how a turn arrives, how it is drawn, and how it is kept."),
    ("Composer & input", "The box you type in and the things bolted to it."),
    ("Attachments & documents", "Bytes in and bytes out of a turn."),
    ("Cards & rich surfaces", "The three renderers a bot can paint outside plain markdown."),
    ("Decisions & secure entry", "Every place a turn stops and needs the owner."),
    ("Work surfaces", "Schedules, memory, notes, secrets, skills, files."),
    ("Host capabilities", "Speech, the shared screen, the owner's Mac, the browser, banners."),
    ("Multi-party", "Rooms, and one bot talking to another."),
    ("Lifecycle & diagnostics", "Updates, backup, settings, themes, shortcuts, logs."),
    ("Usage & context", "How full the window is, and what the session is doing with it."),
    ("Web app", "The browser client duned serves at `/app`: the surfaces it has, and the ones it does not."),
)

# ---------------------------------------------------------------------------------------------
# The list. One dict per user-facing feature.
#
#   id        stable key, lowercase-hyphenated, unique — the join between the two files
#   area      one of AREAS
#   feature   what a person would call it
#   owner     who owns it today (OWNERS)
#   status    parity against the harness architecture (STATUSES)
#   work      the build required, in one line ("none" for WORKS_AS_IS)
#   evidence  file paths (and the function, where it matters)
#   seam      for engine-owned rows: the exact JSON-RPC method or route that is the seam
#   mitigation for AT_RISK rows: the only way it could still work
# ---------------------------------------------------------------------------------------------

FEATURES: list[dict] = [
    # ------------------------------------------------------------------ Onboarding & pairing
    dict(
        id="pair-code",
        area="Onboarding & pairing",
        feature="Add a host and pair with a six-digit code",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/routes.rs (pair_start, pair_claim, token); Apps/DuneMobile/Views/PairingSheet.swift; Apps/DuneMac/Pairing/PairingClaim.swift",
        seam="",
    ),
    dict(
        id="pair-qr",
        area="Onboarding & pairing",
        feature="Pair by QR code (scan on the phone, show on the Mac)",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="Apps/DuneMobile/Views/QRScannerView.swift; Sources/DuneUI/QRCodeView.swift; Sources/DuneAppKit/PairingLink.swift; Apps/DuneMobile/Views/PairAnotherDeviceSheet.swift",
        seam="",
    ),
    dict(
        id="pair-devices",
        area="Onboarding & pairing",
        feature="Device list, revoke a device, unpair",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/routes.rs (devices, revoke, delete_revoked_device); Apps/DuneMac/Views/MacDevicesView.swift; Apps/DuneMac/Pairing/MacDeviceService.swift",
        seam="",
    ),
    dict(
        id="pair-token",
        area="Onboarding & pairing",
        feature="Advanced: pair with a hand-issued device token and WS URL",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="Apps/DuneMac/Pairing/BridgeTokenExchange.swift; Apps/DuneMac/Pairing/UnpairedGatewayClient.swift; docs/APPS.md",
        seam="",
    ),
    dict(
        id="boot-gate",
        area="Onboarding & pairing",
        feature="Boot screen, launch gate and the reconnecting banner",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/BootScreen.swift; Sources/DuneUI/ConnectionBanner.swift; Sources/DuneAppKit/LaunchGateView.swift; Sources/DuneKit/LaunchReadiness.swift",
        seam="",
    ),
    # ------------------------------------------------------------------ Bots & identity
    dict(
        id="bot-list",
        area="Bots & identity",
        feature="Bot list with each bot's newest line, unread dot and counts",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/previews.rs (build — the harness branch); duned/src/store.rs (harness_preview, harness_unread); Apps/DuneMobile/Views/BotListScreen.swift; Apps/DuneMac/Sidebar/SidebarBotList.swift",
        seam="",
    ),
    dict(
        id="bot-create",
        area="Bots & identity",
        feature="Add a bot from the roster",
        owner="engine",
        status="NEEDS_DAEMON_WORK",
        work="duned mints the bot itself (dirs, binding.json, session) instead of calling profiles.create",
        evidence="Sources/DuneUI/BotAdminViews.swift; Sources/DuneAppKit/AppModel.swift (createBot); duned/src/relay.rs CLIENT_METHODS",
        seam="profiles.create, profiles.list, profiles.describe",
    ),
    dict(
        id="bot-settings",
        area="Bots & identity",
        feature="Per-bot settings panes (identity, model, tools, computer, pet)",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="re-point the panes from profiles.configure/describe at the binding file and duned's own records",
        evidence="Sources/DuneUI/BotSettingsPanes.swift; Apps/DuneMac/Views/MacBotSettingsSheet.swift; Apps/DuneMobile/Views/BotSettingsDoor.swift; duned/src/bridge_routes.rs",
        seam="profiles.configure, profiles.describe",
    ),
    dict(
        id="bot-persona",
        area="Bots & identity",
        feature="A bot's soul / persona text",
        owner="app",
        status="NEEDS_APP_WORK",
        work="the persona is a field in the bot's binding.json and the turn prepends it (or sends systemPrompt when the driver advertised one); the apps' editor still writes the engine's soul through profiles.configure",
        evidence="duned/src/harness/binding.rs (persona); duned/src/harness_turn.rs (persona prepended, context injected); duned/src/bridge_routes.rs (put_defaults_soul); Sources/DuneUI/BotSettingsPanes.swift",
        seam="",
    ),
    dict(
        id="bot-categories",
        area="Bots & identity",
        feature="Bot groups: create, rename, reorder, move between",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/bridge_routes.rs (categories, order, patch, delete); Sources/DuneAppKit/BotGrouping.swift; Apps/DuneMac/Sidebar/BotCategorySheet.swift",
        seam="",
    ),
    dict(
        id="bot-icons",
        area="Bots & identity",
        feature="Bot icon: a picture, or a shape and a palette",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/bridge_routes.rs (bot-icons); duned/src/bot_avatar.rs; Sources/DuneUI/BotIconGallery.swift; Apps/DuneMobile/Views/BotIconPicker.swift",
        seam="",
    ),
    dict(
        id="bot-avatar-editor",
        area="Bots & identity",
        feature="Drawn-face editor: 12 shapes, 4 materials, eyes, colour, paste a definition",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/OpenBotAvatar/OpenBotAvatarEditor.swift; Sources/DuneUI/OpenBotAvatar/OpenBotAvatarPresets.swift; duned/src/bot_avatar.rs; Sources/DuneUI/OpenBotAvatar/Glass/",
        seam="",
    ),
    dict(
        id="bot-face-states",
        area="Bots & identity",
        feature="The eight activity words, on the badge, the face, the header and the pet",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/BotStateBadge.swift; Sources/DuneKit/BotStateWord.swift; Sources/DuneKit/BotActivityTracker.swift; Sources/DuneUI/BotAvatarMotion.swift",
        seam="",
    ),
    dict(
        id="bot-disable-delete",
        area="Bots & identity",
        feature="Hide, disable (pauses schedules) and delete a bot, with an archive first",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/bot_admin.rs; duned/src/bridge_routes.rs (bots/disabled); Sources/DuneUI/BotAdminViews.swift",
        seam="",
    ),
    dict(
        id="bot-search",
        area="Bots & identity",
        feature="Filter the roster from the sidebar",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneAppKit/SidebarSearch.swift; Sources/DuneKit/BotSearch.swift; Apps/DuneMac/Views/MacSidebarSearchField.swift",
        seam="",
    ),
    dict(
        id="bot-sessions-sheet",
        area="Bots & identity",
        feature="A bot's conversation list: switch, archive, close",
        owner="engine",
        status="NEEDS_DAEMON_WORK",
        work="duned owns the session index and its archive flag instead of translating session.list/archive",
        evidence="Apps/DuneMobile/Views/BotSessionsSheet.swift; Apps/DuneMac/Sidebar/BotSessionsSheet.swift; duned/src/bot_sessions.rs",
        seam="session.list, session.active_list, session.archive, session.close, session.title",
    ),
    # ------------------------------------------------------------------ Chat
    dict(
        id="chat-streaming",
        area="Chat, streaming & rendering",
        feature="A reply that streams in as it is written",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness_turn.rs (post_message, events — one turn per bot, message.delta); duned/src/harness/mod.rs (run_turn_with); Sources/DuneKit/BotEventsClient.swift; Sources/DuneAppKit/AppModel.swift (submitTurn, observeHarnessEvents)",
        seam="",
    ),
    dict(
        id="chat-thinking",
        area="Chat, streaming & rendering",
        feature="Thinking / reasoning deltas, folded under the reply",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/acp.rs (SessionUpdate::class — agent_thought_chunk vs agent_message_chunk, by discriminator); duned/src/harness/mod.rs (update_event: thought text on `thought`, never `text`); duned/src/harness_turn.rs (message.thought, never accumulated); Sources/DuneKit/BotEventsClient.swift (message.thought → .thinkingDelta); Sources/DuneAppKit/AppModel.swift (thinkingDelta → reasoningText, a reasoning row beside the answer); duned/tests/harness_turn.rs (reasoning_streams_beside_the_answer_and_never_into_it); docs/HARNESS.md (Where each session/update goes)",
        seam="",
    ),
    dict(
        id="chat-tool-cards",
        area="Chat, streaming & rendering",
        feature="Tool call cards, grouped into one collapsible run",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness_turn.rs (tool.update from every tool_call* update); duned/src/harness/mod.rs (update events); Sources/DuneKit/BotEventsClient.swift (BotEventDecoder — tool.update → .tool); Sources/DuneUI/ToolCard.swift; Sources/DuneUI/ToolRunGroup.swift",
        seam="",
    ),
    dict(
        id="chat-render",
        area="Chat, streaming & rendering",
        feature="Markdown, tables, code with syntax colour, diffs, very long messages",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneRender/*.swift; Sources/DuneUI/LongMessageBody.swift; Apps/DuneMac/Conversation/MacBlockView.swift; Apps/DuneMac/Conversation/MacCodePalette.swift",
        seam="",
    ),
    dict(
        id="chat-transcript-store",
        area="Chat, streaming & rendering",
        feature="The transcript itself: kept, reopened and shared by both apps",
        owner="app",
        status="NEEDS_APP_WORK",
        work="duned's own harness_messages table stores a harness bot's turns and GET /v1/bots/{bot}/messages serves them paged; the apps still reopen a conversation with session.resume, so a harness bot's history never reaches them",
        evidence="duned/src/store.rs (harness_messages, append_harness_message, harness_page); duned/src/harness_turn.rs (get_messages); Apps/DuneAppKit/AppModel.swift",
        seam="",
    ),
    dict(
        id="chat-paging",
        area="Chat, streaming & rendering",
        feature="Older history pages in a very long conversation",
        owner="app",
        status="NEEDS_APP_WORK",
        work="GET /v1/bots/{bot}/messages?before=&limit= pages duned's own rows and returns a cursor (the web app already walks it with ?before=); the apps' earlier-history row still pages session.resume, so nothing on that path asks the new route",
        evidence="duned/src/harness_turn.rs (get_messages, PageQuery); duned/src/store.rs (harness_page, Page); duned/src/web/mod.rs (conversation `?before=`); Sources/DuneUI/EarlierHistoryRow.swift",
        seam="",
    ),
    dict(
        id="chat-endless",
        area="Chat, streaming & rendering",
        feature="Endless conversation: one chat per bot that rolls instead of overflowing",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="keep the stored pointer, but mint and retire sessions in duned; session.create/archive no longer exist",
        evidence="Sources/DuneKit/EndlessSessionPointer.swift; duned/src/bot_sessions.rs; docs/ENDLESS-CHAT.md; Sources/DuneAppKit/AppModel.swift",
        seam="session.create, session.set_hidden, session.archive, session.reclaimed",
    ),
    dict(
        id="chat-message-actions",
        area="Chat, streaming & rendering",
        feature="Copy, edit-and-resend, delete a message",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the soft-retire writes engine columns (active/compacted); it becomes a write to duned's own rows",
        evidence="duned/src/messages.rs; Sources/DuneKit/MessageRetire.swift; Sources/DuneUI/MessageMenuRow.swift",
        seam="writes profiles/<bot>/state.db messages.active / .compacted",
    ),
    dict(
        id="chat-reactions",
        area="Chat, streaming & rendering",
        feature="One emoji per message, agreed by every device",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/reactions.rs; Sources/DuneKit/Reactions.swift; Sources/DuneUI/QuickReactionRow.swift",
        seam="",
    ),
    dict(
        id="chat-search",
        area="Chat, streaming & rendering",
        feature="Search across every bot's messages",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="query duned's own store; search.rs today opens each profile's engine state.db read-only",
        evidence="duned/src/search.rs; Sources/DuneKit/ConversationSearch.swift; Sources/DuneKit/TranscriptSearchState.swift",
        seam="reads profiles/<bot>/state.db (SELECT over messages)",
    ),
    dict(
        id="chat-steer",
        area="Chat, streaming & rendering",
        feature="Send while the bot is busy — steer, queue or redirect the running turn",
        owner="engine",
        status="AT_RISK",
        work="ACP v1 has no mid-turn injection: a prompt is one frame and the turn ends on its own, and the harness turn route refuses a second send with 409 turn_running rather than queueing it",
        evidence="Sources/DuneUI/Composer.swift; Sources/DuneAppKit/AppModel.swift (steer, submitTurn → .unknown); duned/src/harness_turn.rs (claim, turn_running); duned/src/harness/mod.rs",
        seam="prompt.submit busy policy, session.steer",
        mitigation="queue in duned and submit as the next prompt — that loses steer and redirect, and today nothing is even queued (the second send is refused); steer proper needs a harness that accepts input mid-turn",
    ),
    dict(
        id="chat-interrupt",
        area="Chat, streaming & rendering",
        feature="Stop a turn that is running",
        owner="app",
        status="NEEDS_APP_WORK",
        work="the daemon's POST /v1/bots/{bot}/messages/{turn_id}/cancel ships — ACP session/cancel, then SIGTERM and SIGKILL after the grace; the apps' stop button still calls session.interrupt on the relay, so it never reaches a harness turn",
        evidence="duned/src/harness_turn.rs (cancel_turn); duned/src/harness/mod.rs (session/cancel, CANCEL_GRACE, kill ladder); Sources/DuneAppKit/AppModel.swift (interrupt); Sources/DuneKit/GatewayClientActor.swift (session.interrupt)",
        seam="",
    ),
    dict(
        id="chat-session-verbs",
        area="Chat, streaming & rendering",
        feature="/compress, /branch, /undo, /context as composer commands",
        owner="engine",
        status="AT_RISK",
        work="these are engine session surgery; ACP exposes no compress, branch, undo or usage call, and a harness turn is one child per prompt",
        evidence="Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneAppKit/AppModel.swift; duned/src/relay.rs CLIENT_METHODS; duned/src/harness/mod.rs",
        seam="session.compress, session.branch, session.undo, session.usage",
        mitigation="drop from the catalogue or forward as text for a harness that honours it; compaction becomes the harness's own policy, so /compress at best reports what it did",
    ),
    dict(
        id="chat-todo-strip",
        area="Chat, streaming & rendering",
        feature="The agent's task checklist, pinned above the composer",
        owner="engine",
        status="NEEDS_HARNESS_ADAPTER",
        work="TodoBoard parses a {todos:[…]} tool payload; opencode's todo tool must be mapped to that exact shape",
        evidence="Sources/DuneUI/TaskChecklistView.swift; Sources/DuneKit/TodoBoard.swift; duned/src/harness/mcp_host.rs (tool list)",
        seam="the engine's todo_list tool, read back out of the transcript",
    ),
    dict(
        id="chat-image-viewer",
        area="Chat, streaming & rendering",
        feature="Paged image viewer with zoom",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/ImageViewer.swift; Sources/DuneUI/AttachmentPictureThumbnail.swift",
        seam="",
    ),
    # ------------------------------------------------------------------ Composer
    dict(
        id="comp-text",
        area="Composer & input",
        feature="The composer: multiline text, send, attachment tray",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/Composer.swift; Sources/DuneUI/ComposerTextView.swift; Apps/DuneMac/Conversation/MacComposerBar.swift",
        seam="",
    ),
    dict(
        id="comp-model-pill",
        area="Composer & input",
        feature="The model pill: provider/model, and the picker behind it",
        owner="engine",
        status="NEEDS_DAEMON_WORK",
        work="duned already reads model.options; the pick must write the binding's model into the driver's config file",
        evidence="Sources/DuneUI/ComposerModelPill.swift; duned/src/providers.rs; duned/src/harness/binding.rs; Apps/DuneMac/Views/MacModelSheet.swift",
        seam="model.options, profiles.configure (model pin)",
    ),
    dict(
        id="comp-slash",
        area="Composer & input",
        feature="Slash commands: the catalogue, completion and hints",
        owner="engine",
        status="NEEDS_DAEMON_WORK",
        work="DuneCommandCatalogue is a static list of 67 engine commands; duned must serve its own catalogue",
        evidence="Sources/DuneUI/DuneCommandCatalogue.swift; Sources/DuneUI/DuneCommandsHelpSheet.swift; Sources/DuneKit/ShortcutDocument.swift",
        seam="commands.catalog, complete.slash, complete.path",
    ),
    dict(
        id="comp-attachments",
        area="Composer & input",
        feature="Attach pictures and files from the composer",
        owner="app",
        status="NEEDS_APP_WORK",
        work="POST /v1/attachments stores the bytes and the turn already turns an @image:/@file: line in the prompt into an ACP content block (or an honest text notice); the composer still calls file.attach/image.attach_bytes on the relay, so a harness bot receives nothing",
        evidence="duned/src/routes.rs (upload_attachment, download_attachment, delete_attachment); duned/src/harness/images.rs; Sources/DuneAppKit/AppModel.swift (attach, outgoing with refs); Sources/DuneKit/GatewayClientActor.swift (file.attach, image.attach_bytes)",
        seam="",
    ),
    dict(
        id="comp-prefs",
        area="Composer & input",
        feature="Composer preferences and drafts, per device",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/ComposerPreferences.swift; Sources/DuneKit/SentAttachment.swift; Sources/DuneKit/CanonicalBotChat.swift",
        seam="",
    ),
    dict(
        id="comp-session-row",
        area="Composer & input",
        feature="The session row: which conversation, which model, how full",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/ComposerSessionRow.swift; Sources/DuneUI/StatusChip.swift; Sources/DuneUI/TokenCount.swift",
        seam="",
    ),
    # ------------------------------------------------------------------ Attachments
    dict(
        id="att-upload",
        area="Attachments & documents",
        feature="Upload a file to the host (25 MiB, raw body)",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/routes.rs (upload_attachment, download_attachment, delete_attachment); duned/src/attachments.rs",
        seam="",
    ),
    dict(
        id="att-thumbnails",
        area="Attachments & documents",
        feature="Thumbnails and full-size pictures in a transcript, cached on the device",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/parity_gaps.rs (attachment_file); duned/src/attachment_refs.rs; Sources/DuneKit/AttachmentImageStore.swift; Apps/DuneMobile/Views/AttachmentThumbnail.swift",
        seam="",
    ),
    dict(
        id="att-office",
        area="Attachments & documents",
        feature="Excel, Word and PDF: text extracted on the host and sent with the turn",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/office.rs; duned/src/bot_message.rs (documents on a delivery); Apps/DuneMac/Conversation/MacAttachmentQuickLook.swift",
        seam="",
    ),
    dict(
        id="att-vision",
        area="Attachments & documents",
        feature="A picture the model can actually see",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/images.rs (route: image_blocks or text_fallback, with the reason); duned/src/harness/mod.rs (the attachments event); duned/src/harness/mcp_host.rs (fs_read bytes/base64); duned/tests/fixtures/fake_acp.py; docs/HARNESS.md (Images the model can see)",
        seam="",
        mitigation="",
    ),
    dict(
        id="att-bot-files",
        area="Attachments & documents",
        feature="A bot hands a file back, linked in the reply",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the route and the row exist; the bundled office-files skill must be installed into each harness home",
        evidence="duned/src/workspace.rs; duned/src/skills.rs; Sources/DuneUI/DuneFileLinkCard.swift; Sources/DuneKit/AttachmentFiles.swift",
        seam="",
    ),
    # ------------------------------------------------------------------ Cards
    dict(
        id="card-agent",
        area="Cards & rich surfaces",
        feature="Agent cards (card.v1): approval, task, draft-email, infographic",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the route, the snapshot and the renderer all work; the skill that teaches a bot to write the marker must land in the harness home",
        evidence="duned/src/cards.rs; Sources/DuneCards/CardView.swift; Sources/DuneCards/CardMarker.swift; Sources/DuneCards/InfographicCard.swift",
        seam="",
    ),
    dict(
        id="card-genui",
        area="Cards & rich surfaces",
        feature="genui boards: the host page, the plugin bundle, saved block state",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/genui.rs; Sources/DuneUI/GenUICard.swift; Sources/DuneKit/GenUIBlocks.swift; setup/plugins/dune-genui",
        seam="",
    ),
    dict(
        id="card-a2ui",
        area="Cards & rich surfaces",
        feature="A2UI surfaces, with a switch to turn drawing off",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneA2UI/A2UISurfaceView.swift; Sources/DuneA2UI/A2UISurfaceSettings.swift; duned/src/main.rs (genui routes)",
        seam="",
    ),
    dict(
        id="card-theme",
        area="Cards & rich surfaces",
        feature="A theme card the agent can push at the app (theme.pick)",
        owner="engine",
        status="AT_RISK",
        work="the engine emitted this server request; a harness agent never will, because it has no way to address the app",
        evidence="Apps/DuneMac/Conversation/ApprovalRequestView.swift (theme.pick); duned/src/relay.rs (server_request_allowed); Sources/DuneUI/ThemePicker.swift",
        seam="engine→app request theme.pick",
        mitigation="duned can emit the same server request itself on a bot's first turn (it already holds every app socket); the card and the handler keep working unchanged",
    ),
    # ------------------------------------------------------------------ Decisions
    dict(
        id="dec-approvals",
        area="Decisions & secure entry",
        feature="The approvals inbox and the dangerous-command card",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/owner.rs (ask_permission, OwnerApprover, allow-once/always/deny); duned/src/harness/acp.rs (PermissionRequest); duned/src/harness_turn.rs (attach_owner_stream, answer_request); Apps/DuneMac/Conversation/ApprovalInbox.swift; Apps/DuneMobile/Views/MobileApproval.swift; docs/HARNESS.md (driver table: omp asks nothing)",
        seam="",
    ),
    dict(
        id="dec-clarify",
        area="Decisions & secure entry",
        feature="A clarify card: the bot asks a question with options and waits",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/owner.rs (ask — the blocking wait, the timeout, request.cancel); duned/src/harness/mcp_host.rs (ask_owner, kind `clarify`); duned/src/harness_turn.rs (server_request / request.cancel); Apps/DuneMac/Views/MacClarifyCard.swift; duned/src/web/mod.rs (cards_page)",
        seam="",
    ),
    dict(
        id="dec-sudo",
        area="Decisions & secure entry",
        feature="A sudo prompt for a command that needs root",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/owner.rs (kind `sudo`, the `password` field); duned/src/harness/mcp_host.rs (use_secret runs one argv with the value in its environment, never in argv); docs/HARNESS.md (the secret rule)",
        seam="",
    ),
    dict(
        id="dec-secret",
        area="Decisions & secure entry",
        feature="A secret request: the owner pastes a key the bot needs",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/owner.rs (secret_result, OwnerGrant — Debug redacts, the value never rides a result); duned/src/harness/mcp_host.rs (ask_owner kind `secret`, use_secret, DUNE_OWNER_SECRET); duned/src/web/mod.rs (masked field); Apps/DuneMac/Conversation/ApprovalRequestView.swift",
        seam="",
    ),
    dict(
        id="dec-vault-code",
        area="Decisions & secure entry",
        feature="A vault code card: one-time code entry for a stored login",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/harness/owner.rs (kind `vault.code`, the `code` field becomes the grant); duned/src/harness/mcp_host.rs (use_secret spends it once); duned/src/vault.rs; duned/src/secrets.rs; Apps/DuneMac/Conversation/ApprovalRequestView.swift",
        seam="",
    ),
    dict(
        id="dec-terminal",
        area="Decisions & secure entry",
        feature="Terminal read-back: the live tail of a command on the owner's screen",
        owner="engine",
        status="AT_RISK",
        work="there is no PTY behind a harness turn: the engine streamed a live tail, while ask_owner kind `terminal.read` can only ask the owner to read their own screen and answer",
        evidence="duned/src/harness/mcp_host.rs (kind `terminal.read`); duned/src/harness/owner.rs; Apps/DuneMobile/Views/MobileApproval.swift (terminal.read); Sources/DuneUI/ToolCard.swift (shell_exec output)",
        seam="engine→app request terminal.read",
        mitigation="keep the two replacements that do work — the tool card's tool.update output for shell_exec, and the terminal.read card for the question what does your screen say — and say the live tail itself is retired",
    ),
    dict(
        id="dec-cred-cards",
        area="Decisions & secure entry",
        feature="Login cards: the bot asks, the owner answers, the bot consumes — once",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/credentials.rs; duned/src/secrets.rs; Apps/DuneMac/Credentials/CredentialCards.swift; Apps/DuneMobile/Views/MobileCredentialCard.swift",
        seam="",
    ),
    # ------------------------------------------------------------------ Work surfaces
    dict(
        id="work-routines",
        area="Work surfaces",
        feature="Routines: scheduled prompts, with pause, resume and delete",
        owner="engine",
        status="NEEDS_DAEMON_WORK",
        work="cron.manage is the engine's cron store; duned must own a scheduler and fire a harness turn on the tick",
        evidence="duned/src/routines.rs; Sources/DuneUI/BotRoutinesSheet.swift; Sources/DuneUI/RoutineEditorSheet.swift; Sources/DuneKit/Routines.swift",
        seam="cron.manage (list / add / pause / resume / remove)",
    ),
    dict(
        id="work-memory",
        area="Work surfaces",
        feature="The memory editor: MEMORY.md and USER.md, with a character budget",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the editor and its 409 are daemon-owned; the engine injected the file into the turn, so duned must now do that",
        evidence="duned/src/bot_docs.rs; Sources/DuneUI/BotMemoryEditor.swift; Sources/DuneUI/BotMemorySheet.swift; Sources/DuneKit/BotMemory.swift",
        seam="the engine read memories/*.md into the system prompt",
    ),
    dict(
        id="work-notes",
        area="Work surfaces",
        feature="A bot's notes file, edited from the app",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/bot_docs.rs (notes_get, notes_put); Sources/DuneUI/BotNotesSheet.swift; Sources/DuneKit/BotNotes.swift",
        seam="",
    ),
    dict(
        id="work-vault",
        area="Work surfaces",
        feature="The Vault pane: list, rename, replace, delete — never a value on screen",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/vault.rs; duned/src/secrets.rs; Apps/DuneMac/Credentials/VaultPane.swift; Apps/DuneMobile/Views/VaultScreen.swift",
        seam="",
    ),
    dict(
        id="work-skills",
        area="Work surfaces",
        feature="The Skills page: what this bot can do, and a switch per skill",
        owner="engine",
        status="NEEDS_HARNESS_ADAPTER",
        work="skills.manage enumerates <profile>/skills/; the adapter must project the harness's own skill/agent dirs into that page and honour the toggle",
        evidence="duned/src/skills.rs; duned/src/skills_dialect.rs; Apps/DuneMac/Workspace/MacBotToolsSheet.swift; Apps/DuneMobile/Views/BotToolsSheet.swift",
        seam="skills.manage (list/search), profiles.describe (skills[]), profiles.configure",
    ),
    dict(
        id="work-mcp",
        area="Work surfaces",
        feature="MCP servers: on or off, per bot",
        owner="engine",
        status="NEEDS_DAEMON_WORK",
        work="duned becomes the MCP aggregator it already half-is: it passes mcpServers on session/new, so the per-bot toggle is its own record",
        evidence="duned/src/harness/mcp_host.rs; duned/src/harness/mod.rs (session/new mcpServers); Apps/DuneMac/Workspace/MacBotToolsSheet.swift",
        seam="profiles.describe (mcp_servers[]), profiles.configure",
    ),
    dict(
        id="work-library",
        area="Work surfaces",
        feature="Library: files a bot wrote, and files you sent it",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/workspace.rs; Sources/DuneKit/WorkspaceBrowser.swift; Apps/DuneMac/Workspace/MacWorkspaceSheet.swift; Apps/DuneMobile/Views/WorkspaceSheet.swift",
        seam="",
    ),
    dict(
        id="work-subagents",
        area="Work surfaces",
        feature="Subagents: /review, and the agents list",
        owner="engine",
        status="AT_RISK",
        work="the engine spawned and supervised subagents; v1 ACP has no session fork, so there is no way to ask for one",
        evidence="Sources/DuneUI/DuneCommandCatalogue.swift (review, agents); duned/src/relay.rs CLIENT_METHODS (agents.list, subagent.list)",
        seam="agents.list, subagent.list, the engine's delegate_task tool",
        mitigation="a harness-native task tool if its ACP surface ever exposes one (opencode has one internally); otherwise the feature is a second bot the owner addresses directly",
    ),
    dict(
        id="work-usage",
        area="Usage & context",
        feature="The context gauge: 540k/1M tokens, and /context's breakdown",
        owner="engine",
        status="AT_RISK",
        work="ACP reports no token usage; the number in the pill comes from the engine's session.usage",
        evidence="Sources/DuneUI/ComposerModelPill.swift; Sources/DuneUI/TokenCount.swift; Sources/DuneKit/TranscriptBuildMeter.swift",
        seam="session.usage",
        mitigation="show the model alone (the pill already does before the first turn) and count what duned can see — prompt bytes and turns — labelled as an estimate, never as a context window",
    ),
    # ------------------------------------------------------------------ Host capabilities
    dict(
        id="host-voice-stt",
        area="Host capabilities",
        feature="Voice dictation: speech to text, per request",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/voice.rs (transcribe, Groq whisper-large-v3); Apps/DuneMobile/Networking/VoiceService.swift; Apps/DuneMobile/Views/VoiceController.swift",
        seam="",
    ),
    dict(
        id="host-voice-loop",
        area="Host capabilities",
        feature="Hands-free mode: VAD, endpointing, barge-in, stop phrase, spoken replies",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneVoice/VoiceLoopController.swift; Sources/DuneVoice/VoiceVAD.swift; Sources/DuneVoice/VoiceLoopStatusBar.swift; Apps/DuneMac/Conversation/MacVoiceController.swift",
        seam="",
    ),
    dict(
        id="host-voice-tts",
        area="Host capabilities",
        feature="Read a reply aloud",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/voice.rs (synthesize, ElevenLabs); Apps/DuneMac/Support/SpeechReader.swift",
        seam="",
    ),
    dict(
        id="host-desktop",
        area="Host capabilities",
        feature="Bot computer: the shared live screen, with observe and take-over",
        owner="engine",
        status="NEEDS_HOST_CAPABILITY",
        work="the engine ran Xvfb + RFB behind display.*; duned must host the desktop and the viewer socket itself",
        evidence="duned/src/display.rs; duned/src/harness/mcp_host.rs; Sources/DuneUI/BotComputerPane.swift; Sources/DuneUI/BotComputerWebView.swift; Apps/DuneMac/LocalComputer/ComputerTakeover.swift",
        seam="display.status/start/stop/observe/lease.acquire/lease.release, /v1/display/ws (RFB)",
    ),
    dict(
        id="host-screenshot",
        area="Host capabilities",
        feature="A picture of the shared screen inside the chat and the bot's own view",
        owner="engine",
        status="NEEDS_HOST_CAPABILITY",
        work="display.thumbnail is the engine's; a harness agent also needs a computer_use/screenshot MCP tool to see anything at all",
        evidence="duned/src/display.rs (thumbnail); Apps/DuneMac/LocalComputer/ComputerObserver.swift; Sources/DuneKit/BotComputerViewer.swift",
        seam="display.thumbnail, the engine's computer_use tool",
    ),
    dict(
        id="host-local-computer",
        area="Host capabilities",
        feature="The owner's Mac offers itself as a machine bots may drive",
        owner="daemon",
        status="NEEDS_HOST_CAPABILITY",
        work="all six routes work; the bot reached them through an engine skill and a shell script, so they must become MCP tools",
        evidence="duned/src/local_computers.rs; Apps/DuneMac/LocalComputer/LocalComputerService.swift; Apps/DuneMac/LocalComputer/ComputerActions.swift; duned/src/skills.rs",
        seam="",
    ),
    dict(
        id="host-browser-fill",
        area="Host capabilities",
        feature="Sign-in fill: the bot asks, the extension types into the page",
        owner="daemon",
        status="NEEDS_HOST_CAPABILITY",
        work="the extension channel is daemon-owned and needs no credential; the *bot's* way in is a tool that does not exist yet",
        evidence="duned/src/browser.rs; browser-extension/; duned/src/main.rs (second listener, loopback only)",
        seam="",
    ),
    dict(
        id="host-shell-fs",
        area="Host capabilities",
        feature="Shell and file access for the agent on the host",
        owner="host",
        status="NEEDS_HARNESS_ADAPTER",
        work="the harness brings its own tools; duned's seven MCP tools overlap them, and only these are confined to the bot's workspace and bounded by the turn's token",
        evidence="duned/src/harness/mcp_host.rs (host_time, fs_list, fs_read, shell_exec, bot_state, ask_owner, use_secret); docs/HARNESS.md",
        seam="",
    ),
    dict(
        id="host-notify-local",
        area="Host capabilities",
        feature="A banner and a badge while the app is open",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneAppKit/ReplyNotifications.swift; Apps/DuneMac/Support/ReplyNotifier.swift; Apps/DuneMobile/App/ReplyNotifications.swift",
        seam="",
    ),
    dict(
        id="host-notify-push",
        area="Host capabilities",
        feature="A push banner when the app is closed (the Bark relay)",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the watcher polls each profile's engine state.db on a ~10 s timer; it must poll duned's own store",
        evidence="duned/src/push.rs; Sources/DuneUI/PushRelaySettings.swift; Apps/DuneMobile/Views/SettingsScreen.swift",
        seam="reads profiles/<bot>/state.db from the watcher",
    ),
    # ------------------------------------------------------------------ Multi-party
    dict(
        id="multi-rooms",
        area="Multi-party",
        feature="Group rooms: roster, log, send, rename, disband",
        owner="engine",
        status="AT_RISK",
        work="the engine hosted rooms and its driver chose which members answered; nothing in ACP orchestrates N agents",
        evidence="duned/src/rooms.rs; Sources/DuneUI/GroupChatViews.swift; Sources/DuneKit/Rooms.swift; Sources/DuneKit/CanonicalBotChat.swift",
        seam="groups.create/list/log/send/rename/disband",
        mitigation="duned becomes the room orchestrator: fan one send out to N harness turns in parallel and interleave the logs — a real build, and the only way to keep rooms",
    ),
    dict(
        id="multi-bot-to-bot",
        area="Multi-party",
        feature="One bot messages another, in the conversation the owner sees",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="delivery opens the engine socket, resumes the pointer and submits a prompt; it must run a harness turn instead",
        evidence="duned/src/bot_message.rs; duned/src/transfers.rs; Sources/DuneKit/BotAsk.swift",
        seam="session.resume, session.create, prompt.submit over engine_ws",
    ),
    dict(
        id="multi-transfers",
        area="Multi-party",
        feature="The bot-to-bot transfer log",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/transfers.rs; Sources/DuneKit/BotActivityTracker.swift",
        seam="",
    ),
    dict(
        id="multi-pet-ask",
        area="Multi-party",
        feature="The desktop pet's fast ask, in its own bounded session",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the route works but answers by submitting an engine prompt; it needs a short-lived harness session per ask",
        evidence="duned/src/bot_message.rs (post_ask, pet session rotation); Sources/DuneKit/PetChat.swift; Apps/DuneMac/Pets/PetBalloonView.swift",
        seam="prompt.submit in a bounded side session",
    ),
    # ------------------------------------------------------------------ Lifecycle
    dict(
        id="life-update-app",
        area="Lifecycle & diagnostics",
        feature="The app notices a newer build and offers it",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/update.rs; Sources/DuneAppKit/Updates/UpdateChecker.swift; Sources/DuneUI/HostUpdateRow.swift; Apps/DuneMobile/Views/UpdatePrompt.swift",
        seam="",
    ),
    dict(
        id="life-update-host",
        area="Lifecycle & diagnostics",
        feature="duned updates itself, checksum-verified, with a rollback",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/update.rs; Apps/DuneMac/Views/AboutSettingsTab.swift; Apps/DuneMac/Support/UpdateReminder.swift",
        seam="",
    ),
    dict(
        id="life-backup",
        area="Lifecycle & diagnostics",
        feature="Backup: export, zip, import prompt, restore, import",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the document is daemon-owned except routines, which it reads through cron.manage; that source goes away",
        evidence="duned/src/backup.rs; duned/src/parity_gaps.rs (backup_zip, import-prompt, read_zip); Sources/DuneKit/BotImport.swift",
        seam="cron.manage (to list a bot's routines for the export)",
    ),
    dict(
        id="life-settings",
        area="Lifecycle & diagnostics",
        feature="Settings: appearance, caching, notifications, computer, integrations, about",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Apps/DuneMac/Views/MacSettingsView.swift; Apps/DuneMobile/Views/SettingsScreen.swift; Apps/DuneMac/Views/CachingSettingsTab.swift; Apps/DuneMac/Views/NotificationsSettingsTab.swift",
        seam="",
    ),
    dict(
        id="life-shortcuts",
        area="Lifecycle & diagnostics",
        feature="Keyboard shortcuts: one table, re-recordable, plus the ⌘K palette",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneKit/ShortcutRegistry.swift; Apps/DuneMac/Shortcuts/ShortcutCenter.swift; Apps/DuneMac/Palette/CommandPaletteView.swift; Apps/DuneMac/Views/ShortcutsSettingsTab.swift",
        seam="",
    ),
    dict(
        id="life-themes",
        area="Lifecycle & diagnostics",
        feature="Palettes: Midnight, Parchment and the rest",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Sources/DuneUI/Theme.swift; Sources/DuneUI/ThemePicker.swift; Apps/DuneMac/Views/AppearanceSettingsTab.swift",
        seam="",
    ),
    dict(
        id="life-pets",
        area="Lifecycle & diagnostics",
        feature="Desktop pets: the bot on your wallpaper, with a balloon and a badge",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Apps/DuneMac/Pets/DesktopPetController.swift; Apps/DuneMac/Pets/DesktopPetPanel.swift; Apps/DuneMac/Pets/PetSettings.swift; docs/PETS.md",
        seam="",
    ),
    dict(
        id="life-live-activity",
        area="Lifecycle & diagnostics",
        feature="Live Activity and the Dynamic Island, one card per turn",
        owner="app",
        status="NEEDS_DAEMON_WORK",
        work="the card is fed by turn events (start, tool, stream, done); those must come from duned's own turn pipeline",
        evidence="Apps/DuneLiveActivity/DuneTurnLiveActivity.swift; Apps/DuneMobile/Views/LiveActivityCoordinator.swift; Sources/DuneKit/BotAvatarActivity.swift",
        seam="",
    ),
    dict(
        id="life-client-logs",
        area="Lifecycle & diagnostics",
        feature="A device's log, saved on the host",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/client_logs.rs; Sources/DuneUI/ClientLogView.swift; Sources/DuneKit/ClientLogUpload.swift",
        seam="",
    ),
    dict(
        id="life-health",
        area="Lifecycle & diagnostics",
        feature="Health, version and the About row",
        owner="daemon",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/routes.rs (health); Apps/DuneMac/Views/AboutSettingsTab.swift; Sources/DuneKit/LaunchReadiness.swift",
        seam="",
    ),
    dict(
        id="life-integrations",
        area="Lifecycle & diagnostics",
        feature="Integrations: connect a Google account through Composio and run its tools",
        owner="daemon",
        status="NEEDS_HOST_CAPABILITY",
        work="the connect/run routes are daemon-owned REST; a bot reaching a tool needs an MCP tool that calls /v1/integrations/run",
        evidence="duned/src/integrations.rs; Apps/DuneMac/Views/IntegrationsTab.swift; Apps/DuneMobile/Views/IntegrationsScreen.swift; Sources/DuneKit/Integrations.swift",
        seam="",
    ),
    dict(
        id="life-workspace",
        area="Lifecycle & diagnostics",
        feature="The Mac's three-pane window: sidebar, conversation, bot panel",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="Apps/DuneMac/Workspace/WorkspaceRoot.swift; Apps/DuneMac/Workspace/WorkspaceStore.swift; Apps/DuneMac/Workspace/MacBotPanel.swift; Apps/DuneMac/DuneMacApp.swift",
        seam="",
    ),
    # ------------------------------------------------------------------ Web app
    dict(
        id="web-signin",
        area="Web app",
        feature="Sign in from a browser: pairing code, a ?code= link, a paired device, or the host token",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (login_page, login, claim, verify_device); duned/src/pairing.rs (the same store POST /v1/pair/claim redeems); duned/src/local_token.rs",
        seam="",
    ),
    dict(
        id="web-bots",
        area="Web app",
        feature="The roster, and one conversation page per bot",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (bots, roster, nav, bot_list, conversation); duned/src/web/store.rs (Transcript::preview, unread); duned/src/harness/binding.rs (bound_bots)",
    ),
    dict(
        id="web-chat",
        area="Web app",
        feature="Send from the page and watch the reply stream in",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (send, events — SSE, whole turn replayed from n=1); duned/src/web/turn.rs (run: one harness turn per bot, owner hub attached); duned/src/web/assets.rs (the EventSource script)",
        seam="",
    ),
    dict(
        id="web-approvals",
        area="Web app",
        feature="An approval or owner question as a real form the turn waits on",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (approval_form, approval_answer); duned/src/web/turn.rs (Approvals as the turn's Approver, answer_text); duned/src/harness/owner.rs (one OwnerHub, one timeout)",
        seam="",
    ),
    dict(
        id="web-cards",
        area="Web app",
        feature="Secure entry from the browser: credential and clarify cards",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (cards_page, card_markup, card_answer, card_cancel, field_is_masked); duned/src/credentials.rs; duned/src/secrets.rs",
        seam="",
    ),
    dict(
        id="web-attachments",
        area="Web app",
        feature="Upload, list and download a bot's files from the browser (25 MB)",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (attachments_page, upload_attachment, download_attachment); duned/src/web/store.rs (Shelf, safe_name)",
        seam="",
    ),
    dict(
        id="web-paging",
        area="Web app",
        feature="Older pages of a long conversation in the browser",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (conversation, `?before=`); duned/src/web/store.rs (page, Page — dense seq, backwards walk)",
        seam="",
    ),
    dict(
        id="web-voice",
        area="Web app",
        feature="Dictation, hands-free mode and read-aloud in the browser",
        owner="app",
        status="NEEDS_APP_WORK",
        work="duned's voice routes are ready (POST /v1/voice/transcribe, /v1/voice/synthesize); the page has no recorder, no VAD loop, no barge-in and no read-aloud, so a browser user types or nothing",
        evidence="duned/src/voice.rs (transcribe, synthesize); duned/src/main.rs (the two routes); duned/src/web/assets.rs (no MediaRecorder, no Audio, no speech API); Sources/DuneVoice/VoiceLoopController.swift",
        seam="",
    ),
    dict(
        id="web-computer",
        area="Web app",
        feature="The bot's computer: live screen, observe and take-over, in the browser",
        owner="app",
        status="NEEDS_APP_WORK",
        work="the display routes and the RFB socket exist on the daemon (/v1/display/status, /start, /stop, /thumbnail, /v1/display/ws); the web app draws no viewer and has no observe/take-over switch",
        evidence="duned/src/display.rs (status, start, stop, thumbnail, /v1/display/ws); duned/src/main.rs (the routes); duned/src/web/mod.rs (no display route); Sources/DuneUI/BotComputerPane.swift",
        seam="",
    ),
    dict(
        id="web-push",
        area="Web app",
        feature="A notification while the tab is closed",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="the roster has an unread dot, a count and a tab-title count, refreshed from GET /app/unread when the tab returns; a closed tab still learns nothing, because the daemon sends no Web Push subscription",
        evidence="duned/src/push.rs (spawn_watcher, state.db); duned/src/web/mod.rs (unread, unread_json — the pull, not a push); duned/src/store.rs (harness_unread)",
    ),
    dict(
        id="web-routines",
        area="Web app",
        feature="Routines: see, pause, resume and edit a bot's scheduled prompts",
        owner="daemon",
        status="NEEDS_DAEMON_WORK",
        work="no routine store of duned's own exists yet (rows `work-routines`); the web app has no routines surface at all, so a browser user cannot see or edit a schedule",
        evidence="duned/src/routines.rs (cron.manage passthrough); duned/src/web/mod.rs (no routines page); Sources/DuneUI/BotRoutinesSheet.swift",
        seam="",
    ),
    dict(
        id="web-vault",
        area="Web app",
        feature="The Vault pane in the browser: list, rename, replace, delete",
        owner="app",
        status="NEEDS_APP_WORK",
        work="GET/PATCH/DELETE /v1/vault exist and never return a value; the page has no vault surface, so a secret can be answered in a card but never looked at",
        evidence="duned/src/vault.rs (list, edit_item, delete_item); duned/src/main.rs (the routes); duned/src/web/mod.rs (no vault page); Apps/DuneMac/Credentials/VaultPane.swift",
        seam="",
    ),
    dict(
        id="web-pets",
        area="Web app",
        feature="The desktop pet on the browser's own wallpaper",
        owner="app",
        status="NEEDS_APP_WORK",
        work="a pet is a macOS panel and an iOS widget; the page has no pet, no balloon and no badge — the bot list's live marker is the only activity a browser sees",
        evidence="Apps/DuneMac/Pets/DesktopPetController.swift; duned/src/web/mod.rs (bot_list `live` only); docs/PETS.md",
        seam="",
    ),
    dict(
        id="web-live-activity",
        area="Web app",
        feature="A turn on the lock screen and in the Dynamic Island",
        owner="app",
        status="NEEDS_APP_WORK",
        work="a browser tab has no Live Activity and no Dynamic Island; the tab title carries the unread count and the roster carries the dot, which is the nearest a page can come",
        evidence="Apps/DuneLiveActivity/DuneTurnLiveActivity.swift; Apps/DuneMobile/Views/LiveActivityCoordinator.swift; duned/src/web/assets.rs (document.title on focus, no OS surface)",
    ),
    dict(
        id="web-shortcuts",
        area="Web app",
        feature="The keyboard a browser allows: send, newline, stop, focus search",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/assets.rs (keydown: Enter, Shift+Enter, Cmd/Ctrl+Enter, Escape, slash); Sources/DuneMac/Palette/CommandPaletteView.swift",
    ),
    dict(
        id="web-thumbnails",
        area="Web app",
        feature="Pictures drawn inline in the transcript",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (message_markup: an img per image attachment); duned/src/web/store.rs (Shelf); Sources/DuneUI/AttachmentPictureThumbnail.swift",
    ),
    dict(
        id="web-shell",
        area="Web app",
        feature="The two-pane shell: a sidebar and a conversation pane, collapsing to one",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (nav, shell, face, roster); duned/assets/web/app.css (the --sidebar/--head/--measure tokens); Apps/DuneMac/Sidebar/BotSidebarView.swift; Apps/DuneMac/Conversation/ConversationPane.swift",
    ),
    dict(
        id="web-bot-admin",
        area="Web app",
        feature="Create, edit and delete a bot from the browser",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (bot_list_page, create_bot, edit_bot_page, edit_bot, delete_bot); duned/src/bot_admin.rs (create, edit, delete — the API's own implementation); Apps/DuneMac/Sidebar/BotRowMenu.swift",
    ),
    dict(
        id="web-conversation-controls",
        area="Web app",
        feature="Title, reset, archive, compress context, stop a turn",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (set_title, reset_conversation, compact_conversation, cancel_turn, archive_page); duned/src/web/store.rs (archive, compact, Meta); duned/src/web/turn.rs (Turn::cancel — the harness CancelFlag); Apps/DuneMac/Conversation/ConversationHeader.swift",
    ),
    dict(
        id="web-tools",
        area="Web app",
        feature="Tool cards and the folded reasoning row in the transcript",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (message_markup: tool, reasoning, system rows); duned/src/web/turn.rs (Segment, record_segments); Sources/DuneUI/ToolCard.swift",
    ),
    dict(
        id="web-search",
        area="Web app",
        feature="Search bot names and what they have said",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (search_page); Apps/DuneMac/Sidebar/SidebarBotList.swift",
    ),
    dict(
        id="web-settings",
        area="Web app",
        feature="Settings: providers, connection, appearance, notifications, sign out",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (settings_page); Apps/DuneMac/Settings/SettingsView.swift",
    ),
    dict(
        id="web-unread",
        area="Web app",
        feature="Unread counts on the roster and in the tab title",
        owner="app",
        status="WORKS_AS_IS",
        work="none",
        evidence="duned/src/web/mod.rs (unread_json, roster); duned/src/web/store.rs (Meta::last_read, unread); Sources/DuneUI/UnreadBadge.swift",
    ),
]


# ---------------------------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------------------------


def ordered() -> list[dict]:
    """Area order as declared, then id — so both files are byte-stable."""
    rank = {name: index for index, (name, _) in enumerate(AREAS)}
    return sorted(FEATURES, key=lambda f: (rank[f["area"]], f["id"]))


def validate() -> list[str]:
    problems: list[str] = []
    seen: set[str] = set()
    area_names = {name for name, _ in AREAS}
    for f in FEATURES:
        fid = f.get("id", "<no id>")
        if fid in seen:
            problems.append(f"duplicate id {fid}")
        seen.add(fid)
        if f.get("area") not in area_names:
            problems.append(f"{fid}: unknown area {f.get('area')!r}")
        if f.get("status") not in STATUSES:
            problems.append(f"{fid}: unknown status {f.get('status')!r}")
        if f.get("owner") not in OWNERS:
            problems.append(f"{fid}: unknown owner {f.get('owner')!r}")
        if not f.get("work", "").strip():
            problems.append(f"{fid}: empty work")
        if not f.get("evidence", "").strip():
            problems.append(f"{fid}: empty evidence")
        if f.get("status") == "AT_RISK" and not f.get("mitigation", "").strip():
            problems.append(f"{fid}: AT_RISK without a mitigation")
        if f.get("status") != "AT_RISK" and f.get("mitigation", "").strip():
            problems.append(f"{fid}: mitigation on a row that is not AT_RISK")
    return problems


def json_document() -> str:
    counts = {s: 0 for s in STATUSES}
    for f in ordered():
        counts[f["status"]] += 1
    doc = {
        "version": 1,
        "kind": "dune-parity-map",
        "generated_by": "Tools/parity/build_parity.py",
        "generated_from": "the FEATURES list in that file — edit the list, not this document",
        "statuses": list(STATUSES),
        "status_meaning": STATUS_MEANING,
        "owners": list(OWNERS),
        "owner_meaning": OWNER_MEANING,
        "areas": [{"name": name, "summary": summary} for name, summary in AREAS],
        "counts": counts,
        "total": len(FEATURES),
        "features": [
            {
                "id": f["id"],
                "area": f["area"],
                "feature": f["feature"],
                "owner": f["owner"],
                "status": f["status"],
                "work": f["work"],
                "evidence": [part.strip() for part in f["evidence"].split(";") if part.strip()],
                "seam": f.get("seam", ""),
                "mitigation": f.get("mitigation", ""),
            }
            for f in ordered()
        ],
    }
    return json.dumps(doc, indent=2, ensure_ascii=False) + "\n"


def cell(text: str) -> str:
    """One markdown table cell: no pipes, no newlines."""
    return text.replace("|", "\\|").replace("\n", " ").strip()


def markdown_document() -> str:
    counts = {s: 0 for s in STATUSES}
    for f in ordered():
        counts[f["status"]] += 1

    out: list[str] = []
    out.append("# Feature parity: today's apps + agent engine → these apps + a harness")
    out.append("")
    out.append(
        "Every user-facing feature the Dunebot apps have today, who owns it now, and what it takes to keep it "
        "once `duned` runs a coding-agent harness (ACP) instead of the agent engine it runs today."
    )
    out.append("")
    out.append("**This file is generated.** The list lives in `Tools/parity/build_parity.py`; `docs/parity.json` is the "
               "same records. `python3 Tools/parity/build_parity.py` rewrites both, and `Tests/test_parity_doc.py` fails "
               "if they disagree with each other or with the generator.")
    out.append("")
    out.append("## How to read it")
    out.append("")
    out.append("| Owner today | What that means |")
    out.append("|---|---|")
    for owner in OWNERS:
        out.append(f"| `{owner}` | {cell(OWNER_MEANING[owner])} |")
    out.append("")
    out.append("| Status | What that means |")
    out.append("|---|---|")
    for status in STATUSES:
        out.append(f"| `{status}` | {cell(STATUS_MEANING[status])} |")
    out.append("")
    out.append("Where the owner is `engine`, the **Seam** column names the JSON-RPC method or route the feature rides "
               "today — that is the thing that has to be re-implemented or re-pointed. The relay's allow-list is "
               "`CLIENT_METHODS` in `duned/src/relay.rs`; the harness's own capabilities are the `Capabilities` structs "
               "in `duned/src/harness/drivers.rs`.")
    out.append("")
    out.append("## Totals")
    out.append("")
    out.append(f"**{len(FEATURES)} features.** " + " · ".join(f"`{s}` {counts[s]}" for s in STATUSES if counts[s]))
    out.append("")
    out.append("| Status | Count |")
    out.append("|---|---|")
    for status in STATUSES:
        out.append(f"| `{status}` | {counts[status]} |")
    out.append("")
    empty = [s for s in STATUSES if not counts[s]]
    if empty:
        out.append(
            "`" + "`, `".join(empty) + "` has no rows: nothing on this list is being dropped."
            if empty == ["DROP"]
            else "No feature carries `" + "`, `".join(empty) + "` today."
        )
        out.append("")

    for name, summary in AREAS:
        rows = [f for f in ordered() if f["area"] == name]
        if not rows:
            continue
        out.append(f"## {name}")
        out.append("")
        out.append(summary)
        out.append("")
        out.append("| ID | Feature | Owner today | Status | Work required | File evidence |")
        out.append("|---|---|---|---|---|---|")
        for f in rows:
            work = f["work"]
            if f.get("mitigation"):
                work = f"{work} **Mitigation:** {f['mitigation']}"
            out.append(
                "| `{id}` | {feature} | `{owner}` | `{status}` | {work} | {evidence} |".format(
                    id=f["id"],
                    feature=cell(f["feature"]),
                    owner=f["owner"],
                    status=f["status"],
                    work=cell(work),
                    evidence=cell(f["evidence"]),
                )
            )
        out.append("")

    # The seam appendix: every engine-owned feature, its method, and nothing else.
    engine_rows = [f for f in ordered() if f["owner"] == "engine"]
    out.append("## Appendix: the engine seam, in one list")
    out.append("")
    out.append(
        f"{len(engine_rows)} features are engine-owned today. Each rides a JSON-RPC method (or an engine→app server "
        "request) that must be re-implemented in duned, mapped onto ACP, or retired — this is the worklist a harness "
        "adapter is measured against."
    )
    out.append("")
    out.append("| Feature | Status | Seam |")
    out.append("|---|---|---|")
    for f in engine_rows:
        out.append(f"| `{f['id']}` | `{f['status']}` | {cell(f.get('seam') or '—')} |")
    out.append("")

    at_risk = [f for f in ordered() if f["status"] == "AT_RISK"]
    out.append("## Appendix: everything at risk, with the only way it survives")
    out.append("")
    out.append(
        f"{len(at_risk)} features cannot be provided by ACP v1 as it stands. Each names the mitigation that would keep "
        "it — or the sentence to tell the owner if it goes."
    )
    out.append("")
    for f in at_risk:
        out.append(f"### `{f['id']}` — {f['feature']}")
        out.append("")
        out.append(f"- **Why:** {f['work']}")
        out.append(f"- **Seam:** {f.get('seam') or '—'}")
        out.append(f"- **Mitigation:** {f['mitigation']}")
        out.append(f"- **Evidence:** {f['evidence']}")
        out.append("")

    return "\n".join(out).rstrip() + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail if the committed files are stale")
    args = parser.parse_args(argv)

    problems = validate()
    if problems:
        for problem in problems:
            print(f"parity: {problem}", file=sys.stderr)
        return 2

    md = markdown_document()
    js = json_document()

    if args.check:
        stale = []
        for path, want in ((MD_PATH, md), (JSON_PATH, js)):
            have = path.read_text(encoding="utf-8") if path.exists() else ""
            if have != want:
                stale.append(str(path.relative_to(ROOT)))
        if stale:
            print("parity: stale — " + ", ".join(stale), file=sys.stderr)
            return 1
        print(f"parity: {len(FEATURES)} features, both files current")
        return 0

    MD_PATH.parent.mkdir(parents=True, exist_ok=True)
    MD_PATH.write_text(md, encoding="utf-8")
    JSON_PATH.write_text(js, encoding="utf-8")
    counts = {s: 0 for s in STATUSES}
    for f in FEATURES:
        counts[f["status"]] += 1
    print(f"parity: wrote {MD_PATH.relative_to(ROOT)} and {JSON_PATH.relative_to(ROOT)}")
    print(f"parity: {len(FEATURES)} features — " + " · ".join(f"{s} {counts[s]}" for s in STATUSES if counts[s]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
