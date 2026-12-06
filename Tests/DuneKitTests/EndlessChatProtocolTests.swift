import Foundation
import XCTest
@testable import DuneKit

/// The daemon's turn frames, decoded into the vocabulary the transcript already draws.
///
/// The endless-chat wire contracts this file used to pin over the socket now arrive as the
/// daemon's own named SSE frames. What survives is the mapping that decides what the user sees:
/// a running tool call carries its name and input, a finished one carries its output and whether
/// it succeeded, and reasoning stays on its own stream — an empty heartbeat is not content.
final class EndlessChatProtocolTests: XCTestCase {

    private let session: SessionID = "harness-aria"

    private func events(_ event: String, _ body: String) -> [ClientEvent]? {
        BotEventDecoder.events(frame: BotEventFrame(event: event, data: body), session: session)
    }

    // MARK: Tool lifecycle

    /// A tool card's label is the call's own name, and its input is the detail the daemon sent.
    func testARunningToolCallKeepsItsNameAndInput() throws {
        let decoded = try XCTUnwrap(events("tool.update", """
        {"tool_call_id":"call-1","title":"read_file","status":"in_progress",
         "detail":"{\\"path\\":\\"/tmp/x\\"}"}
        """))
        let start = try XCTUnwrap(EventDigest.toolStarts(decoded).first)
        XCTAssertEqual(start.name, "read_file", "the card's label is the frame's `title`")
        XCTAssertEqual(start.callID, "call-1")
        XCTAssertEqual(start.input, #"{"path":"/tmp/x"}"#)
    }

    /// A finished call closes the card with the daemon's output and says whether it worked.
    func testACompletedToolCallCarriesItsOutputAndSuccess() throws {
        let decoded = try XCTUnwrap(events("tool.update", """
        {"tool_call_id":"call-1","title":"read_file","status":"completed",
         "detail":"line 1\\nline 2"}
        """))
        let completion = try XCTUnwrap(EventDigest.toolCompletions(decoded).first)
        XCTAssertEqual(completion.name, "read_file", "a completion names the tool too")
        XCTAssertEqual(completion.callID, "call-1")
        XCTAssertEqual(completion.output, "line 1\nline 2")
        XCTAssertTrue(completion.ok)
    }

    func testAFailedToolCallIsNotDrawnAsSuccess() throws {
        let decoded = try XCTUnwrap(events("tool.update", """
        {"tool_call_id":"call-2","title":"bash","status":"failed","detail":"exit 1"}
        """))
        let completion = try XCTUnwrap(EventDigest.toolCompletions(decoded).first)
        XCTAssertEqual(completion.output, "exit 1")
        XCTAssertFalse(completion.ok)
    }

    // MARK: Reasoning

    /// `message.thought` is the reasoning stream, and the daemon sends empty text while the model
    /// is still deciding. The empty heartbeat is not content and must not clear what was written.
    func testEmptyThoughtIsAHeartbeatAndNeverClearsReasoning() throws {
        XCTAssertEqual(events("message.thought", #"{"text":""}"#)?.count, 0)
        XCTAssertEqual(events("message.thought", #"{}"#)?.count, 0)

        let decoded = try XCTUnwrap(events("message.thought", #"{"text":"Vault first."}"#))
        XCTAssertEqual(EventDigest.reasoningDeltas(decoded), ["Vault first."])
        XCTAssertTrue(EventDigest.deltas(decoded).isEmpty,
                      "reasoning is not the reply: nothing may leak into the assistant stream")
    }

    // MARK: Streaming state after a resume

    /// A turn that finished while the SSE stream was down has no completion left to deliver, so a
    /// resume's `inflight` is the only authority on whether anything is still running.
    func testResumeWithNoInflightReportsNoStreamingTurn() {
        let resumed = SessionResume(
            id: "20261130_101010_01",
            entries: [TranscriptEntry(id: "harness-12", rowID: 12, role: .assistant, text: "Done.")],
            inflight: nil,
            openRequests: [])

        XCTAssertNil(resumed.inflight)
        XCTAssertFalse(resumed.isStreaming, "no inflight turn means nothing more is coming")
        XCTAssertEqual(resumed.liveText, "")
        XCTAssertEqual(resumed.entries.map(\.text), ["Done."])
    }

    /// A non-streaming inflight is a settled turn whose text was never flushed: the text is worth
    /// keeping, the spinner is not.
    func testResumeWithANonStreamingInflightKeepsTheTextAndStopsStreaming() {
        let resumed = SessionResume(
            id: "20261130_101010_01",
            entries: [],
            inflight: InflightTurn(userText: "Hi", assistantText: "Hello wor", streaming: false),
            openRequests: [])

        XCTAssertFalse(resumed.isStreaming)
        XCTAssertEqual(resumed.liveText, "Hello wor", "the partial reply survives, the streaming flag does not")
    }
}
