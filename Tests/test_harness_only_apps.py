"""A harness bot is served with **no engine**: every surface the app used to gate on the relay.

The owner's report: a containerised host with no agent engine (`relay: engine unreachable at
ws://127.0.0.1:9121`), Dunebot 0.1.704 paired to it, and the app showed a placeholder bot name,
said "Not connected", reported "There was a bad response from the server", and never settled.

Each part of that had one cause — a surface that asked the relay socket a question the daemon
answers over HTTP:

* the connection waited for `gateway.ready`, which only an engine sends;
* the bot list was `profiles.list`, which only an engine answers;
* the open was `session.resume`, the interrupt `session.interrupt`, the attach `session.attach`;
* the header fell back to the host's name, because there was no bot to name.

Swift does not build on this host, so these checks read the source. They fail if a surface goes
back to the socket for a harness bot, if the merge stops merging, or if the header invents a name.
The relay path itself is pinned just as hard: engine bots must still work exactly as before.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
GATEWAY = (ROOT / "Sources" / "DuneKit" / "GatewayClient.swift").read_text(encoding="utf-8")
RELAY = (ROOT / "Sources" / "DuneKit" / "GatewayClientActor.swift").read_text(encoding="utf-8")
TRANSPORT = (ROOT / "Sources" / "DuneKit" / "GatewayTransport.swift").read_text(encoding="utf-8")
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
        # The daemon's own route, unauthenticated, answers exactly that body. (`health` now takes
        # the state to answer `ws` from the host, so the body is matched rather than the one line.)
        self.assertIn('.route("/v1/health", get(routes::health))', ROUTES)
        health_body = block(
            (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8"),
            "pub async fn health(",
            "\n}",
        )
        self.assertIn('status: "ok"', health_body, "the health body no longer says ok")

    def test_start_asks_the_host_before_it_waits_for_ready(self):
        start = block(MODEL, "public func start() async {", "/// `GET /v1/health` through the HTTP client's own endpoint.")
        self.assertIn("hostReachable = await probeHost()", start)
        self.assertIn("if hostReachable { connection = .connected }", start)
        # The relay is dialled, but its failure is not the connection's when the host answered.
        self.assertIn("try await client.connect()", start)
        self.assertIn("if !hostReachable {", start)
        self.assertIn("relay channel unavailable", start)
        # And the failure path returns: a model that cannot reach the host at all still fails.
        failed = block(start, "} catch {", "await observeEvents()")
        self.assertIn("return", failed)

    def test_the_sockets_own_state_does_not_undo_the_hosts_answer(self):
        """The reconnect ladder fires on a harness-only host; its lines are not the connection.

        The rule is now the host's own answer and nothing else: every arm of `applyRelayState`
        defers to `hostReachable`, with `.open` the one exception (an open wire is proof the process
        is up). The old guard keyed off `servesOnlyHarness`, which is derived from routes resolved
        *after* the socket starts talking — so it was false on launch and let the ladder win.
        """
        state = block(MODEL, "case .state(let state):", "case .interimMessage")
        self.assertIn("applyRelayState(state)", state)
        self.assertNotIn("connection = .", state, "a socket event may not write the connection here")
        funnel = block(MODEL, "private func applyRelayState(_ state: TransportState) {",
                       "/// Ask the one question that decides the connection")
        for arm, guard in (("case .connecting:", "guard !hostReachable else { return }"),
                           ("case .reconnecting(let attempt):", "guard !hostReachable else {"),
                           ("case .failed(let why):", "guard !hostReachable else {")):
            self.assertIn(guard, block(funnel, arm, "case ."), f"{arm} must defer to host health")
        self.assertIn("case .open:\n            hostReachable = true\n            connection = .connected", funnel,
                      "an open wire is proof the process is up, and the one arm that wins")
        self.assertFalse("private var servesOnlyHarness" in MODEL,
                         "the route-derived proxy is gone; health is the authority")

    def test_a_relay_failure_no_longer_paints_a_dead_host(self):
        start = block(MODEL, "public func start() async {", "/// `GET /v1/health` through the HTTP client's own endpoint.")
        catch = block(start, "} catch {", "await observeEvents()")
        self.assertIn("if !hostReachable {", catch,
                      "the failure must be conditional on the host not answering /v1/health")


class TheBotListIsMergedNotReplaced(unittest.TestCase):
    def test_the_route_and_its_client_method_exist(self):
        self.assertIn("public static func botsURL(base: URL) -> URL", CLIENT)
        self.assertIn("public func listBots(since marks: [String: Double] = [:]) async throws -> [HarnessBot]", CLIENT)
        self.assertIn("public struct HarnessBot: Sendable, Equatable", CLIENT)
        for field in ("harness", "model", "persona", "bound", "live", "lastText", "unread"):
            self.assertIn(f"public let {field}", block(CLIENT, "public struct HarnessBot", "/// One row of `GET"),
                          f"{field} is part of the roster the app draws")

    def test_both_lists_are_read_and_one_merge_function_combines_them(self):
        load = block(MODEL, "public func loadBots() async {", "/// The host's own roster, and the route each of its bots uses.")
        self.assertIn("engine = try await client.listBots()", load)
        self.assertIn("let roster = await readHarnessRoster()", load)
        self.assertIn("let merged = Self.mergeBots(engine: engine, harness: roster)", load)
        self.assertIn("bots = merged", load)
        # The engine's failure is kept for `botsError` but does not stop the merge.
        self.assertIn("} else if let engineError {", load)

    def test_the_merge_keeps_engine_order_and_appends_harness_only_bots(self):
        merge = block(MODEL, "static func mergeBots(engine: [Bot], harness: [HarnessBot]) -> [Bot] {",
                      "/// Paint what the roster says")
        self.assertIn("var merged = engine", merge)
        self.assertIn("merged.append(row.bot)", merge)
        self.assertIn("guard let index = merged.firstIndex(where: { $0.id == row.id })", merge)
        # The binding is the authority for the fields a harness bot has no engine answer for.
        self.assertIn("model: row.model ?? existing.model", merge)
        self.assertIn("persona: row.persona ?? existing.persona", merge)
        # The rule, mirrored: order kept, missing appended, binding wins on model/persona.
        engine = [{"id": "aria", "model": None}, {"id": "cody", "model": "a"}]
        harness = [{"id": "cody", "model": "b"}, {"id": "zeta", "model": "c"}]
        merged = list(engine)
        for row in harness:
            index = next((i for i, bot in enumerate(merged) if bot["id"] == row["id"]), None)
            if index is None:
                merged.append(row)
            else:
                existing = merged[index]
                merged[index] = dict(existing, model=row["model"] or existing["model"])
        self.assertEqual([bot["id"] for bot in merged], ["aria", "cody", "zeta"])
        self.assertEqual(merged[1]["model"], "b")

    def test_the_roster_decides_the_transport_for_its_bots(self):
        roster = block(MODEL, "private func readHarnessRoster() async -> [HarnessBot] {",
                       "/// One list from two answers.")
        self.assertIn("turnRoutes[row.id] = .harness", roster)
        self.assertIn("await events.rememberRoute(.harness, for: row.id)", roster)
        # A host older than the route is not an error the window shows.
        self.assertIn("catch BotEventsError.notHarnessBacked", roster)
        self.assertIn("return []", roster)

    def test_the_preview_and_the_badge_come_from_the_roster(self):
        apply = block(MODEL, "private func applyHarnessRoster(_ roster: [HarnessBot]) {",
                      "/// Read the host's roster again")
        self.assertIn("botPreviews[row.id] = line", apply)
        self.assertIn("botPreviewTimes[row.id] = at", apply)
        self.assertIn("unreadCounts[row.id] = row.unread", apply)
        self.assertIn("harnessUnread = roster.reduce", apply)
        # The engine's feed empties the map every sweep, so the roster's numbers go back on top.
        previews = block(MODEL, "private func readPreviews(force: Bool) async {", "// Write-through after the host answered")
        self.assertIn("unreadCounts[bot] = bot == visibleBotID ? 0 : count", previews)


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
        self.assertIn('get(harness_turn::get_messages)', ROUTES)

    def test_the_open_reads_it_instead_of_resuming(self):
        endless = block(MODEL, "public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {",
                        "/// What an attempt to open a stored conversation came to.")
        self.assertIn("if turnRoute(for: botID) == .harness {", endless)
        self.assertIn("if turnRoutes[botID] == nil { await resolveTurnRoute(for: botID) }", endless,
                      "an unresolved route is asked of the host before the engine is")
        self.assertIn("return await openHarnessConversation(botID)", endless)
        # The branch is before the engine's ladder, not after a failed resume.
        self.assertLess(endless.index("openHarnessConversation(botID)"),
                        endless.index("canonicalChatIdentity(for: botID)"),
                        "a harness bot must not reach the engine's conversation resolver")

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
        # The new route: no `{turn_id}` in the path at all.
        self.assertIn(
            '.route(\n            "/v1/bots/{profile}/stop",',
            ROUTES.replace("\r", ""),
        )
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
        # The harness branch is the capability's `host` path (`HostRoute.cancel`), not a second
        # boolean: the table decides, and the engine branch below is the `.engine` one.
        self.assertIn("if let bot = selectedBotID, case .host = path(for: .cancel, bot: bot),", interrupt)
        # The composer returns to idle even when the host had nothing to stop.
        self.assertIn("isStreaming = false", interrupt)
        # And the engine path is still there, after the harness branch.
        self.assertIn("try? await client.interrupt(session: sid)", interrupt)
        self.assertLess(interrupt.index("events.stop(bot: bot)"),
                        interrupt.index("client.interrupt(session: sid)"))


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

    def test_send_uses_the_reference_for_a_harness_bot_and_the_socket_for_an_engine_one(self):
        send = block(MODEL, "var refs: [String] = []", "var outgoing = text.isEmpty")
        self.assertIn("let harness = selectedBotID.map { !isEnginePath(.attach, bot: $0) } ?? false", send)
        self.assertIn("let uploaded = try await events.upload(bot: bot, name: attachment.name,", send)
        self.assertIn("refs.append(uploaded.reference)", send)
        self.assertIn("let receipt = try await client.attach(session: sid, name: attachment.name,", send)
        self.assertLess(send.index("events.upload(bot: bot"), send.index("client.attach(session: sid"),
                        "the relay attach is the fallback, not the first door")

    def test_persona_and_model_are_the_bindings(self):
        for field in ("public let model: String?", "public let persona: String?"):
            self.assertIn(field, block(GATEWAY, "public struct Bot: Identifiable", "/// First letter of the name"))
        describe = block(MODEL, "public func describeBot(_ profile: String) async throws -> ProfileDescription {",
                         "/// Every skill this host offers this bot")
        # The roster row is the description on the `.host` path; the engine's is `.engine`.
        self.assertIn("switch path(for: .botEdit, bot: profile) {", describe)
        self.assertIn("guard let row = harnessRoster.first(where: { $0.id == profile }) else {", describe)
        self.assertIn("soul: row.persona ?? \"\"", describe)
        self.assertIn("model: row.model", describe)
        self.assertIn("return try await client.describeProfile(profile)", describe)
        label = block(MODEL, "private func loadModelLabel() async {", "// MARK: Unread")
        self.assertIn("answer = (selectedBot?.model, nil)", label)
        self.assertIn("let current = try await client.modelCatalog(profile: botID).current", label)


class NoSurfaceWaitsForTheEngine(unittest.TestCase):
    def test_the_session_list_is_not_asked_for_a_harness_bot(self):
        sessions = block(MODEL, "public func loadSessions() async {", "/// Fill in the bot list's preview lines")
        harness = block(sessions, "if let bot, case .host = path(for: .sessionsList, bot: bot) {", "do {")
        self.assertIn("sessions = [SessionSummary(id: session,", harness)
        self.assertIn("return", harness)
        self.assertLess(sessions.index("path(for: .sessionsList, bot: bot)"),
                        sessions.index("client.listSessions"),
                        "the harness branch answers before the engine is asked")

    def test_the_session_list_asks_the_route_before_the_engine(self):
        sessions = block(MODEL, "public func loadSessions() async {", "// A harness bot has no engine session list.")
        self.assertIn("if let bot, botEvents != nil, turnRoutes[bot] == nil {", sessions)
        self.assertIn("await resolveTurnRoute(for: bot)", sessions)

    def test_the_engine_preview_feed_is_not_asked_over_a_dead_socket(self):
        previews = block(MODEL, "private func readPreviews(force: Bool) async {", "// Now, which of the requests already open")
        self.assertIn("guard await transportIsUp() else { return }", previews)

    def test_an_edit_on_a_harness_bot_does_not_reach_the_engine_truncate(self):
        send = block(MODEL, "if let edit = pendingEdit, edit.session == sid, harnessOwns(selectedBotID ?? \"\") {",
                     "if let edit = pendingEdit, edit.session == sid {")
        self.assertIn("pendingEdit = nil", send)
        self.assertIn("announceNote(", send)
        self.assertNotIn("truncateMessages", send)

    def test_the_warm_sweep_needs_a_socket_not_just_a_pairing(self):
        prefetch = block(MODEL, "public func prefetchConversations() async {", "// A sweep is a convenience")
        self.assertIn("guard await transportIsUp(), bots.count > 1, !isPrefetching else { return }", prefetch)

    def test_the_sweep_reads_the_roster_when_the_relay_is_down(self):
        sweep = block(MODEL, "public func startUnreadSweep() {", "/// Whether the socket itself is up")
        self.assertIn("if await self.transportIsUp() { await self.loadBotPreviews() }", sweep)
        self.assertIn("else if self.hostReachable { await self.refreshHarnessRoster() }", sweep)

    def test_select_does_not_resume_a_harness_conversation(self):
        select = block(MODEL, "public func select(_ id: SessionID) async {", "let epoch = botEpoch")
        self.assertIn("id == BotEventsClient.transcriptSession(for: bot)", select)
        self.assertIn("_ = await refreshHarnessTranscript(bot)", select)


class TheRelayPathStillWorksForEngineBots(unittest.TestCase):
    def test_the_socket_and_its_calls_are_untouched(self):
        self.assertIn("public actor GatewayTransport", TRANSPORT)
        self.assertIn("URLSessionWebSocketTask", TRANSPORT)
        self.assertIn("public actor GatewayClient: GatewayClientProtocol", RELAY)
        # The engine path is untouched, and its wire names now come from the routing table: the
        # adapter sends `EngineRPC` tokens, and the table is what spells them.
        for token in ("promptSubmit", "sessionResume", "imageAttachBytes", "fileAttach",
                      "sessionInterrupt", "sessionHistory", "profilesList", "modelOptions"):
            called = re.search(rf"perform(?:Read)?\(\.{token}\b", RELAY) or \
                     re.search(rf"EngineRPC\.{token}\b", RELAY)
            self.assertTrue(called, f"{token} is still the engine path")
        table = (ROOT / "Sources" / "DuneKit" / "HostRoute.swift").read_text(encoding="utf-8")
        for symbol in ("prompt.submit", "session.resume", "image.attach_bytes", "file.attach",
                       "session.interrupt", "session.history", "profiles.list", "model.options"):
            self.assertIn(f'EngineRPC("{symbol}")', table, f"{symbol} is still a wire name")
        self.assertIn("public func submit(session: SessionID, text: String) async throws -> TurnDelivery", RELAY)
        self.assertIn("public func listBots() async throws -> [Bot]", RELAY)
        self.assertIn("public func listSessions(limit: Int, profile: String?, includeHidden: Bool) async throws -> [SessionSummary]", RELAY)

    def test_the_call_sites_are_still_there(self):
        self.assertIn("return try await client.submit(session: sid, text: text)", MODEL)
        self.assertIn("let resumed = try await client.resumeSession(id, profile: selectedBotID)", MODEL)
        self.assertIn("let receipt = try await client.attach(session: sid, name: attachment.name,", MODEL)
        self.assertIn("let loaded = try await client.listSessions(limit: 50, profile: bot, includeHidden: true)", MODEL)
        self.assertIn("try? await client.interrupt(session: sid)", MODEL)
        self.assertIn("let current = try await client.modelCatalog(profile: botID).current", MODEL)

    def test_one_route_switch_decides_and_the_default_is_the_old_path(self):
        self.assertIn("public func turnRoute(for bot: BotID) -> BotTurnRoute { turnRoutes[bot] ?? .relay }", MODEL)
        submit = block(MODEL, "private func submitTurn(sid: SessionID, text: String) async throws -> TurnDelivery {",
                       "/// Ask the host which path serves")
        self.assertIn("guard let bot = selectedBotID, case .host = path(for: .send, bot: bot),", submit)
        self.assertIn("return try await client.submit(session: sid, text: text)", submit)
        self.assertIn("_ = try await events.send(bot: bot, text: text)", submit)

    def test_the_sse_contract_was_not_forked(self):
        for symbol in ("public actor BotEventsClient", "public enum BotEventDecoder",
                       "public struct SSEFrameParser", "public func answer(bot: String, request: ServerRequestID"):
            self.assertIn(symbol, CLIENT)
        self.assertIn("public nonisolated var events: AsyncStream<ClientEvent> { hub.subscribe() }", CLIENT)


class TheDocsSayWhatNeedsNoEngine(unittest.TestCase):
    def test_the_section_and_the_per_surface_table_are_there(self):
        self.assertIn("### A harness bot needs no engine", DOCS)
        for surface in ("Connection", "Bot list", "Open", "Send", "Interrupt", "Attachments",
                        "Persona / model", "Unread + preview", "Paging"):
            self.assertIn(f"| {surface} |", DOCS, f"{surface} is one of the surfaces the section maps")
        self.assertIn("GET /v1/health", DOCS)
        self.assertIn("GET /v1/bots", DOCS)
        self.assertIn("POST /v1/bots/{bot}/stop", DOCS,
                      "the bot-addressed Stop is the documented verb")
        self.assertIn("messages/{turn_id}/cancel", DOCS,
                      "the old route that clients still in the field call remains documented")
        self.assertIn("`@image:` / `@file:`", DOCS)


if __name__ == "__main__":
    unittest.main()
