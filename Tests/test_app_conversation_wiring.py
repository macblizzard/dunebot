"""The apps' conversation verbs, pointed at the host.

`duned` grew the verbs the apps used to take from an engine: reset, rename, hide, archive, the
archive list, compaction, steering and a bot's instructions (`duned/src/conversation.rs`,
`duned/src/instructions.rs`, `docs/CONVERSATIONS.md`). This file is the app-side contract for that
work, read out of the sources because Swift does not build on this box:

* every one of those capabilities has its **route** in `HostRoute` and its **call** in the HTTP
  client, and the call goes through the credential layer;
* a host refusal reaches the UI as the host's own sentence — the steer `501` in particular;
* the shells draw the controls instead of hiding them, and the two reset verbs re-read the
  conversation so an empty pane arrives without a manual refresh;
* the instructions panel reads and writes the persona and the named documents;
* `docs/APP_ROUTING.md` and `docs/WEB-APP.md` agree with the table.

A capability wired in one place and not another is a red test, not a silent divergence.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

TABLE = ROOT / "Sources" / "DuneKit" / "HostRoute.swift"
CLIENT = ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
SHARED = ROOT / "Sources" / "DuneUI" / "ConversationAdmin.swift"
MAC_BAR = ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift"
MAC_PANEL = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotPanel.swift"
MAC_TOOLS = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotToolsSheet.swift"
MAC_HEADER = ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift"
MAC_STORE = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift"
PHONE_CHAT = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
PHONE_DRAWER = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift"
PHONE_TOOLS = ROOT / "Apps" / "DuneMobile" / "Views" / "BotToolsSheet.swift"
DOC = ROOT / "docs" / "APP_ROUTING.md"
WEB_DOC = ROOT / "docs" / "WEB-APP.md"
CONVERSATIONS_DOC = ROOT / "docs" / "CONVERSATIONS.md"

TABLE_SRC = TABLE.read_text(encoding="utf-8")
CLIENT_SRC = CLIENT.read_text(encoding="utf-8")
MODEL_SRC = MODEL.read_text(encoding="utf-8")
DOC_SRC = DOC.read_text(encoding="utf-8")
WEB_SRC = WEB_DOC.read_text(encoding="utf-8")

#: Capability → the daemon route it must name. The daemon's own spelling is `{profile}`; the table
#: spells the bot `{bot}`, and `Tests/test_engine_routes.py` normalises between them.
ROUTES = {
    "sessionCreate": "POST /v1/bots/{bot}/conversation/reset",
    "sessionArchive": "POST /v1/bots/{bot}/conversation/archive",
    "sessionTitle": "PATCH /v1/bots/{bot}/conversation",
    "sessionHidden": "PATCH /v1/bots/{bot}/conversation",
    "sessionCompress": "POST /v1/bots/{bot}/conversation/compress",
    "sessionSteer": "POST /v1/bots/{bot}/messages/{turn}/steer",
    "skillsManage": "GET|PUT /v1/bots/{bot}/instructions",
}

#: The client call each verb must have, by the name the shells use.
CALLS = {
    "resetConversation": "public func resetConversation(bot: String) async throws -> HostConversationReset",
    "archiveConversation": "public func archiveConversation(bot: String) async throws -> HostConversationReset",
    "listArchived": "public func listArchived(bot: String) async throws -> [HostArchivedConversation]",
    "setConversationTitle": "public func setConversationTitle(bot: String, title: String?) async throws -> HostConversation",
    "setHidden": "public func setHidden(bot: String, hidden: Bool) async throws -> HostConversation",
    "compressConversation": "public func compressConversation(bot: String) async throws -> HostCompression",
    "steer": "public func steer(bot: String, turnID: String, text: String) async throws -> HostSteerAck",
    "getInstructions": "public func getInstructions(bot: String) async throws -> HostInstructions",
    "putInstructions": "public func putInstructions(bot: String, name: String?, text: String) async throws",
}

#: The URL builder each call is built on, so a route string is not spelled in two files.
URLS = {
    "conversationResetURL": 'tail: ["conversation", "reset"]',
    "conversationArchiveURL": 'tail: ["conversation", "archive"]',
    "conversationArchivedURL": 'tail: ["conversation", "archived"]',
    "conversationCompressURL": 'tail: ["conversation", "compress"]',
    "steerURL": 'tail: ["messages", turn, "steer"]',
    "instructionsURL": 'tail: ["instructions"]',
    "instructionURL": 'tail: ["instructions", name]',
}


def strip_comments(source: str) -> str:
    """Source without comments — every check here counts *code*."""
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


def body(source: str, anchor: str, end: str = "\n    }") -> str:
    """The text between two anchors, or "" when the anchor is gone (a removed guard fails by name)."""
    if anchor not in source:
        return ""
    tail = source.split(anchor, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class MacConversationDrafts(unittest.TestCase):
    def test_only_selection_restores_the_draft(self) -> None:
        # A previous open can finish after the user has selected a different bot.
        model = MODEL.read_text(encoding="utf-8")
        selection = model.split("var selectedBotID:", 1)[1].split("@Published", 1)[0]
        self.assertIn("draft = storedDraft(for: selectedBotID)", selection)
        store = MAC_STORE.read_text(encoding="utf-8")
        self.assertNotRegex(store, r"model\.draft\s*=\s*(?:self\.)?model\.storedDraft\(")


class EveryConversationVerbHasItsHostRoute(unittest.TestCase):
    def test_each_verb_names_the_daemons_route(self) -> None:
        table = strip_comments(TABLE_SRC)
        shared = {"sessionTitle", "sessionHidden"}
        for case, route in ROUTES.items():
            with self.subTest(case=case):
                if case in shared:
                    # The two fields that share one route are declared as one arm, which is the
                    # point: a title and a hidden flag are fields of the conversation, not two
                    # resources.
                    self.assertIn(
                        'case .sessionTitle, .sessionHidden: return "PATCH /v1/bots/{bot}/conversation"',
                        table)
                else:
                    self.assertIn(f'case .{case}: return "{route}"', table,
                                  f"`{case}` does not name {route}")

    def test_none_is_left_unsupported_on_an_engine_free_host(self) -> None:
        table = strip_comments(TABLE_SRC)
        # `hostRoute` has one `nil`, and it is a conversation close: every other capability —
        # including every conversation verb — answers a daemon path.
        routes = body(table, "var hostRoute: String? {", "\n    }")
        self.assertIn("case .sessionClose: return nil", routes)
        self.assertEqual(routes.count("return nil"), 1,
                         "a capability drifted into 'no route' without saying why")
        self.assertIn("case .sessionTitle, .sessionHidden:", routes,
                      "a title and a hidden flag are one arm of one resource")
        for case in ROUTES:
            if case in ("sessionTitle", "sessionHidden"):
                continue
            with self.subTest(case=case):
                self.assertIn(f"case .{case}:", routes,
                              f"`{case}` is not in the route table")

    def test_no_shell_reasons_about_a_second_support_state(self) -> None:
        # The old `Support` enum had `host`/`unsupportedOnEngineFreeHost`; it is gone, and `path()`
        # has `host`/`unavailable` only. A shell that still names the engine state is stale.
        offenders = []
        for path in list((ROOT / "Sources").rglob("*.swift")) + list((ROOT / "Apps").rglob("*.swift")):
            if path.name == "HostRoute.swift":
                continue
            if "unsupportedOnEngineFreeHost" in strip_comments(path.read_text(encoding="utf-8")):
                offenders.append(path.name)
        self.assertEqual(offenders, [],
                         "a shell still reasons about the state no capability uses")


class TheClientSpeaksEveryVerb(unittest.TestCase):
    def test_each_call_exists_with_the_name_the_shells_use(self) -> None:
        for name, declaration in CALLS.items():
            with self.subTest(call=name):
                self.assertIn(declaration, CLIENT_SRC, f"`{name}` is not declared")

    def test_each_call_is_built_on_its_route(self) -> None:
        for name, fragment in URLS.items():
            with self.subTest(url=name):
                self.assertIn(fragment, CLIENT_SRC)
                self.assertIn(f"Self.{name}(", CLIENT_SRC, f"`{name}` is never used")

    def test_every_call_goes_through_the_credential_layer(self) -> None:
        """One door out of the client, and it is `perform(_:via:)` — the credential's."""
        for name in ("resetConversation", "archiveConversation", "listArchived",
                     "setConversationTitle", "setHidden", "compressConversation", "steer",
                     "getInstructions", "putInstructions"):
            with self.subTest(call=name):
                entry = body(CLIENT_SRC, f"public func {name}(bot: String", "\n    }")
                self.assertTrue(entry, f"`{name}` is gone")
                # Two of the calls share `patchConversation`, which is the same helper with the
                # title/hidden body; everything else calls `answer` directly.
                self.assertTrue("answer(" in entry or "patchConversation(" in entry,
                                f"`{name}` does not use the one authenticated request helper")
        patch = body(CLIENT_SRC, "private func patchConversation(bot: String", "\n    }")
        self.assertIn("answer(.patch", patch)
        helper = body(CLIENT_SRC, "private func answer(_ method: HTTPVerb", "\n    }")
        self.assertIn("perform(request, via: endpoint)", helper,
                      "the helper bypasses HostCredential")
        # And no route in this client writes a bearer by hand: the one mention of an
        # `Authorization` header is the comment saying so.
        self.assertNotIn("Authorization", strip_comments(CLIENT_SRC))

    def test_a_refusal_is_the_hosts_sentence(self) -> None:
        helper = body(CLIENT_SRC, "private func answer(_ method: HTTPVerb", "\n    }")
        self.assertIn("throw BotEventsError.hostRefused(status: http.statusCode", helper)
        self.assertIn("Self.detail(from: data)", helper)
        # `hostRefused.message` is the route's detail, verbatim — that is what makes the steer 501
        # read as a sentence rather than as "the host refused the request (501)".
        sentence = body(CLIENT_SRC, "case .hostRefused(let status, let detail):", "case .")
        self.assertIn("if !sentence.isEmpty { return sentence }", sentence)

    def test_the_steer_route_is_addressed_by_turn(self) -> None:
        steer = body(CLIENT_SRC, "public func steer(bot: String, turnID: String", "\n    }")
        self.assertIn("turnID: turnID", steer)
        self.assertIn('body: ["text": body]', steer)
        self.assertIn("throw BotEventsError.noTurn", body(CLIENT_SRC, "public static func steerURL"))


class ResetShowsTheEmptyConversationWithoutARefresh(unittest.TestCase):
    """The pane is emptied by the host's own read, not by a local clear and not by a poll."""

    def test_the_host_reset_is_followed_by_the_ordinary_open(self) -> None:
        start = body(MODEL_SRC, "private func startHostConversation(_ bot: BotID", "\n    }")
        self.assertTrue(start, "`startHostConversation` is gone")
        self.assertIn("try await events.resetConversation(bot: bot)", start)
        # The device's copy goes first, so the read cannot keep its rows as "pending"…
        self.assertIn("resetEndlessSession(for: bot)", start)
        # …and then the one read a turn ending uses (`GET /v1/bots/{bot}/messages`).
        self.assertIn("_ = await openHarnessConversation(bot)", start)
        # The sidebar preview and the unread badge come from the same sweep.
        self.assertIn("await loadBotPreviews(force: true)", start)
        self.assertIn("await loadArchivedConversations()", start)

    def test_nothing_polls(self) -> None:
        for name in ("private func startHostConversation(_ bot: BotID",
                     "public func archiveConversation() async {",
                     "private func compressHostConversation(_ bot: BotID"):
            entry = body(MODEL_SRC, name, "\n    }")
            with self.subTest(entry=name):
                self.assertNotIn("Task.sleep", entry)
                self.assertNotIn("Timer", entry)
                self.assertNotIn("while ", entry)

    def test_both_reset_verbs_take_the_host_path(self) -> None:
        # `/new` and `/reset` are one body: "another session" *is* the conversation reset, and the
        # daemon's reset route is the only path there is.
        new = body(MODEL_SRC, "public func newSession(model: String? = nil, provider: String? = nil) async {")
        self.assertIn("await startHostConversation(bot", new)
        self.assertNotIn("selectedSessionID =", new, "a reset does not mint a session id locally")
        reset = body(MODEL_SRC, "public func resetConversation() async {")
        self.assertIn("await startHostConversation(bot", reset)
        self.assertEqual(new.count("startHostConversation("), 1)
        self.assertEqual(reset.count("startHostConversation("), 1)

    def test_the_phone_reset_calls_the_model_instead_of_clearing_its_own_state(self) -> None:
        phone = body(PHONE_CHAT.read_text(encoding="utf-8"),
                     "private func resetConversation(presenting presented: RouteIdentity? = nil) async {", "\n    }")
        self.assertIn("case .host = model.path(for: .sessionCreate, bot: bot.id)", phone)
        self.assertIn("await model.resetConversation()", phone)
        # The pane follows the id the host landed on rather than minting a local one.
        self.assertIn("sessionID = model.selectedSessionID", phone)


class ASecondSendSteersAndItsAnswerIsShown(unittest.TestCase):
    def test_edits_during_turn_lookup_survive_both_send_paths(self) -> None:
        send = body(MODEL_SRC, "public func send() async {", "\n    }")
        lookup = send.index("let turn = await liveHostTurn(for: bot)")
        self.assertIn("let originalDraft = draft", send[:lookup])
        decision = send[lookup:send.index("if let turn {", lookup)]
        guard = decision.index("guard draft == originalDraft, pendingAttachments.isEmpty, replyTarget == nil else {")
        self.assertIn("lastSendError =", decision[guard:])
        self.assertIn("return", decision[guard:])

    def test_navigation_during_turn_lookup_stops_both_send_paths(self) -> None:
        send = body(MODEL_SRC, "public func send() async {", "\n    }")
        lookup = send.index("let turn = await liveHostTurn(for: bot)")
        self.assertIn("let epoch = navigationEpoch", send[:lookup])
        # Check ownership even when the lookup returns nil and send would fall through.
        guard = send.index("guard navigationOwns(epoch, bot: bot) else { return }", lookup)
        self.assertLess(guard, send.index("if let turn {", lookup))
        self.assertLess(guard, send.index('draft = ""'))
        self.assertLess(guard, send.index("let attachedNames"))

    def test_text_only_steering_cannot_strip_reply_context(self) -> None:
        send = body(MODEL_SRC, "public func send() async {", "\n    }")
        fast, submit = send.split("let outgoingReply = replyTarget", 1)
        self.assertIn("replyTarget == nil", fast.split("let turn = await liveHostTurn", 1)[0])
        self.assertIn("pendingAttachments.isEmpty, replyTarget == nil else {", fast)
        retry = submit.split("if Self.isTurnAlreadyRunning(error)", 1)[1]
        self.assertIn("outgoing == text", retry.split("await steer(", 1)[0])

    def test_a_send_into_a_running_turn_goes_in_as_a_correction(self) -> None:
        send = body(MODEL_SRC, "public func send() async {", "\n    }")
        self.assertIn("let turn = await liveHostTurn(for: bot)", send)
        # No choice bar: the send path calls the route itself on every driver, and the host's
        # answer — steered, or queued behind this turn — is the only thing the owner sees.
        self.assertNotIn("if canSteer(bot) {", send)
        self.assertIn("await steer(text, turnID: turn)", send)
        steer = body(MODEL_SRC, "public func steer(_ text: String, turnID: String) async {", "\n    }")
        self.assertIn("try await events.steer(bot: bot, turnID: turnID, text: text)", steer)

    def test_the_turn_id_comes_from_the_host_not_from_memory(self) -> None:
        live = body(MODEL_SRC, "private func liveHostTurn(for bot: BotID)", "\n    }")
        self.assertIn("guard let events = botEvents else { return nil }", live)
        self.assertIn("await events.turnID(for: bot)", live)
        # Not a session id remembered from the last turn: a steer is addressed to the turn the host
        # says is running now.
        self.assertNotIn("selectedSessionID", live)
        self.assertNotIn("runningSessions", live)

    def test_202_re_reads_and_a_501_falls_back_to_cancel_and_send(self) -> None:
        steer = body(MODEL_SRC, "public func steer(_ text: String, turnID: String) async {", "\n    }")
        self.assertIn("try await events.steer(bot: bot, turnID: turnID, text: text)", steer)
        # 202 — said and recorded — so the host's own row is what the read finds.
        self.assertIn("await refreshHarnessTranscript(bot)", steer)
        # 501 is the table being wrong, not a paragraph to show: the same words become the
        # cancel-and-send offer, which works on every driver.
        self.assertIn("if Self.isSteerUnsupported(error) {", steer)
        self.assertIn("steerOffer = SteerOffer(turnID: turnID, text: text)", steer)
        # Every other refusal still puts the words back where they were.
        self.assertIn("recoverCorrection()", steer)
        self.assertIn("lastSendError = why", steer)

    def test_declining_keeps_the_text(self) -> None:
        decline = body(MODEL_SRC, "public func declineSteer()", "\n    }")
        self.assertIn(r'draft = draft.isEmpty ? offer.text : offer.text + "\n\n" + draft', decline)

    def test_both_shells_draw_only_the_fallback_and_both_its_answers(self) -> None:
        for path in (MAC_BAR, PHONE_CHAT):
            code = path.read_text(encoding="utf-8")
            with self.subTest(file=path.name):
                self.assertIn("model.steerOffer", code)
                self.assertIn("model.confirmCancelAndSend()", code)
                self.assertIn("model.declineSteer()", code)
                self.assertIn("steerOffer", code)
                # The steer verb is not a button any more: sending is how a correction is sent.
                self.assertNotIn("Send as correction", code)
                self.assertNotIn("confirmSteer", code)


class InstructionsAreReadAndWrittenThroughTheHost(unittest.TestCase):
    def test_the_model_reaches_them_through_the_host_route(self) -> None:
        read = body(MODEL_SRC, "public func instructions(for bot: BotID)", "\n    }")
        self.assertIn("guard let events = botEvents else { throw BotEventsError.notHarnessBacked }",
                      read)
        self.assertIn("events.getInstructions(bot: bot)", read)
        write = body(MODEL_SRC, "public func saveInstruction(_ text: String", "\n    }")
        self.assertIn("guard let events = botEvents else { throw BotEventsError.notHarnessBacked }",
                      write)
        self.assertIn("events.putInstructions(bot: bot, name: name, text: text)", write)

    def test_the_documents_are_edited_in_the_soul_and_memory_panes(self) -> None:
        # The Skills sheet used to be the documents' door. It is not any more: the persona and `soul`
        # are the Soul pane's fields, `memory` and `user` the Memory pane's, and both shells build
        # those panes from the model rather than wiring a route of their own.
        for path in (MAC_TOOLS, PHONE_TOOLS):
            source = path.read_text(encoding="utf-8")
            with self.subTest(file=path.name):
                self.assertIn("model.usesHostInstructions(bot.id)", source)
                self.assertIn("model.skills(for: bot.id)", source)
                self.assertNotIn("model.instructions(for: bot.id)", source)
                self.assertNotIn("InstructionsEditor(persona:", source)
                # The engine's hub index is gone with the engine: the host's skills route is the
                # only list, and no sheet merges a second one over it.
                self.assertNotIn("model.availableSkills(bot.id)", source)

    def test_the_persona_and_the_soul_are_two_fields_of_one_pane(self) -> None:
        model = MODEL_SRC
        self.assertIn("public func soulFields(for bot: BotID) async -> [SoulField]", model)
        self.assertIn('id: "persona"', model)
        self.assertIn('saveInstruction(text, name: "soul", for: bot)', model)
        # `persona` is the route's name for the binding's own field, and the pane's second field
        # writes the named document of the same route.
        self.assertIn("public var isPersona: Bool { name == \"persona\" }",
                      CLIENT.read_text(encoding="utf-8"))
        # The list-of-documents editor has no door left, so it is gone rather than left to rot.
        self.assertNotIn("InstructionsEditor", SHARED.read_text(encoding="utf-8"))


class TheShellsDrawTheVerbs(unittest.TestCase):
    def test_the_mac_panel_renames_archives_and_lists_the_archive(self) -> None:
        code = MAC_PANEL.read_text(encoding="utf-8")
        self.assertIn("ConversationRenameField(draft: $renameDraft", code)
        self.assertIn("await model.renameConversation(", code)
        self.assertIn("await model.archiveConversation()", code)
        self.assertIn("await model.loadArchivedConversations()", code)
        # The list opens in the header's sheet, not the panel's: the panel is a pane and must not
        # become modal (Tests/test_mac_bot_panel_shell.py), so its row raises the store's flag.
        self.assertIn("store.isArchiveListPresented = true", code)
        self.assertNotIn(".sheet(", code, "the panel is not a modal")
        # The table still gates the rows, so a capability the host cannot serve is not offered.
        self.assertIn("model.isAvailable(.sessionTitle)", code)
        self.assertIn("model.isAvailable(.sessionArchive)", code)

    def test_the_phone_drawer_has_the_same_three_verbs(self) -> None:
        drawer = PHONE_DRAWER.read_text(encoding="utf-8")
        for fragment in ("onRename", "onArchive", "onArchivedList", "canTitle", "canArchive",
                         "conversationTitle", "archivedCount"):
            with self.subTest(fragment=fragment):
                self.assertIn(fragment, drawer)
        chat = PHONE_CHAT.read_text(encoding="utf-8")
        self.assertIn("conversationTitle: model.hostConversationTitle", chat)
        self.assertIn("canTitle: model.isAvailable(.sessionTitle)", chat)
        self.assertIn("canArchive: model.isAvailable(.sessionArchive)", chat)
        self.assertIn("await model.archiveConversation()", chat)
        self.assertIn("ArchivedConversationList(rows: model.archivedConversations", chat)
        self.assertIn("ConversationRenameField(draft: $renameDraft", chat)

    def test_the_palette_carries_them_too(self) -> None:
        store = MAC_STORE.read_text(encoding="utf-8")
        for fragment in ('id: "chat.rename"', 'id: "chat.archive"', 'id: "chat.archive.list"'):
            with self.subTest(command=fragment):
                self.assertIn(fragment, store)
        self.assertIn("model.isAvailable(.sessionTitle)", store)
        self.assertIn("model.isAvailable(.sessionArchive)", store)
        header = MAC_HEADER.read_text(encoding="utf-8")
        self.assertIn("$store.isRenamePresented", header)
        self.assertIn("$store.isArchiveListPresented", header)
        self.assertIn("ArchivedConversationList(rows: model.archivedConversations", header)

    def test_the_archive_is_read_only(self) -> None:
        code = SHARED.read_text(encoding="utf-8")
        record = body(code, "public struct ArchivedConversationRecord", "\n}")
        self.assertTrue(record, "the record view is gone")
        # A record, not a reopened chat: no composer, no send, no write.
        for forbidden in ("TextEditor", "onSend", "TextField", "post("):
            self.assertNotIn(forbidden, record,
                             "the archived conversation's view must stay read-only")
        # The record says what it is in one line — a summary, not the conversation.
        self.assertIn("not a reopened chat", record)


class TheDocsMatchTheTable(unittest.TestCase):
    def test_the_routing_table_lists_each_verb_with_its_route_and_support(self) -> None:
        rows = {}
        for line in DOC_SRC.splitlines():
            if line.startswith("| `"):
                cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
                # `| Capability | Host route | Support |` — three columns, and the one the doc
                # now calls "Support" is `host` or `unavailable` (no engine RPC column).
                if len(cells) == 3:
                    rows[cells[0].strip("`")] = cells
        for case, route in ROUTES.items():
            with self.subTest(case=case):
                self.assertIn(case, rows, "the routing doc does not list the capability")
                self.assertEqual(rows[case][2].strip("`"), "host")
                # The route cell names the path the table claims (the multi-verb cell spells the
                # instructions route as `GET`+`PUT`, so only the path is compared).
                self.assertIn(route.split(" ", 1)[1], rows[case][1])
        self.assertIn("/v1/bots/{bot}/conversation/reset", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/conversation/archive", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/conversation/compress", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/messages/{turn}/steer", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/instructions", DOC_SRC)

    def test_the_web_parity_table_names_the_four_verbs(self) -> None:
        for phrase in ("conversation/reset", "conversation/archive", "conversation/compress",
                       "messages/{turn}/steer"):
            with self.subTest(verb=phrase):
                self.assertIn(phrase, WEB_SRC,
                              "the web app's parity table does not name the verb")
        # And it says what the page cannot do, rather than implying it can.
        self.assertIn("**no**", WEB_SRC)

    def test_the_conversation_doc_is_the_authority_the_docs_point_at(self) -> None:
        self.assertIn("docs/CONVERSATIONS.md", DOC_SRC)
        self.assertTrue(CONVERSATIONS_DOC.exists())
        self.assertIn("one endless conversation per bot",
                      CONVERSATIONS_DOC.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
