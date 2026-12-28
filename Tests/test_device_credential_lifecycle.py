"""The device credential: pair once, refresh every few minutes, and never present a ticket.

The owner's report, in order:

* a chat message was answered minutes late, and about five minutes after pairing every call started
  failing with `GET /v1/bots failed: the host refused the device token (502)`;
* five minutes is the access token's whole life (`ACCESS_TTL_SECONDS` in `duned/src/main.rs`), and
  the app never asked for one — it minted a **30-second single-use `ws_ticket`** per request and sent
  that as the bearer, which the daemon happens to accept (`require_device` redeems tickets), so the
  first call worked and anything that reused the value did not;
* a harness turn's words never arrived: `GET /v1/bots/{bot}/events` was dialled **without an
  Authorization header at all** (`BotEventsClient.read`), the daemon answered 401 (`require_device`,
  `duned/src/harness_turn.rs`), and the pump swallowed it and backed off — which the app then
  reported as "no socket event for 52s", blaming a wire the harness turn never used.

Swift does not build on this host, so these are source guards: they pin the credential's shape, the
one-retry rule, the absence of a ticket anywhere near an `Authorization` header, and the incremental
read of the events stream. They fail if any of that drifts back.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SOURCES = ROOT / "Sources"
APPS = ROOT / "Apps"
CREDENTIAL = (SOURCES / "DuneKit" / "HostCredential.swift").read_text(encoding="utf-8")
CLIENT = (SOURCES / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (SOURCES / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
STORE = (APPS / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(encoding="utf-8")
ADDRESS = (APPS / "DuneMac" / "Pairing" / "PairingAddress.swift").read_text(encoding="utf-8")
ENV = (APPS / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8")
HARNESS = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (`test_harness_only_apps.py`)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def swift_files() -> list[pathlib.Path]:
    return sorted(list(SOURCES.rglob("*.swift")) + list(APPS.rglob("*.swift")))


class TheContractIsTheHosts(unittest.TestCase):
    """What the daemon says, read from the daemon."""

    def test_pairing_no_longer_answers_a_pair(self):
        self.assertNotIn("pub async fn pair_claim(", ROUTES)
        gone = block(ROUTES, "pub async fn pairing_removed()", "pub async fn token(")
        self.assertIn("StatusCode::GONE", gone)
        self.assertIn("crate::pairing::REMOVED", gone)

    def test_the_token_route_answers_an_access_token_and_a_ticket(self):
        token = block(ROUTES, "pub async fn token(", "pub async fn devices(")
        self.assertIn('"access_token": access', token)
        self.assertIn('"ws_ticket": ticket', token)
        self.assertIn('"expires_in": st.tickets.access_ttl()', token)
        # 300 seconds, from the daemon's own constant.
        self.assertIn("const ACCESS_TTL_SECONDS: f64 = 300.0", MAIN)
        self.assertIn("const TICKET_TTL_SECONDS: f64 = 30.0", MAIN)

    def test_a_ticket_is_declared_single_use(self):
        auth = (ROOT / "duned" / "src" / "auth.rs").read_text(encoding="utf-8")
        self.assertIn("pub fn consume_ticket(&self, ticket: &str) -> Option<String> {", auth)
        self.assertIn("t.remove(ticket)", auth, "redeeming a ticket removes it")

    def test_the_events_route_requires_a_device_token(self):
        events = block(HARNESS, "pub async fn events(", "Sse::new(stream)")
        self.assertIn("require_device(&st, &headers)?", events,
                      "a stream dialled without a bearer is a 401, not a silent stream")


class AccessTokenRefreshedFromRefreshToken(unittest.TestCase):
    def test_the_pair_is_what_is_stored_and_posted(self):
        self.assertIn("public struct Pair: Sendable, Equatable, Codable {", CREDENTIAL)
        self.assertIn('case deviceID = "device_id"', CREDENTIAL)
        self.assertIn('case refreshToken = "refresh_token"', CREDENTIAL)
        body = block(CREDENTIAL, "private struct TokenBody: Encodable {", "/// `access_token` and `expires_in` only.")
        self.assertIn('case deviceID = "device_id"', body)
        self.assertIn('case refreshToken = "refresh_token"', body)
        mint = block(CREDENTIAL, "private func mint() async throws -> String {", "// MARK: Requests")
        self.assertIn("origin.appendingPathComponent(\"v1/token\")", mint)
        self.assertIn("TokenBody(deviceID: pair.deviceID,", mint)
        self.assertIn("refreshToken: pair.refreshToken)", mint)

    def test_the_token_is_minted_from_expires_in_not_assumed(self):
        self.assertIn('case accessToken = "access_token"', CREDENTIAL)
        self.assertIn('case expiresIn = "expires_in"', CREDENTIAL)
        self.assertIn("accessToken = decoded.accessToken", CREDENTIAL)
        self.assertIn("expiresAt = now().addingTimeInterval(decoded.expiresIn ?? 0)", CREDENTIAL)
        # No `expires_in` must read as "already due", never as "never expires".
        self.assertIn("decoded.expiresIn ?? 0", CREDENTIAL)

    def test_one_token_is_fetched_at_start_and_refreshed_before_it_dies(self):
        self.assertIn("public static let refreshLeeway: TimeInterval = 30", CREDENTIAL)
        bearer = block(CREDENTIAL, "public func bearer() async throws -> String {", "/// `POST /v1/token`")
        self.assertIn("expiresAt.timeIntervalSince(now()) > leeway", bearer,
                      "a token inside the 30 s window is refreshed, not used")
        self.assertIn("return try await refresh(force: false)", bearer,
                      "no token in hand is a mint, not an empty bearer")
        # Two callers asking at once share one mint: no thundering herd of /v1/token.
        self.assertIn("if let minting { return try await minting.value }", CREDENTIAL)

    def test_the_app_holds_one_credential_per_host(self):
        self.assertIn("public actor HostCredentials {", CREDENTIAL)
        self.assertIn("public func credential(origin: URL,", CREDENTIAL)
        # The Mac keeps it beside the pairing; the phone keeps the registry.
        self.assertIn("@Published private(set) var credential: HostCredential? = nil", STORE)
        self.assertIn("private let credentials: HostCredentials", ENV)
        self.assertIn("let credentials = HostCredentials()", ENV)


class RefreshOnUnauthorizedRetriesOnce(unittest.TestCase):
    def test_a_401_or_403_refreshes_once_and_retries_once(self):
        send = block(CREDENTIAL, "public func send(_ request: URLRequest) async throws -> (data: Data, http: HTTPURLResponse) {",
                     "private func sendOnce(")
        self.assertIn("guard first.http.statusCode == 401 || first.http.statusCode == 403 else { return first }", send)
        self.assertIn("_ = try await refresh(force: true)", send)
        self.assertIn("return try await sendOnce(request)", send)
        # Exactly one retry: two sends in the method, and no loop around them.
        self.assertEqual(send.count("sendOnce(request)"), 2, "one attempt, one retry — never a loop")
        self.assertNotIn("while", send)
        self.assertNotIn("repeat {", send)

    def test_the_stream_gets_the_same_rule_at_dial_time(self):
        open_stream = block(CREDENTIAL, "public func openStream(_ request: URLRequest)",
                            "private func streamOnce(")
        self.assertIn("guard first.http.statusCode == 401 || first.http.statusCode == 403 else { return first }",
                      open_stream)
        self.assertIn("_ = try await refresh(force: true)", open_stream)
        self.assertIn("return try await streamOnce(request)", open_stream)
        self.assertEqual(open_stream.count("streamOnce(request)"), 2, "one dial, one retry")

    def test_the_forced_refresh_ignores_the_cached_expiry(self):
        refresh = block(CREDENTIAL, "public func refresh(force: Bool) async throws -> String {", "private func mint()")
        self.assertIn("if !force, let accessToken, let expiresAt, expiresAt.timeIntervalSince(now()) > leeway {", refresh,
                      "`force` is the 401 path: the host's clock wins over this one")


class NoTicketIsEverABearer(unittest.TestCase):
    """A `ws_ticket` is a socket's credential: 30 s, one use, and spent by the request that carries it."""

    def test_the_credential_never_decodes_a_ws_ticket(self):
        response = block(CREDENTIAL, "private struct TokenResponse: Decodable {", "/// FastAPI and axum both answer")
        self.assertNotIn("ws_ticket", response)
        self.assertIn("`ws_ticket` is deliberately **not** decoded", CREDENTIAL)

    def test_no_api_client_writes_a_bearer_by_hand(self):
        # `HostCredential` attaches it, so no call site can choose the wrong value.
        self.assertIn('authorized.setValue("Bearer \\(bearer)"', CREDENTIAL)
        for name in ("BotEventsClient.swift", "BotComputer.swift", "WorkspaceBrowser.swift",
                     "EndlessSessionPointer.swift", "AttachmentFiles.swift", "ClientLogUpload.swift",
                     "HostUpdate.swift"):
            source = (SOURCES / "DuneKit" / name).read_text(encoding="utf-8")
            self.assertNotIn('"Bearer \\(endpoint.ticket)"', source, name)
            self.assertNotIn("ws_ticket", source.replace("`ws_ticket`", ""), name)

    def test_a_ticket_interpolation_only_survives_on_the_voice_routes(self):
        # The two voice routes consume tickets by contract (`duned/src/voice.rs` → `require_device`).
        allowed = {
            "Apps/DuneMobile/Networking/VoiceService.swift",
            "Apps/DuneMac/Conversation/MacVoiceController.swift",
        }
        offenders = []
        for path in swift_files():
            text = path.read_text(encoding="utf-8")
            for match in re.finditer(r'"Bearer \\?\(([^)]*)\)', text):
                expression = match.group(1)
                if "ticket" in expression.lower() or "wsTicket" in expression:
                    relative = str(path.relative_to(ROOT))
                    if relative not in allowed:
                        offenders.append(f"{relative}: {expression}")
        self.assertEqual(offenders, [], "a ticket found its way onto an API bearer")

    def test_the_socket_is_the_only_ticket_caller(self):
        # `mintedTicket()` is gone: the socket path is named for what it mints.
        self.assertIn("func socketTicket() async throws -> String {", ADDRESS)
        self.assertNotIn("func mintedTicket()", ADDRESS)
        self.assertIn("static func ticket(origin: URL, deviceID: String, refreshToken: String)",
                      (ROOT / "Sources" / "DuneKit" / "GenUIBlocks.swift").read_text(encoding="utf-8"))


class EventsStreamConsumedIncrementally(unittest.TestCase):
    def test_the_read_is_a_byte_loop_not_a_buffered_body(self):
        read = block(CLIENT, "private func read(bot: String, generation gen: Int) async throws {", "/// The 20-second line")
        self.assertIn("endpoint.credential.openStream(request)", read)
        self.assertIn("for try await byte in bytes {", read)
        self.assertNotIn("try await session.data(for:", read,
                         "`data(for:)` buffers the whole turn before drawing it")
        self.assertNotIn("session.bytes(for:", read, "the dial goes through the credential, which attaches the token")

    def test_the_dial_carries_the_access_token(self):
        stream_once = block(CREDENTIAL, "private func streamOnce(", "// MARK: Bodies")
        self.assertIn("setValue(\"Bearer \\(bearer)\"", stream_once)
        self.assertIn("session.bytes(for: authorized)", stream_once)

    def test_each_frame_is_delivered_as_it_lands(self):
        read = block(CLIENT, "private func read(bot: String, generation gen: Int) async throws {", "/// The 20-second line")
        self.assertIn("deliver(frame, openedAt: openedAt)", read)
        self.assertIn("line.removeAll(keepingCapacity: true)", read)

    def test_the_first_delta_is_timed_and_logged(self):
        deliver = block(CLIENT, "private func deliver(_ frame: BotEventFrame, openedAt: Date) {", "private static func milliseconds")
        self.assertIn('frame.event == "message.delta", firstDeltaAt == nil', deliver)
        self.assertIn('"first delta for \\(subscribed ?? "?") after "', deliver)
        self.assertIn("turnStartedAt ?? openedAt", deliver, "the clock starts at message.start, or at the dial")

    def test_a_stream_with_nothing_on_it_names_the_route_and_keeps_working(self):
        self.assertIn("public static let quietStreamThreshold: TimeInterval = 20", CLIENT)
        quiet = block(CLIENT, "private func noteQuietStream(bot: String, generation gen: Int) {", "/// One frame, into the model")
        self.assertIn("guard gen == generation, subscribed == bot, streamOpen, streamFrames == 0", quiet)
        self.assertIn("GET /v1/bots/\\(bot)/events has carried no complete event frame for", quiet)
        self.assertIn("quiet-stream notice only", quiet)
        self.assertIn("GET /v1/bots/\\(bot)/turn is the turn-state check", quiet)
        self.assertIn("no socket fallback", quiet)
        # And the model's own stall handler measures the events route itself — the line "no socket
        # event for 52s" over an HTTP stream was the false report. It does **not** re-dial from that
        # clock: a quiet harness stream is normal, and the re-dial it used to do is what lost a
        # running turn's frames.
        silence = block(MODEL, "func noteWireSilence() async {", "// MARK: Sessions")
        self.assertIn("guard let bot = selectedBotID else { return }", silence)
        self.assertIn("GET /v1/bots/\\(bot)/events", silence)
        self.assertIn("quiet-stream notice only", silence)
        self.assertIn("GET /v1/bots/\\(bot)/turn", silence)
        self.assertNotIn("await events.redial()", silence,
                         "quiet is not dead: only a missing heartbeat re-dials the stream")
        self.assertLess(silence.index("if !silenceReported {"),
                        silence.index("quiet-stream notice only;"),
                        "the note is one per stall, and it names the route")

    def test_a_refused_stream_is_named_once(self):
        read = block(CLIENT, "private func read(bot: String, generation gen: Int) async throws {", "/// The 20-second line")
        self.assertIn("the turn stream is not open", read)
        self.assertIn("throw BotEventsError.rejected(status: http.statusCode, detail: nil)", read)


class FirstDeltaRendersBeforeTheTurnEnds(unittest.TestCase):
    def test_a_delta_writes_into_the_transcript_as_it_arrives(self):
        delta = block(MODEL, "case .messageDelta(let session, let text):", "case .thinkingDelta")
        self.assertIn("appendStreamed(text)", delta, "each delta is appended as it lands")
        self.assertIn("isStreaming = true", delta)

    def test_working_is_set_before_the_post_not_after_the_answer(self):
        send = block(MODEL, '        if !isMidTurn {\n            setStreamed("")', "} catch {")
        self.assertIn("isStreaming = true", send)
        self.assertIn("runningSessions.insert(sid)", send)
        self.assertIn("submitTurn(sid: sid, text: outgoing)", send,
                      "the state is up before the POST, which is the only way it can be up during it")
        self.assertLess(send.index("runningSessions.insert(sid)"),
                        send.index("submitTurn(sid: sid, text: outgoing)"),
                        "working first, then the POST")

    def test_an_error_clears_the_working_state_for_the_turn_it_names(self):
        error = block(MODEL, "case .error(let session, _, let message):", "case .unknown:")
        self.assertIn("isStreaming = false", error)
        self.assertIn("runningSessions.remove(named)", error)


class ARefusedRefreshAsksForPairing(unittest.TestCase):
    def test_a_refused_refresh_is_terminal(self):
        mint = block(CREDENTIAL, "private func mint() async throws -> String {", "// MARK: Requests")
        self.assertIn("if http.statusCode == 401 || http.statusCode == 403 {", mint)
        self.assertIn("markNeedsPairing()", mint)
        self.assertIn("throw Failure.refused(status: http.statusCode, detail: detail)", mint)
        # A 5xx through a proxy is not a refusal: it must not unpair the device.
        self.assertIn("// 429/5xx/502 through a proxy: the host could not answer", mint)

    def test_a_dead_pairing_stops_asking(self):
        bearer = block(CREDENTIAL, "public func bearer() async throws -> String {", "/// `POST /v1/token`")
        self.assertIn("if case .needsPairing(let why) = state { throw Failure.needsPairing(why) }", bearer,
                      "a latched refusal must not reach the network")
        refresh = block(CREDENTIAL, "public func refresh(force: Bool) async throws -> String {", "private func mint()")
        self.assertLess(refresh.index("if case .needsPairing"),
                        refresh.index("if !force,"),
                        "the refusal is checked before any mint is attempted")

    def test_the_message_is_one_sentence_and_names_the_cure(self):
        self.assertIn('"The host no longer accepts this device\'s refresh token. Sign in again', CREDENTIAL)
        self.assertIn("public var asksForPairing: Bool {", CREDENTIAL)

    def test_the_legacy_record_is_recognised_not_reused(self):
        self.assertIn("struct PairingAddress: Equatable, Sendable, Codable {", ADDRESS)
        self.assertIn('case legacyToken = "token"', ADDRESS, "the old record's key is still readable")
        self.assertIn("var isLegacyTicketBearer: Bool { isTicketOnly }", ADDRESS)
        self.assertIn("init(from decoder: Decoder) throws {", ADDRESS)
        # Stored, saved and looked up by the new names, which is the persistence contract.
        self.assertIn("try container.encode(refreshToken, forKey: .refreshToken)", ADDRESS)
        restore = block(STORE, "if let saved = store.savedAddress() {", "} else {")
        # `makeCredential(for:)` is the same call with one addition: the closure that signs the app
        # out when an **account** session is refused. A legacy ticket record still answers nil here,
        # which is what this test is about (`credentialRefusal` below).
        self.assertIn("let restored = try? saved.credential()", restore)
        self.assertIn("credentialRefusal = restored == nil && !saved.isAccount ? PairingMigration.legacyMessage : nil",
                      restore)
        self.assertIn("asking for a sign-in once instead of dialling it", restore)

    def test_a_legacy_record_cannot_produce_a_credential(self):
        # The account case is checked first (it holds a session, not a pair); a ticket-only record
        # falls through to the guard that refuses it.
        credential = block(ADDRESS, "func credential(session: URLSession = .shared)",
                           "/// The source this record")
        self.assertIn("if let account {", credential)
        self.assertIn("guard !isTicketOnly, !refreshToken.isEmpty else {", credential)
        self.assertIn("throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)", credential)


class TheDocsSayWhatHappens(unittest.TestCase):
    def test_the_credential_lifecycle_is_written_down(self):
        self.assertIn("### Devices paired before this change", DOCS)
        self.assertIn("`{device_id, refresh_token}` pair", DOCS)
        self.assertIn("300 seconds", DOCS)
        self.assertIn("refreshes **once** and retries the same request exactly once", DOCS)
        self.assertIn("never an API bearer", DOCS)
        self.assertIn("410 Gone", DOCS)
        self.assertIn("asks for a sign-in", DOCS)


if __name__ == "__main__":
    unittest.main()
