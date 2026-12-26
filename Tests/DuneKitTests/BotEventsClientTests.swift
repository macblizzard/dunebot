import Foundation
import XCTest
@testable import DuneKit

/// The daemon's turn stream, frame by frame.
///
/// The transport is a `URLSession` byte stream, which needs a host; what is worth pinning without
/// one is the part that decides what the app draws: the `text/event-stream` grammar, the mapping
/// onto the `ClientEvent` vocabulary the transcript already uses, and the routes — one of which
/// carries the turn id in a path segment and must never be built any other way.
final class BotEventsClientTests: XCTestCase {

    private let session: SessionID = "20261130_101010_abc123"

    // MARK: - The framing

    /// Chunks land mid-line and mid-character: the parser joins bytes across chunk boundaries and
    /// decodes only a complete line, so a multi-byte character split across two reads is not a
    /// corrupted reply.
    func testAChunkBoundaryInsideACharacterIsNotAFrameBoundary() throws {
        var parser = SSEFrameParser()
        let body = "event: message.delta\ndata: {\"text\":\"héllo — ✨\"}\n\n"
        let bytes = Data(body.utf8)
        // Cut *inside* the first multi-byte character rather than at a byte count that happens to
        // be a line boundary: nothing about a frame may depend on where the network cut the body.
        let firstHigh = try XCTUnwrap(bytes.firstIndex { $0 >= 0x80 })
        let cut = Data(bytes.prefix(firstHigh + 1))
        let rest = Data(bytes[bytes.index(after: firstHigh)...])
        XCTAssertTrue(parser.append(cut).isEmpty, "half a line is not a frame")
        let frames = parser.append(rest)
        XCTAssertEqual(frames.count, 1)
        XCTAssertEqual(frames.first?.event, "message.delta")
        XCTAssertEqual(frames.first?.data, "{\"text\":\"héllo — ✨\"}")
    }

    /// `KeepAlive` writes `: keepalive` comments between turns. A parser that turned a comment into
    /// a frame would show an empty message every fifteen seconds.
    func testACommentIsNotAFrame() {
        var parser = SSEFrameParser()
        XCTAssertTrue(parser.append(Data(": keepalive\n\n".utf8)).isEmpty)
        XCTAssertEqual(parser.append(Data("data: x\n\n".utf8)).count, 1)
    }

    func testABlankLineWithoutDataDispatchesNothing() {
        var parser = SSEFrameParser()
        XCTAssertTrue(parser.append(Data("\n\n\n".utf8)).isEmpty)
        XCTAssertNil(parser.lastEventID)
    }

    func testTheIdAndRetryFieldsAreKept() {
        var parser = SSEFrameParser()
        let frames = parser.append(Data("id: 41\nretry: 2500\nevent: message.done\ndata: {}\n\n".utf8))
        XCTAssertEqual(frames.count, 1)
        XCTAssertEqual(frames.first?.id, "41")
        XCTAssertEqual(parser.lastEventID, "41", "the next dial resumes from here")
        XCTAssertEqual(parser.retryMilliseconds, 2500)
    }

    func testAnEventWithNoNameIsTheDefaultMessage() {
        var parser = SSEFrameParser()
        XCTAssertEqual(parser.append(Data("data: {}\n\n".utf8)).first?.event, "message")
    }

    /// Two frames in one chunk, and one of them with two `data:` lines — joined with a newline, per
    /// the grammar.
    func testOneChunkCanCarrySeveralFrames() {
        var parser = SSEFrameParser()
        let frames = parser.append(Data("event: a\ndata: 1\n\nevent: b\ndata: 2\ndata: 3\n\n".utf8))
        XCTAssertEqual(frames.map(\.event), ["a", "b"])
        XCTAssertEqual(frames.map(\.data), ["1", "2\n3"])
    }

    // MARK: - Frames → the events the app already draws

    func testADeltaAppendsToTheLiveBubble() {
        let events = BotEventDecoder.events(
            frame: BotEventFrame(event: "message.delta", data: "{\"text\":\"checking the release\"}"),
            session: session)
        guard case .messageDelta(let session, let text)? = events?.first else {
            return XCTFail("a delta must be the delta the transcript already appends")
        }
        XCTAssertEqual(session, self.session)
        XCTAssertEqual(text, "checking the release")
    }

    func testADoneFinalisesTheTurn() {
        let events = BotEventDecoder.events(
            frame: BotEventFrame(event: "message.done",
                                 data: "{\"text\":\"all green\",\"stop_reason\":\"end_turn\"}"),
            session: session)
        guard case .messageComplete(let session, let text)? = events?.first else {
            return XCTFail("message.done is the completion the app already finalises on")
        }
        XCTAssertEqual(session, self.session)
        XCTAssertEqual(text, "all green")
    }

    /// A turn that fails must not leave a bubble streaming forever: the daemon sends `error` and no
    /// completion, so the decoder finalises with what already streamed *after* saying why.
    func testAFailedTurnSaysWhyAndStillFinishes() {
        let events = BotEventDecoder.events(
            frame: BotEventFrame(event: "error",
                                 data: "{\"code\":\"harness_closed\",\"message\":\"the child died\"}"),
            session: session) ?? []
        XCTAssertEqual(events.count, 2)
        guard case .error(_, _, let message) = events[0] else { return XCTFail("the reason comes first") }
        XCTAssertEqual(message, "the child died")
        guard case .messageComplete = events[1] else { return XCTFail("...then the row is written") }
    }

    func testAServerRequestIsTheServerRequestTheCardsAlreadyRender() {
        let data = "{\"jsonrpc\":\"2.0\",\"id\":\"srq-9f2c1a4b77e0\",\"method\":\"approval\","
            + "\"params\":{\"prompt\":\"Run the release?\",\"kind\":\"shell\","
            + "\"choices\":[\"once\",\"deny\"],\"allow_once\":true,\"allow_permanent\":false}}"
        let events = BotEventDecoder.events(frame: BotEventFrame(event: "server_request", data: data),
                                            session: session)
        guard case .request(let request)? = events?.first else {
            return XCTFail("a server_request must arrive as the request the cards answer")
        }
        XCTAssertEqual(request.id, .string("srq-9f2c1a4b77e0"))
        XCTAssertEqual(request.method, "approval")
        XCTAssertEqual(request.params["prompt"]?.stringValue, "Run the release?")
        XCTAssertEqual(request.params["choices"], .array([.string("once"), .string("deny")]),
                       "the frame's own choices reach the card unchanged")
    }

    /// A withdrawal is a dismissal. Reading it as a deny would tell the agent the person refused,
    /// which is not what happened — the request simply expired.
    func testARequestCancelIsAWithdrawalNotADeny() {
        let data = "{\"id\":\"srq-9f2c1a4b77e0\",\"method\":\"clarify\",\"reason\":\"timed out after 300s\"}"
        let events = BotEventDecoder.events(frame: BotEventFrame(event: "request.cancel", data: data),
                                            session: session)
        guard case .requestCancelled(let id, let reason)? = events?.first else {
            return XCTFail("request.cancel must be the withdrawal the app already dismisses on")
        }
        XCTAssertEqual(id, .string("srq-9f2c1a4b77e0"))
        XCTAssertEqual(reason, "timed out after 300s")
        XCTAssertFalse(events!.contains { if case .request = $0 { return true } else { return false } },
                       "a withdrawal must never re-open or answer a card")
    }

    func testAToolUpdateBecomesAToolCard() {
        let running = BotEventDecoder.events(
            frame: BotEventFrame(event: "tool.update",
                                 data: "{\"tool_call_id\":\"c1\",\"title\":\"bash\",\"status\":\"in_progress\"}"),
            session: session)
        guard case .toolStart(_, let name, let callID, _)? = running?.first else {
            return XCTFail("a running call is a tool card")
        }
        XCTAssertEqual(name, "bash")
        XCTAssertEqual(callID, "c1")

        let done = BotEventDecoder.events(
            frame: BotEventFrame(event: "tool.update",
                                 data: "{\"tool_call_id\":\"c1\",\"title\":\"bash\",\"status\":\"completed\"}"),
            session: session)
        guard case .toolComplete(_, _, _, _, let ok, _)? = done?.first else {
            return XCTFail("a finished call closes the card")
        }
        XCTAssertTrue(ok)
    }

    func testTheFramesThatDrawNothingDrawNothing() {
        for name in ["message.start", "turn.idle", "approval", "cancel"] {
            let events = BotEventDecoder.events(
                frame: BotEventFrame(event: name, data: "{\"bot\":\"aria\",\"turn_id\":\"turn-1\"}"),
                session: session)
            XCTAssertEqual(events?.count, 0, "\(name) is not a card and not a row")
        }
    }

    func testAnUnknownFrameIsReportedRatherThanSwallowed() {
        XCTAssertNil(BotEventDecoder.events(frame: BotEventFrame(event: "message.rewritten", data: "{}"),
                                            session: session),
                     "an upgrade must not make the stream go quiet")
    }

    // MARK: - The routes

    func testTheAnswerRouteCarriesTheTurnIdInItsPath() throws {
        let base = try XCTUnwrap(URL(string: "https://host.ts.net"))
        let url = try BotEventsClient.answerURL(bot: "aria", turnID: "turn-9f2c", base: base)
        XCTAssertEqual(url.absoluteString, "https://host.ts.net/v1/bots/aria/messages/turn-9f2c/answer")
    }

    func testAnAnswerWithoutATurnHasNoRouteAtAll() {
        let base = URL(string: "https://host.ts.net")!
        XCTAssertThrowsError(try BotEventsClient.answerURL(bot: "aria", turnID: "  ", base: base)) { error in
            XCTAssertEqual(error as? BotEventsError, .noTurn)
        }
    }

    func testTheStreamAndSendRoutesAreTheOnesTheDaemonServes() throws {
        let base = try XCTUnwrap(URL(string: "https://host.ts.net"))
        XCTAssertEqual(try BotEventsClient.eventsURL(bot: "aria", base: base).absoluteString,
                       "https://host.ts.net/v1/bots/aria/events")
        XCTAssertEqual(try BotEventsClient.messagesURL(bot: "aria", base: base).absoluteString,
                       "https://host.ts.net/v1/bots/aria/messages")
        XCTAssertEqual(try BotEventsClient.statusURL(bot: "aria", base: base).absoluteString,
                       "https://host.ts.net/v1/bots/aria/turn")
    }

    func testABotKeyIsRequired() {
        let base = URL(string: "https://host.ts.net")!
        XCTAssertThrowsError(try BotEventsClient.eventsURL(bot: "  ", base: base)) { error in
            XCTAssertEqual(error as? BotEventsError, .noBot)
        }
    }

    func testTheTranscriptSessionIsTheDaemonsOwnName() {
        XCTAssertEqual(BotEventsClient.transcriptSession(for: "aria"), "harness-aria")
    }

    // MARK: - Reconnect

    func testTheReconnectLadderBacksOffAndIsCapped() {
        XCTAssertEqual(BotEventsBackoff.delay(attempt: 1), 0.5)
        XCTAssertEqual(BotEventsBackoff.delay(attempt: 2), 1)
        XCTAssertEqual(BotEventsBackoff.delay(attempt: 3), 2)
        XCTAssertEqual(BotEventsBackoff.delay(attempt: 99), BotEventsBackoff.maximum,
                       "a host that is down for an hour is asked twice a minute, not a thousand times")
        XCTAssertEqual(BotEventsBackoff.delay(attempt: 1, hint: 2), 2,
                       "the daemon's own retry: sets the base")
        XCTAssertEqual(BotEventsBackoff.delay(attempt: 1, hint: 99), BotEventsBackoff.maximum)
    }

    /// The turn id an answer is posted under is the one `message.start` announced. Nothing else is
    /// a source: not the send reply, not a previous turn, not a global.
    func testNoTurnHasBeenAnnouncedUntilAStartFrameArrives() async {
        let client = BotEventsClient(endpoint: {
            HostEndpoint(baseURL: URL(string: "https://host.ts.net")!,
                         credential: .seeded(origin: URL(string: "https://host.ts.net")!,
                                             accessToken: "t",
                                             expiresIn: 300))
        })
        let turn = await client.turnID(for: "aria")
        XCTAssertNil(turn, "nothing has started, so nothing can be answered")
        var thrown: BotEventsError?
        do {
            try await client.answer(bot: "aria", request: .string("srq-1"),
                                    result: .object(["choice": .string("once")]))
        } catch let error as BotEventsError {
            thrown = error
        } catch {
            XCTFail("unexpected error \(error)")
        }
        XCTAssertEqual(thrown, .noTurn)
    }

    /// The credential resolver deliberately does not finish on cancellation: a replaced
    /// subscription may still receive an HTTP/credential error from the earlier dial.
    private actor HeldDials {
        let entered: [XCTestExpectation]
        var next = 0
        var closed = false
        var waiting: [Int: CheckedContinuation<HostEndpoint, Error>] = [:]

        init(_ entered: [XCTestExpectation]) { self.entered = entered }

        func endpoint() async throws -> HostEndpoint {
            next += 1
            let dial = next
            guard !closed, dial <= entered.count else { throw CancellationError() }
            return try await withCheckedThrowingContinuation { continuation in
                waiting[dial] = continuation
                entered[dial - 1].fulfill()
            }
        }

        func fail(_ dial: Int, _ error: BotEventsError) {
            waiting.removeValue(forKey: dial)?.resume(throwing: error)
        }

        func finish() {
            closed = true
            let remaining = waiting
            waiting.removeAll()
            for continuation in remaining.values { continuation.resume(throwing: CancellationError()) }
        }
    }

    func testLateDialFailureCannotReleaseReplacementWaiter() async {
        let oldEntered = expectation(description: "old credential read is suspended")
        let newEntered = expectation(description: "new credential read is suspended")
        let newFinished = expectation(description: "replacement ensureStream returned")
        let earlyFinished = XCTestExpectation(description: "replacement finished before its dial")
        let held = HeldDials([oldEntered, newEntered])
        let client = BotEventsClient(endpoint: { try await held.endpoint() },
                                     sleep: { _ in throw CancellationError() })
        await client.start(bot: "old", session: "old-session")
        await fulfillment(of: [oldEntered], timeout: 3)
        let waiter = Task {
            defer { earlyFinished.fulfill(); newFinished.fulfill() }
            try await client.ensureStream(bot: "new", session: "new-session")
        }
        await fulfillment(of: [newEntered], timeout: 3)

        // The old dial fails after the new subscription has installed its waiter.
        await held.fail(1, .rejected(status: 499, detail: "old dial"))
        let early = await XCTWaiter.fulfillment(of: [earlyFinished], timeout: 0.25)
        XCTAssertEqual(early, .timedOut, "the old error must not release the new waiter's send path")

        let realError = BotEventsError.rejected(status: 503, detail: "new dial")
        await held.fail(2, realError)
        // The replacement is released by its own error (rather than hanging behind a dead dial).
        await fulfillment(of: [newFinished], timeout: 3)
        await client.stop()
        await held.finish()
        switch await waiter.result {
        case .success: XCTFail("the new dial was not open")
        case .failure(let error): XCTAssertEqual(error as? BotEventsError, realError)
        }
    }

    func testCancellingOpenWaiterReturnsBeforeTheDialFinishes() async {
        let entered = expectation(description: "credential read is suspended")
        let finished = expectation(description: "cancelled ensureStream returned")
        let held = HeldDials([entered])
        let client = BotEventsClient(endpoint: { try await held.endpoint() },
                                     sleep: { _ in throw CancellationError() })
        let waiter = Task {
            defer { finished.fulfill() }
            try await client.ensureStream(bot: "aria", session: "session")
        }
        await fulfillment(of: [entered], timeout: 3)
        waiter.cancel()
        await fulfillment(of: [finished], timeout: 3)
        // Stop afterwards: a regression in cancellation handling fails above, but cleanup
        // still releases its continuation rather than stranding the test runner.
        await client.stop()
        await held.finish()
        switch await waiter.result {
        case .success: XCTFail("the cancelled waiter must not proceed")
        case .failure(let error): XCTAssertTrue(error is CancellationError)
        }
    }
}
