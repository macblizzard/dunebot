"""A harness bot is served by the host alone: every surface asks duned, never a relay socket.

The owner's report: a containerised host with no agent engine (`relay: engine unreachable at
ws://127.0.0.1:9121`), Dunebot 0.1.704 paired to it, and the app showed a placeholder bot name,
said "Not connected", reported "There was a bad response from the server", and never settled.

Each part of that had one cause — a surface that asked the relay socket a question the daemon
answers over HTTP:

* the connection waited for `gateway.ready`, which only an engine sends;
* the bot list was `profiles.list`, which only an engine answers;
* the open was `session.resume`, the interrupt `session.interrupt`, the attach `session.attach`;
* the header fell back to the host's name, because there was no bot to name.

The engine is gone now, and `duned` is the whole host. These checks read the source and fail if a
surface goes back to a socket that no longer exists, if the roster stops driving the list, or if
the header invents a name.
"""

from __future__ import annotations

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODELS = (ROOT / "Sources" / "DuneKit" / "ClientModels.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
STORE = (ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(encoding="utf-8")
HEADER = (ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift").read_text(encoding="utf-8")
COMPOSER = (ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift").read_text(encoding="utf-8")
PANE = (ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationPane.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising: a removed guard must fail the check that names it, not the import of
    the whole file — the other checks are about code that is still there.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheConnectionIsTheHostNotTheSocket(unittest.TestCase):
    def test_health_is_asked_and_a_200_is_connected(self):
        self.assertIn("public static func healthURL(base: URL) -> URL", CLIENT)
        self.assertIn('appendingPathComponent("v1").appendingPathComponent("health")', CLIENT)
        health = block(CLIENT, "public func health() async throws -> Bool {", "public static func healthURL")
        self.assertIn("guard http.statusCode == 200 else {", health)
        self.assertIn('(object?["status"] as? String) == "ok"', health)
        # The daemon's own route, unauthenticated, answers exactly that body.
        self.assertIn('.route("/v1/health", get(routes::health))', ROUTES)
        health_body = block(
            (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8"),
            "pub async fn health(",
            "\n}",
        )
        self.assertIn('status: "ok"', health_body, "the health body no longer says ok")

    def test_start_asks_the_host_before_it_reads_the_roster(self):
        start = block(MODEL, "private func performStart() async {",
                      "/// `GET /v1/health` through the HTTP client's own endpoint.")
        self.assertIn("hostReachable = await probeHost()", start)
        self.assertNotIn("if hostReachable {\n            connection = .connected", start,
                         "health is reachability only; connected waits for authenticated authorization")
        self.assertLess(start.index("hostReachable = await probeHost()"),
                        start.index("await loadBots()"),
                        "the host is asked what it is before any list is read")
        self.assertNotIn("loadHarnessRoster()", start,
                         "one roster read: loadBots asks GET /v1/bots itself")
        # And a launch that reached nothing still fails, after the roster read, with the reason.
        self.assertIn("if !hostReachable {", start)
        self.assertNotIn("client.connect()", start, "there is no relay socket to dial any more")
        self.assertIn("connection = .connected", start)
        self.assertLess(start.index("await loadBots()"), start.index("connection = .connected"),
                        "authenticated readiness publishes connected only after the roster read")

    def test_only_a_missing_health_answer_paints_a_dead_host(self):
        start = block(MODEL, "private func performStart() async {",
                      "/// `GET /v1/health` through the HTTP client's own endpoint.")
        failed = block(start, "if !hostReachable {", "scheduleLaunchRecovery()")
        self.assertIn("connection = .failed(", failed,
                      "the host not answering is one failure the connection reports")
        self.assertNotIn("if hostReachable {\n            connection = .connected", start,
                         "a public health 200 must not publish connected before auth")


class TheBotListIsTheRosters(unittest.TestCase):
    def test_the_route_and_its_client_method_exist(self):
        self.assertIn("public static func botsURL(base: URL) -> URL", CLIENT)
        self.assertIn("public func roster(since marks: [String: Double] = [:]) async throws -> HarnessRosterDocument", CLIENT)
        self.assertIn("public struct HarnessBot: Sendable, Equatable", CLIENT)
        for field in ("harness", "model", "persona", "bound", "live", "lastText", "unread"):
            self.assertIn(f"public let {field}", block(CLIENT, "public struct HarnessBot", "/// One row of `GET"),
                          f"{field} is part of the roster the app draws")

    def test_the_one_roster_is_read_and_published(self):
        load = block(MODEL, "public func loadBots() async {", "/// The host's own roster, and the route each of its bots uses.")
        self.assertIn("let roster = await readHarnessRoster()", load)
        self.assertIn("let merged = Self.mergedBots(harness: roster)", load)
        self.assertIn("bots = merged", load)
        self.assertNotIn("client.listBots", load, "the engine's roster call is gone with the engine")

    def test_the_roster_rows_become_the_bot_list(self):
        merge = block(MODEL, "static func mergedBots(harness: [HarnessBot]) -> [Bot] {",
                      "/// Paint what the roster says")
        self.assertIn("harness.map { row in", merge)
        self.assertIn("let bot = row.bot", merge)
        # The binding is the authority for the fields the roster row knows better than the row it
        # mirrors; the rest are the row's own values.
        self.assertIn("model: row.model ?? bot.model", merge)
        self.assertIn("persona: row.persona ?? bot.persona", merge)

    def test_the_roster_is_the_hosts_own_answer(self):
        roster = block(MODEL, "private func readHarnessRoster() async -> [HarnessBot] {",
                       "/// Read the roster and paint it, before the socket and before `loadBots`.")
        self.assertIn("let document = try await events.roster(since: marks)", roster)
        self.assertIn("hostServesHarness = document.harness", roster)
        self.assertIn("return document.bots", roster)
        # A host older than the route is not an error the window shows.
        self.assertIn("catch BotEventsError.notHarnessBacked", roster)
        self.assertIn("return []", roster)

    def test_the_preview_and_the_badge_come_from_the_roster(self):
        apply = block(MODEL, "private func applyHarnessRoster(_ roster: [HarnessBot]) {",
                      "/// Read the host's roster again")
        self.assertIn("botPreviews[row.id] = line", apply)
        self.assertIn("botPreviewTimes[row.id] = at", apply)
        self.assertIn("isCoveredByReadFrontier(row.id, at: row.lastAt)", apply)
        self.assertIn("unreadCounts[row.id] = count", apply)
        self.assertIn("harnessUnread = [:]", apply)
        self.assertIn("reconcilePendingClear(botID: row.id", apply)
        # N02: harness counts layer only on a fresh current-frontier response, never a stale answer.
        previews = block(MODEL, "private func readPreviews(force: Bool) async {", "// Write-through after the host answered")
        self.assertIn("changedUnreadBots", previews)
        self.assertIn("if freshUnreadApplied {", previews)
        self.assertIn("for (bot, count) in harnessUnread", previews)


class TheHeaderNeverInventsABot(unittest.TestCase):
    def test_the_title_is_the_bot_or_nothing(self):
        title = block(STORE, "var botTitle: String? {", "/// ⌘0: back to the design system's own sizes.")
        self.assertIn("selectedBot?.displayName", title)
        self.assertNotIn("model.hostName", title, "the host is not the bot")
        self.assertIn("var botTitle: String?", STORE)

    def test_no_header_falls_back_to_the_host_name(self):
        for name, source in (("ConversationHeader", HEADER), ("MacComposerBar", COMPOSER)):
            self.assertNotIn("?? model.hostName", source, f"{name} must not borrow the host's name")
        self.assertIn('model.selectedBot?.displayName ?? "No bot"', HEADER)
        self.assertIn('?? "Message"', COMPOSER)
        # The empty pane's copy is neutral until a bot exists.
        self.assertIn('guard let name = store.botTitle else { return "No bot selected" }', PANE)
        self.assertIn('return store.botTitle.map { "Opening \\($0)…" } ?? "Opening…"', PANE)


class TheConversationIsTheStoredOne(unittest.TestCase):
    def test_the_transcript_route_is_the_daemons(self):
        self.assertIn('try url(bot: bot, base: base, tail: ["messages"])', CLIENT)
        self.assertIn("public struct HarnessTranscript: Sendable, Equatable", CLIENT)
        self.assertIn("public struct HarnessTranscriptRow: Sendable, Equatable", CLIENT)
        self.assertIn("get(harness_turn::get_messages)", ROUTES)

    def test_the_open_reads_it_instead_of_resuming(self):
        endless = block(MODEL, "public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {",
                        "public func resetEndlessSession(for botID: String)")
        self.assertTrue(endless)
        self.assertIn("let restored = (transcriptOwner == botID && !transcript.isEmpty)", endless)
        self.assertIn("|| restoreConversation(for: botID)", endless)
        self.assertLess(endless.index("restoreConversation(for: botID)"), endless.index("await loadModelLabel()"))
        self.assertIn("let opened = await openHarnessConversation(botID)", endless)
        self.assertIn("if opened == nil, transcriptOwner == botID, !transcript.isEmpty", endless,
                      "a cached offline conversation stays open when the host read fails")
        self.assertNotIn("resumeSession", endless, "there is no engine session to resume")
        self.assertNotIn("canonicalChatIdentity", endless)

    def test_the_read_fills_the_pane_and_pages(self):
        open_fn = block(MODEL, "private func openHarnessConversation(_ botID: String) async -> SessionID? {",
                        "/// How many rows one open reads.")
        self.assertIn("await syncTurnStream(bot: botID)", open_fn,
                      "the stream is subscribed before the read, so a turn is never missed")
        self.assertIn("let page = try await events.transcript(bot: botID, limit: Self.harnessTranscriptPage)", open_fn)
        self.assertIn("transcript = page.rows.compactMap(Self.harnessEntry)", open_fn)
        self.assertIn("transcriptOwner = botID", open_fn)
        self.assertIn("earlierCursor = page.cursor.map { Int($0) }", open_fn)
        paging = block(MODEL, "public func loadEarlierHistory(limit: Int = 400, silent: Bool = false) async {",
                       "// Two attempts at most:")
        self.assertIn("events.transcript(bot: bot, before: Int64(cursor), limit: limit)", paging)

    def test_the_rows_keep_their_roles(self):
        entry = block(MODEL, "static func harnessEntry(_ row: HarnessTranscriptRow) -> TranscriptEntry? {",
                      "/// Say what the host did with a mid-turn message")
        for role in ("user", "assistant", "tool"):
            self.assertIn(f'case "{role}": role = .{role}', entry)
        self.assertIn("default: role = .system", entry)


class TheInterruptIsAddressedToTheBot(unittest.TestCase):
    def test_the_stop_route_is_addressed_to_the_bot_not_a_turn(self):
        # The route: no `{turn_id}` in the path at all.
        self.assertIn('.route(\n            "/v1/bots/{profile}/stop",', ROUTES.replace("\r", ""))
        self.assertIn("post(harness_turn::stop_turn)", ROUTES)
        # And the old route is still served, through the same ladder, for a client that has an id.
        self.assertIn('"/v1/bots/{profile}/messages/{turn_id}/cancel"', ROUTES)
        stop = block(CLIENT, "public func stop(bot: String) async throws -> Bool {",
                     "// MARK: The conversation's own verbs")
        self.assertIn("Self.stopURL(bot: name, base: endpoint.baseURL)", stop)
        self.assertIn("tail: [\"stop\"]", CLIENT)
        self.assertIn("case 200..<300:", stop)
        self.assertIn("return false", stop,
                      "a turn that had already stopped is not an error the person has to fix")

    def test_the_model_presses_stop_without_needing_a_turn_id(self):
        interrupt = block(MODEL, "public func interrupt() async {", "// MARK: Sessions (macOS workspace additions)")
        self.assertNotIn("guard let turn = await events.turnID(for: bot) else {", interrupt,
                         "Stop must not refuse because no `message.start` was seen")
        self.assertIn("_ = try await events.stop(bot: bot)", interrupt)
        self.assertIn('announceNote("Stopping…")', interrupt)
        # The composer returns to idle even when the host had nothing to stop.
        self.assertIn("isStreaming = false", interrupt)
        self.assertNotIn("client.interrupt", interrupt,
                         "the engine's session.interrupt is gone with the engine")


class AttachmentsAndPersonaComeFromTheHost(unittest.TestCase):
    def test_the_upload_route_speaks_the_reference_syntax(self):
        self.assertIn('try url(bot: bot, base: base, tail: ["attachments"])', CLIENT)
        upload = block(CLIENT, "public func upload(bot: String, name: String, data: Data,",
                       "private static func nonEmpty")
        self.assertIn('request.setValue(name, forHTTPHeaderField: "x-dune-filename")', upload)
        self.assertIn('let reference = object["reference"] as? String', upload)
        self.assertIn("case 404:", upload)
        # The reference is the form the daemon's parser reads, and the Swift parser reads back.
        self.assertIn("public var relativePath: String", CLIENT)
        for marker in ("@image:", "@file:"):
            self.assertIn(f'"{marker}"', CLIENT)
            self.assertIn(f'"{marker}"', (ROOT / "duned" / "src" / "harness" / "images.rs").read_text(encoding="utf-8"))

    def test_send_uploads_the_reference_before_the_turn(self):
        send = block(MODEL, "var refs: [String] = []", "var outgoing = text.isEmpty")
        self.assertIn("let uploaded = try await events.upload(bot: bot, name: attachment.name,", send)
        self.assertIn("refs.append(uploaded.reference)", send)
        self.assertIn("AttachmentImageStore.save(attachment.data, as: location.cacheKey)", send)
        self.assertNotIn("client.attach", send,
                         "there is no engine attach to fall back to")

    def test_persona_and_model_are_the_bindings(self):
        for field in ("public let model: String?", "public let persona: String?"):
            self.assertIn(field, block(MODELS, "public struct Bot: Identifiable", "/// First letter of the name"))
        describe = block(MODEL, "public func describeBot(_ profile: String) async throws -> ProfileDescription {",
                         "/// A bot's soul")
        # The roster row *is* the description: there is no engine profile to ask.
        self.assertIn("guard let row = harnessRoster.first(where: { $0.id == profile }) else {", describe)
        self.assertIn("soul: row.persona ?? \"\"", describe)
        self.assertIn("model: row.model", describe)
        self.assertIn("throw BotEventsError.notHarnessBacked", describe)
        label = block(MODEL, "private func loadModelLabel() async {", "// MARK: Unread")
        self.assertIn("let binding = try await client.botBinding(bot: botID)", label,
                      "the binding is asked before any catalogue")
        self.assertIn("answer = (boundModel, nil)", label)
        self.assertIn("let pinnedModel = selectedBot?.model", label)
        self.assertIn("answer = (pinnedModel, nil)", label)
        self.assertLess(label.index("let pinnedModel = selectedBot?.model"), label.index("await client.botBinding"))


class NoSurfaceWaitsForTheEngine(unittest.TestCase):
    def test_the_session_list_is_the_one_conversation(self):
        sessions = block(MODEL, "public func loadSessions() async {", "/// Fill in the bot list's preview lines")
        self.assertIn("let session = BotEventsClient.transcriptSession(for: bot)", sessions)
        self.assertIn("sessions = [SessionSummary(id: session,", sessions)
        self.assertNotIn("client.listSessions", sessions, "there is no engine session list")

    def test_previews_are_the_hosts_own_read(self):
        previews = block(MODEL, "private func readPreviews(force: Bool) async {", "// Older than an answer this list already has")
        self.assertIn("try await client.previews(since: marks)", previews,
                      "the roster's previews come from the host's own route")
        self.assertNotIn("transportIsUp", previews,
                         "the HTTP read needs no socket to be up")

    def test_the_warm_sweep_is_gone(self):
        # One endless transcript per bot: there is no second read to warm.
        prefetch = block(MODEL, "public func prefetchConversations() async {", "func captureConversation(for botID: String?)")
        self.assertTrue(prefetch)
        self.assertNotIn("client.", prefetch)
        self.assertNotIn("events.", prefetch)

    def test_select_does_not_resume_a_harness_conversation(self):
        select = block(MODEL, "public func select(_ id: SessionID) async {", "let epoch = botEpoch")
        self.assertIn("_ = await refreshHarnessTranscript(bot)", select)


class TheDocsSayTheHostIsTheOnlyTransport(unittest.TestCase):
    def test_the_doc_states_the_one_transport_there_is(self):
        self.assertIn("# The harness gateway", DOCS)
        self.assertIn("There is no second transport beside it.", DOCS)
        self.assertIn("ACP v1", DOCS)
        # The turn's two halves are the documented routes the client uses.
        self.assertIn("GET /v1/bots/{bot}/events", DOCS)
        self.assertIn("POST /v1/bots/{bot}/messages", DOCS)


if __name__ == "__main__":
    unittest.main()
