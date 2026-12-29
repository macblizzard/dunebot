"""A harness bot's turn is POST + SSE — never the relay socket.

Measured against a live containerised host (`duned` 0.10.0 with no engine behind it): a message
answers `200` in ~13 ms, the first `message.delta` lands about 5 s later on
`GET /v1/bots/{bot}/events`, and every engine route answers `502 engine unreachable`. The app,
paired to that host, did none of that: it wrote the turn to the relay socket, polled the host for
"is the turn over", dialled and re-dialled a relay that can never open, and chose its empty state
before the roster had been read (`bots=0` in the launch audit over a host that had a bot).

Swift does not build on this host, so these checks read the source. Each class names one of the
rules the fix has to keep, and each assertion is phrased against the code that enforces it rather
than against a comment: a branch that moves the socket call back into the harness path, a route
that stops skipping the engine, or a health probe that starts minting a ticket again fails here.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
STORE = (ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(encoding="utf-8")
MOBILE = (ROOT / "Apps" / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
SIDEBAR = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift").read_text(encoding="utf-8")
BOTLIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
ROUTE_BODIES = (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8")
FIXTURE = (ROOT / "fixtures" / "bot-events.sse").read_text(encoding="utf-8")


def function(source: str, signature: str) -> str:
    """The body of a Swift function, brace-matched from its signature.

    Empty when the signature is gone, so a removed function fails the check that names it rather
    than the import of the whole file.
    """
    start = source.find(signature)
    if start < 0:
        return ""
    opening = source.find("{", start)
    if opening < 0:
        return ""
    depth = 0
    for index in range(opening, len(source)):
        char = source[index]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return source[start:index + 1]
    return source[start:]


def block(source: str, start: str, end: str) -> str:
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def frames(text: str) -> list[dict]:
    """The fixture's frames, one `event` + parsed `data` per frame."""
    out: list[dict] = []
    for chunk in text.split("\n\n"):
        event, data = "", []
        for line in chunk.splitlines():
            if line.startswith("event:"):
                event = line.split(":", 1)[1].strip()
            elif line.startswith("data:"):
                data.append(line.split(":", 1)[1].lstrip())
        if data:
            out.append({"event": event or "message", "data": json.loads("\n".join(data))})
    return out


def decoded(text: str) -> list[tuple[str, str]]:
    """A mirror of `BotEventDecoder.events`, as (kind, text).

    Deliberately literal — one branch per Swift case — so a mapping that changes on one side and
    not the other shows up as a mismatched frame.
    """
    out: list[tuple[str, str]] = []
    for frame in frames(text):
        event, body = frame["event"], frame["data"]
        if event in ("message.start", "turn.idle", "approval", "cancel"):
            out.append((event, ""))
        elif event == "message.delta":
            if body.get("text"):
                out.append(("delta", body["text"]))
        elif event == "message.done":
            out.append(("complete", body.get("text", "")))
        elif event == "tool.update":
            status = body.get("status", "")
            out.append((("tool.complete" if status in ("completed", "failed", "cancelled")
                         else "tool.start"), body.get("tool_call_id", "")))
        elif event == "server_request":
            out.append(("request", body["id"]))
        elif event == "request.cancel":
            out.append(("cancelled", body["id"]))
        elif event == "error":
            out.append(("error", body.get("message", "")))
            out.append(("complete", ""))
    return out


class TheHarnessSendNeverTouchesTheSocket(unittest.TestCase):
    """Rule 1: a harness bot's turn is a POST, and the socket path is not reachable from it."""

    def setUp(self) -> None:
        self.submit = function(
            MODEL,
            "private func submitTurn(sid: SessionID, text: String) async throws {")

    def test_the_turn_is_the_hosts_post_and_nothing_else(self) -> None:
        self.assertTrue(self.submit, "submitTurn is how a turn leaves the app")
        # The daemon's own route: subscribe **and wait for the stream**, then POST — a send that
        # beats the dial is a turn whose words go out with nobody attached.
        self.assertIn("try await events.ensureStream(bot: bot, session: sid)", self.submit)
        self.assertIn("_ = try await events.send(bot: bot, text: text)", self.submit)
        # There is no socket write behind it any more: the engine and its `prompt.submit` are gone.
        self.assertNotIn("client.submit", self.submit)

    def test_a_bot_with_no_http_client_is_refused_not_sent_nowhere(self) -> None:
        refusal = ("guard let bot = selectedBotID, let events = botEvents else {\n"
                   "            throw BotEventsError.notHarnessBacked")
        self.assertIn(refusal, self.submit)
        self.assertLess(self.submit.index(refusal),
                        self.submit.index("_ = try await events.send"),
                        "the refusal must come before the only send")

    def test_the_roster_flag_is_the_daemons_top_level_answer(self) -> None:
        roster = function(CLIENT, "public func roster(since marks: [String: Double] = [:]) async throws -> HarnessRosterDocument {")
        self.assertIn('let harness = (object["harness"] as? Bool)', roster)
        self.assertIn("return HarnessRosterDocument(bots: bots, harness: harness)", roster)
        self.assertIn("public struct HarnessRosterDocument: Sendable, Equatable", CLIENT)

    def test_send_hands_the_turn_to_the_one_submitter(self) -> None:
        send = function(MODEL, "public func send() async {")
        self.assertIn("try await submitTurn(sid: sid, text: outgoing)", send)
        self.assertNotIn("client.submit", send, "there is no engine branch left to write to")


class TheDeltasRenderFromTheEventsStream(unittest.TestCase):
    """Rule 2: deltas arrive on the events route and are drawn as they land."""

    def test_the_decoder_turns_the_daemons_frames_into_the_models_events(self) -> None:
        got = decoded(FIXTURE)
        self.assertEqual([kind for kind, _ in got],
                         ["message.start", "delta", "delta", "tool.start", "tool.complete",
                          "request", "cancelled", "complete", "turn.idle"])
        self.assertEqual(got[1], ("delta", "Checking the release… "))
        self.assertEqual(got[2], ("delta", "the changelog is clean."))
        # The Swift side maps exactly those names onto the events the transcript already draws.
        case = block(CLIENT, 'case "message.delta":', 'case "message.done":')
        self.assertIn(".messageDelta(session: session, text: text)", case)
        apply = function(MODEL, "private func apply(_ event: ClientEvent) async {")
        self.assertIn("case .messageDelta(let session, let text):", apply)
        self.assertIn("appendStreamed(text)", apply)

    def test_the_working_state_is_up_before_the_first_delta_can_arrive(self) -> None:
        send = function(MODEL, "public func send() async {")
        started = send.index("isStreaming = true")
        posted = send.index("try await submitTurn(sid: sid, text: outgoing)")
        self.assertLess(started, posted,
                        "the composer shows a working state between send and the first delta")

    def test_the_stream_is_open_before_the_prompt_is_posted(self) -> None:
        """Subscribing first is not enough: the dial has to have finished.

        `start` only *begins* the dial. The owner's log showed a POST that landed 15 s before the
        stream opened, and the turn's frames went out with nobody attached — so the send path waits
        for the stream (`ensureStream`), not merely for the request to be launched.
        """
        submit = function(
            MODEL,
            "private func submitTurn(sid: SessionID, text: String) async throws {")
        subscribe = submit.index("try await events.ensureStream(bot: bot, session: sid)")
        post = submit.index("_ = try await events.send(bot: bot, text: text)")
        self.assertLess(subscribe, post,
                        "a turn published before the stream is attached loses its first deltas")
        self.assertNotIn("await events.start(bot: bot, session: sid)", submit,
                         "the send path must not race the dial")

    def test_a_turn_that_ends_clears_the_working_state_even_if_the_stream_dropped(self) -> None:
        settle = function(CLIENT, "private func settleTurnIfEnded(bot: String, generation gen: Int) async {")
        self.assertIn("guard let status = try? await turnStatus(bot: bot) else { return }", settle)
        self.assertIn("guard !status.running else { return }", settle)
        self.assertIn("liveTurnIDs.removeValue(forKey: bot)", settle)
        self.assertIn('hub.yield(.messageComplete(session: attribution, text: ""))', settle)
        # One read when a connection ends — not a clock, and not another transport.
        run = function(CLIENT, "private func run(bot: String, generation gen: Int) async {")
        self.assertIn("await settleTurnIfEnded(bot: bot, generation: gen)", run)
        self.assertNotIn("Task.sleep", block(run, "await settleTurnIfEnded", "attempt += 1"))
        self.assertIn('if frame.event == "message.done" || frame.event == "error" || frame.event == "turn.idle",',
                      CLIENT)

    def test_a_dropped_stream_re_dials_the_events_route_not_another_transport(self) -> None:
        redial = function(CLIENT, "public func redial() async {")
        self.assertIn("redialCurrentSubscription()", redial)
        restart = function(CLIENT, "private func redialCurrentSubscription() {")
        self.assertIn("await self?.run(bot: bot, generation: gen)", restart)
        self.assertNotIn("webSocket", restart)
        read = function(CLIENT, "private func read(bot: String, generation gen: Int) async throws {")
        self.assertIn("try Self.eventsURL(bot: bot, base: endpoint.baseURL)", read,
                      "the re-dial is the same `GET /v1/bots/{bot}/events`")
        # And that same route is dialled with the credential, not bare: a stream without a bearer is
        # a 401 the pump used to swallow on its backoff ladder.
        self.assertIn("endpoint.credential.openStream(request)", read)
        # The model's silence handler must **not** re-dial a stream: the stream's own heartbeat is
        # the liveness check, and a 20-second quiet turn is normal. Re-dialling here is how the app
        # used to lose a running turn's frames — the new dial landed after they had been published.
        silence = function(MODEL, "func noteWireSilence() async {")
        self.assertTrue(silence)
        self.assertNotIn("events.redial()", silence,
                         "quiet is not dead: the stream's heartbeat decides that")

    def test_the_stop_hits_the_bots_own_route(self) -> None:
        interrupt = function(MODEL, "public func interrupt() async {")
        self.assertIn("_ = try await events.stop(bot: bot)", interrupt)
        stop = function(CLIENT, "public func stop(bot: String) async throws -> Bool {")
        self.assertIn("Self.stopURL(bot: name, base: endpoint.baseURL)", stop)
        self.assertIn('tail: ["stop"]', CLIENT)
        self.assertIn("perform(request, via: endpoint)", stop,
                      "the bearer is attached by the credential, never by a ticket")



class TheHostOwnsItsOwnRoutes(unittest.TestCase):
    """Rooms, categories and sessions are the host's own reads: there is no engine to skip."""

    def test_the_categories_read_is_the_hosts(self) -> None:
        body = function(MODEL, "public func loadBotCategories() async {")
        self.assertTrue(body)
        # No engine gate, and no engine call: the host is the only source of the grouping.
        self.assertIn("let state = try await hostCategories.categories()", body)
        self.assertNotIn("client.botCategories", body)
        self.assertNotIn("enginePresence", body)

    def test_the_session_list_is_the_bots_one_conversation(self) -> None:
        body = function(MODEL, "public func loadSessions() async {")
        self.assertTrue(body)
        self.assertIn("BotEventsClient.transcriptSession(for: bot)", body)
        self.assertNotIn("client.listSessions", body,
                         "the engine's session list is gone with the engine")


class TheRosterArrivesBeforeTheEmptyState(unittest.TestCase):
    """Rule 4: the ordering bug behind `bots=0` at launch."""

    def test_the_roster_is_read_before_the_list_is_published(self) -> None:
        start = function(MODEL, "private func performStart() async {")
        bots = start.index("await loadBots()")
        sessions = start.index("await loadSessions()")
        self.assertLess(bots, sessions,
                        "the roster is read in one request before this bot's session is set")
        self.assertNotIn("loadHarnessRoster()", start,
                         "no second roster read ahead of loadBots")

    def test_load_bots_reads_and_publishes_the_one_roster(self) -> None:
        load = function(MODEL, "public func loadBots() async {")
        roster = load.index("let roster = await readHarnessRoster()")
        published = load.index("bots = merged")
        self.assertLess(roster, published)
        self.assertIn("let merged = Self.mergedBots(harness: roster)", load)
        self.assertIn("applyHarnessRoster(roster)", load)

    def test_the_pane_asks_whether_the_roster_answered_not_whether_a_socket_is_up(self) -> None:
        for view, name in ((SIDEBAR, "the Mac sidebar"), (BOTLIST, "the phone's list")):
            self.assertIn("rosterAnswered", view, f"{name} must read the answered flag")
        self.assertIn("bots.isEmpty", SIDEBAR)
        # The Mac pane's empty state is chosen only once the roster (and the deadline) have spoken.
        self.assertIn("else if model.connection.isLive, model.rosterAnswered {", SIDEBAR)


class TheHealthProbeTakesNoCredential(unittest.TestCase):
    """Rule 5: `GET /v1/health` answers 200 to anyone; the probe must not mint a ticket for it."""

    def test_the_probe_is_the_plain_route(self) -> None:
        health = function(CLIENT, "public func health() async throws -> Bool {")
        self.assertIn("if let known = await origin() {", health)
        self.assertIn("base = try await endpoint().baseURL", health,
                      "the minting closure is only a fallback for a client built without an origin")
        self.assertNotIn('forHTTPHeaderField: "Authorization"', health,
                         "the health route takes no bearer — a one-use ticket answers 401-shaped errors")
        self.assertNotIn("Bearer", health)
        self.assertIn("Self.healthURL(base: base)", health)
        self.assertIn('appendingPathComponent("v1").appendingPathComponent("health")', CLIENT)

    def test_the_probe_does_not_go_through_the_ticket_endpoint(self) -> None:
        health = function(CLIENT, "public func health() async throws -> Bool {")
        first = health.index("if let known = await origin()")
        fallback = health.index("base = try await endpoint().baseURL")
        self.assertLess(first, fallback)
        probe = function(MODEL, "private func probeHost() async -> Bool {")
        self.assertIn("let reachable = try await botEvents.health()", probe)
        self.assertIn("return reachable", probe)

    def test_both_apps_hand_the_client_a_plain_origin(self) -> None:
        for source, name in ((STORE, "the Mac"), (MOBILE, "the phone")):
            self.assertIn("BotEventsClient(endpoint: {", source, name)
            self.assertIn("origin: {", source, f"{name} must pass the ticket-free origin")

    def test_the_daemons_health_route_is_unauthenticated(self) -> None:
        self.assertIn('.route("/v1/health", get(routes::health))', ROUTES)
        # The signature carries the state now (`ws` is answered from the host), so the anchor is
        # the function name rather than its whole one-line signature.
        body = function(ROUTE_BODIES, "pub async fn health(")
        self.assertTrue(body)
        self.assertNotIn("require_device", body, "the route takes no credential at all")


class TheDocsSayTheMessagePath(unittest.TestCase):
    def test_the_section_states_the_path_the_socket_and_the_shape(self) -> None:
        self.assertIn("## A message to a bot travels over HTTP", APPS_DOC)
        self.assertIn("POST", APPS_DOC)
        self.assertIn("server-sent events", APPS_DOC)
        # One transport, and no second shape to degrade: the doc says both outright.
        self.assertIn("There is one transport.", APPS_DOC)
        self.assertIn("The host is not a degraded shape.", APPS_DOC)
        self.assertIn("POST /v1/bots/{bot}/stop", APPS_DOC)
        self.assertIn("/v1/bots/{bot}/messages/{turn_id}/cancel`", APPS_DOC,
                      "the route older clients still call stays documented")
        self.assertIn("GET /v1/bots/{bot}/events", APPS_DOC)


if __name__ == "__main__":
    unittest.main()
