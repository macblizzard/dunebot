"""The apps can see the daemon's turns: one stream, one answer route, one path per bot.

`duned serve` runs a harness turn over HTTP (`duned/src/harness_turn.rs`, `docs/HARNESS.md`):
`POST /v1/bots/{bot}/messages` starts a turn, `GET /v1/bots/{bot}/events` streams it as
server-sent events, `POST /v1/bots/{bot}/messages/{turn_id}/answer` answers the card the turn
raised. Before `Sources/DuneKit/BotEventsClient.swift` existed, `text/event-stream` appeared
nowhere in Swift: a harness bot's reply and every approval it asked for were invisible to both
apps, which only spoke the relay socket.

Swift does not build on this host, so these checks read the source — they fail if the client, the
answer route, the withdrawal mapping, the stale-card handling or the relay's own symbols are
removed or weakened. The framing is also exercised: `fixtures/bot-events.sse` is a stream written
from the contract in `docs/HARNESS.md` (a fixture, not a recording — there is no daemon on this
host), and `parse_sse` below is a line-for-line mirror of `SSEFrameParser`, fed the same bytes one
at a time so a chunk boundary can never be what makes a frame.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
RELAY = (ROOT / "Sources" / "DuneKit" / "GatewayClientActor.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
TURN = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
FIXTURE = (ROOT / "fixtures" / "bot-events.sse").read_bytes()


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising: a removed guard has to fail the test that names it, not the import
    of the whole file — the other checks here are about code that is still there.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def parse_sse(chunks) -> tuple[list[dict], str | None]:
    """A mirror of `SSEFrameParser`: same grammar, same dispatch rule.

    Kept deliberately literal — one branch per `consume(line:)` branch in the Swift — so a change
    to either that the other does not make shows up as a failing frame, not as a coincidence.
    """
    frames: list[dict] = []
    buffer = b""
    data_lines: list[str] = []
    event = ""
    frame_id: str | None = None
    last_id: str | None = None

    def dispatch() -> None:
        nonlocal data_lines, event, frame_id, last_id
        if data_lines:
            frames.append({"event": event or "message", "data": "\n".join(data_lines), "id": frame_id})
            if frame_id is not None:
                last_id = frame_id
        data_lines, event, frame_id = [], "", None

    for chunk in chunks:
        buffer += chunk
        while b"\n" in buffer:
            raw, buffer = buffer.split(b"\n", 1)
            line = raw.decode("utf-8")
            if line.endswith("\r"):
                line = line[:-1]
            if line == "":
                dispatch()
                continue
            if line.startswith(":"):
                continue  # a comment; axum's KeepAlive writes one
            field, _, value = line.partition(":")
            if value.startswith(" "):
                value = value[1:]
            if field == "event":
                event = value
            elif field == "data":
                data_lines.append(value)
            elif field == "id":
                frame_id = value
    return frames, last_id


class TheStreamClientExists(unittest.TestCase):
    def test_the_client_is_one_dependency_free_type(self):
        self.assertIn("public actor BotEventsClient", CLIENT)
        self.assertIn("public struct SSEFrameParser", CLIENT)
        self.assertIn("public enum BotEventDecoder", CLIENT)
        self.assertIn("public enum BotEventsBackoff", CLIENT)
        # No third-party dependency: Foundation only, exactly like `GatewayTransport`.
        imports = sorted(set(re.findall(r"^import (\w+)", CLIENT, re.MULTILINE)))
        self.assertEqual(imports, ["Foundation", "FoundationNetworking"],
                         "the SSE client must not add a package")

    def test_it_subscribes_to_the_route_the_daemon_serves(self):
        self.assertIn('url(bot: bot, base: base, tail: ["events"])', CLIENT)
        self.assertIn('"text/event-stream"', CLIENT)
        # Read as a stream, byte by byte, through the credential that attaches the access token: a
        # `data(for:)` here would buffer the whole body and hold every delta until the turn ended.
        self.assertIn("endpoint.credential.openStream(request)", CLIENT)
        self.assertIn("for try await byte in bytes {", CLIENT)
        self.assertNotIn("session.bytes(for: request)", CLIENT,
                         "the stream goes through the credential, which attaches the bearer")
        # No client in this file writes an Authorization header itself: the credential does, and a
        # ticket is never one of its values.
        self.assertNotIn('"Bearer \\(endpoint.ticket)"', CLIENT)
        credential = (ROOT / "Sources" / "DuneKit" / "HostCredential.swift").read_text(encoding="utf-8")
        self.assertIn('authorized.setValue("Bearer \\(bearer)"', credential)
        # The events route the daemon actually registers.
        self.assertIn('.route("/v1/bots/{profile}/events", get(harness_turn::events))', ROUTES)

    def test_it_reconnects_with_backoff_and_can_be_cancelled(self):
        self.assertIn("BotEventsBackoff.delay(attempt: attempt, hint: retryHint)", CLIENT)
        self.assertIn("public static let maximum: TimeInterval = 30", CLIENT)
        stop = block(CLIENT, "private func stopPump() {", "/// The turn `message.start` announced")
        self.assertIn("pump?.cancel()", stop, "cancelling the pump is what closes the stream")
        self.assertIn("generation += 1", stop, "a cancelled generation must not publish")
        run = block(CLIENT, "private func run(bot: String, generation gen: Int) async {",
                    "private func read(bot: String, generation gen: Int) async throws {")
        self.assertIn("catch is CancellationError", run)
        self.assertIn("gen == generation", run, "a replaced subscription stops reconnecting")

    def test_last_event_id_is_replayed_on_the_next_dial(self):
        self.assertIn('request.setValue(resumeID, forHTTPHeaderField: "Last-Event-ID")', CLIENT)
        self.assertIn("if let frameID { lastEventID = frameID }", CLIENT)
        # A different bot's numbering means nothing: the mark starts over on a switch.
        start = block(CLIENT, "public func start(bot: String, session attribution: SessionID) async {",
                      "/// Stop the subscription and close the stream.")
        self.assertIn("resumeID = nil", start)


class TheFramingIsTheContract(unittest.TestCase):
    def test_the_fixture_stream_parses_frame_by_frame(self):
        frames, last_id = parse_sse([FIXTURE])
        self.assertEqual([f["event"] for f in frames],
                         ["message.start", "message.delta", "message.delta", "tool.update",
                          "tool.update", "server_request", "request.cancel", "message.done",
                          "turn.idle"])
        self.assertIsNone(last_id, "the daemon sends no ids today; the header is a forward promise")
        start = json.loads(frames[0]["data"])
        self.assertEqual(start["turn_id"], "turn-7f3a91")

    def test_a_chunk_boundary_is_never_a_frame_boundary(self):
        whole, _ = parse_sse([FIXTURE])
        for size in (1, 2, 3, 7, 64, 1000):
            chunks = [FIXTURE[i:i + size] for i in range(0, len(FIXTURE), size)]
            split, _ = parse_sse(chunks)
            self.assertEqual(split, whole, f"a {size}-byte read must not change one frame")

    def test_a_comment_is_not_a_frame_and_two_data_lines_join(self):
        frames, _ = parse_sse([b": keepalive\n\nevent: a\ndata: 1\ndata: 2\n\n"])
        self.assertEqual(frames, [{"event": "a", "data": "1\n2", "id": None}])

    def test_an_id_travels_with_its_frame(self):
        frames, last_id = parse_sse([b"id: 41\nevent: message.done\ndata: {}\n\n"])
        self.assertEqual(frames[0]["id"], "41")
        self.assertEqual(last_id, "41")

    def test_the_swift_decoder_names_every_frame_the_daemon_publishes(self):
        published = set(re.findall(r'hub\(\)\.publish\(\s*&?\w+,\s*"([^"]+)"', TURN))
        # `attach_owner_stream` publishes the two owner frames under the names it matches on.
        self.assertIn('"server_request"', TURN)
        self.assertIn('"request.cancel"', TURN)
        published |= {"server_request", "request.cancel"}
        self.assertIn("message.start", published)
        decoder = block(CLIENT, "public static func events(frame: BotEventFrame, session: SessionID)",
                        "// MARK: - Reconnect policy")
        for name in published:
            self.assertIn(f'"{name}"', decoder,
                          f"{name} is published by the daemon but the app has no case for it")


class TheAnswerUsesTheTurnThatAsked(unittest.TestCase):
    def test_the_route_is_built_from_a_turn_id_argument(self):
        answer_url = block(CLIENT, "public static func answerURL(bot: String, turnID: String, base: URL) throws -> URL {",
                           "private static func url(bot: String")
        self.assertIn('tail: ["messages", turn, "answer"]', answer_url)
        self.assertIn("guard !turn.isEmpty else { throw BotEventsError.noTurn }", answer_url)
        self.assertIn('"/v1/bots/{profile}/messages/{turn_id}/answer"', ROUTES)

    def test_the_turn_id_is_only_ever_the_one_message_start_announced(self):
        deliver = block(CLIENT, "private func deliver(_ frame: BotEventFrame, openedAt: Date) {",
                        "private func eventsURL(bot: String) async throws -> URL {")
        self.assertIn('if frame.event == "message.start"', deliver)
        self.assertIn("liveTurnIDs[bot] = turn", deliver)
        # Nothing else writes the table: a send reply, a previous turn or a global would be a
        # different turn's id.
        writes = re.findall(r"liveTurnIDs\[[^\]]+\] = ", CLIENT)
        self.assertEqual(len(writes), 1, "exactly one assignment: in `deliver`, under `message.start`")
        self.assertIn("guard let turn = liveTurnIDs[name], !turn.isEmpty else { throw BotEventsError.noTurn }",
                      CLIENT)

    def test_the_body_is_the_response_the_apps_already_send(self):
        self.assertIn('"id": request.description', CLIENT)
        self.assertIn('"result": try Self.object(result)', CLIENT)
        self.assertIn("public func answer(_ request: ServerRequest, choice: String) async {", MODEL)
        self.assertIn("await deliver(.object([\"choice\": .string(choice)]), for: request,", MODEL)


class AWithdrawalIsNotADeny(unittest.TestCase):
    def test_request_cancel_maps_to_dismissal(self):
        cancel = block(CLIENT, 'case "request.cancel":', 'case "error":')
        self.assertIn("return [.requestCancelled(id: id, reason: body[\"reason\"]?.stringValue)]", cancel)
        self.assertNotIn(".request(", cancel, "a withdrawal must not re-open a card")

    def test_the_app_dismisses_on_that_event_without_answering(self):
        dismissal = block(MODEL, "case .requestCancelled(let id, _):",
                          "case .sessionUpdated:")
        self.assertIn("pendingRequests.removeAll { $0.id == id }", dismissal)
        # Nothing is answered and nothing is refused: a withdrawal is not a vote either way.
        self.assertNotIn("deliver(", dismissal)
        self.assertNotIn("respond(", dismissal)
        self.assertNotIn("choice:", dismissal)

    def test_the_daemon_says_withdrawal_and_not_consent(self):
        self.assertIn("request.cancel", TURN)
        self.assertIn("says nothing about consent", CLIENT,
                      "a withdrawal must not be read as a deny by either side")


class AStaleCardSaysSoInsteadOfFailing(unittest.TestCase):
    def test_409_is_the_stale_card_and_not_an_error(self):
        answer = block(CLIENT, "@discardableResult\n    public func answer(bot: String, request: ServerRequestID, result: JSONValue)",
                       "private func send(_ method: HTTPVerb")
        self.assertIn("case 409:", answer)
        self.assertIn("throw BotEventsError.notWaiting", answer)
        self.assertIn('return "that request is no longer waiting"', CLIENT)

    def test_the_model_clears_the_row_and_says_it_neutrally(self):
        deliver = block(MODEL, "private func deliver(_ result: JSONValue, for request: ServerRequest, failure: String) async {",
                        "/// The bot a `server_request` came from.")
        stale = block(deliver, "} catch BotEventsError.notWaiting {", "} catch {")
        self.assertIn("pendingRequests.removeAll { $0.id == request.id }", stale)
        self.assertIn("announceNote(BotEventsError.notWaiting.message)", stale)
        self.assertNotIn("lastSendError", stale,
                         "a stale card is a race between devices, not an error alert")


class OneBotOnePath(unittest.TestCase):
    def test_the_rule_is_written_down(self):
        self.assertIn("One bot, one path", CLIENT)
        self.assertIn("from the other path is dropped whole", MODEL)
        self.assertIn("public enum BotTurnRoute", CLIENT)

    def test_the_rule_is_enforced_before_anything_is_drawn(self):
        apply = block(MODEL, "private func apply(_ event: ClientEvent, from source: BotTurnRoute) async {",
                      "noteWireEvent(event)")
        self.assertIn("guard admits(event, from: source) else { return }", apply)
        admits = block(MODEL, "private func admits(_ event: ClientEvent, from source: BotTurnRoute) -> Bool {",
                       "// MARK: Activity")
        self.assertIn("return turnRoute(for: bot) == source", admits)
        self.assertIn(".messageDelta, .messageComplete", admits, "the transcript cases are the ones that matter")

    def test_the_route_is_the_hosts_answer_and_nothing_else(self):
        self.assertIn('url(bot: bot, base: base, tail: ["turn"])', CLIENT)
        route = block(CLIENT, "public func route(for bot: String) async throws -> BotTurnRoute {",
                      "/// `GET /v1/bots/{bot}/turn`")
        self.assertIn("case 200:\n            route = .harness", route)
        self.assertIn("case 404:\n            route = .relay", route)
        # A host that cannot answer caches nothing: the bot keeps the path it always had.
        resolve = block(MODEL, "private func resolveTurnRoute(for bot: BotID) async {",
                        "/// Point the event stream at the bot on screen")
        self.assertIn("guard let route = try? await events.route(for: bot) else { return }", resolve)

    def test_a_harness_bot_is_not_sent_to_over_the_relay(self):
        submit = block(MODEL, "private func submitTurn(sid: SessionID, text: String) async throws -> TurnDelivery {",
                       "/// Ask the host which path serves")
        # `HostRoute.send` → `.host` is the daemon's own route; the guard names the table, so a
        # capability cannot be rerouted here without the table saying so.
        self.assertIn("guard let bot = selectedBotID, case .host = path(for: .send, bot: bot),", submit)
        self.assertIn("return try await client.submit(session: sid, text: text)", submit)
        self.assertIn("_ = try await events.send(bot: bot, text: text)", submit)
        # And a harness bot's transcript is not reconciled through the engine.
        self.assertIn("if let bot = selectedBotID, turnRoute(for: bot) == .harness { return }", MODEL)


class TheRelayPathIsUntouched(unittest.TestCase):
    def test_the_socket_and_its_symbols_are_still_there(self):
        transport = (ROOT / "Sources" / "DuneKit" / "GatewayTransport.swift").read_text(encoding="utf-8")
        self.assertIn("URLSessionWebSocketTask", transport)
        self.assertIn("public actor GatewayTransport", transport)
        self.assertIn("public static let answerableServerRequests: Set<String> = [", RELAY)
        for method in ("approval", "clarify", "sudo", "secret", "vault.code", "terminal.read"):
            self.assertIn(f'"{method}"', RELAY)
        self.assertIn("private var openServerRequests: [ServerRequestID: ServerRequest] = [:]", RELAY)
        self.assertIn("openServerRequests[request.id] = serverRequest", RELAY)
        self.assertIn("case request(ServerRequest)", RELAY + (ROOT / "Sources" / "DuneKit" / "GatewayClient.swift").read_text(encoding="utf-8"))
        self.assertIn("public func submit(session: SessionID, text: String) async throws -> TurnDelivery", RELAY)

    def test_the_pending_store_is_the_one_the_cards_read(self):
        self.assertIn("@Published public private(set) var pendingRequests: [ServerRequest] = []", MODEL)
        self.assertIn("case .request(let request):", MODEL)
        self.assertIn("pendingRequests.append(request)", MODEL)

    def test_the_event_enum_was_not_forked(self):
        """One vocabulary for both paths: the SSE client yields `ClientEvent`, it does not invent one."""
        enums = set(re.findall(r"^public enum (\w+)", CLIENT, re.MULTILINE))
        self.assertEqual(enums, {"BotTurnRoute", "BotEventsError", "BotEventDecoder", "BotEventsBackoff"},
                         "a second event enum would be a second set of switches for the same wire")
        self.assertIn("-> [ClientEvent]?", CLIENT)
        self.assertIn("public nonisolated var events: AsyncStream<ClientEvent> { hub.subscribe() }", CLIENT)


class TheDocsSayHow(unittest.TestCase):
    def test_the_app_section_exists(self):
        docs = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")
        self.assertIn("## How the apps receive turns", docs)
        self.assertIn("Last-Event-ID", docs)
        self.assertIn("/messages/{turn_id}/answer", docs)
        self.assertIn("request_not_waiting", docs)


if __name__ == "__main__":
    unittest.main()
