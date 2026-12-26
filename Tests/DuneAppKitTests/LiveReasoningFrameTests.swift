#if canImport(Combine)
import Combine
import Foundation
import XCTest
@testable import DuneAppKit

@MainActor
final class LiveReasoningFrameTests: XCTestCase {
    private func makeModel() -> AppModel {
        AppModel(client: ScriptedHost(session: "s1"), hostName: "reasoning-test-\(UUID().uuidString)")
    }

    func testLiveFramesPublishWithoutInvalidatingTheSharedModel() async {
        let model = makeModel()
        let store = model.liveTurn
        var rootChanges = 0
        var replies: [String] = []
        var thoughts: [String] = []
        let root = model.objectWillChange.sink { _ in rootChanges += 1 }
        let reply = store.$streamingText.dropFirst().sink { replies.append($0) }
        let thought = store.$reasoningText.dropFirst().sink { thoughts.append($0) }
        defer {
            root.cancel()
            reply.cancel()
            thought.cancel()
            store.setStreamed("")
            model.resetLiveReasoning()
        }

        for _ in 0..<100 {
            store.appendStreamed("a")
            model.appendReasoning("b")
        }
        XCTAssertEqual(model.streamedText, String(repeating: "a", count: 100))
        XCTAssertTrue(replies.isEmpty)
        XCTAssertTrue(thoughts.isEmpty)
        store.flushFrame()
        store.flushFrame() // no duplicate publication on an unchanged frame
        XCTAssertEqual(replies, [String(repeating: "a", count: 100)])
        XCTAssertEqual(thoughts, [String(repeating: "b", count: 100)])
        XCTAssertEqual(model.streamingText, replies.last ?? "")
        XCTAssertEqual(model.reasoningText, thoughts.last ?? "")
        XCTAssertEqual(rootChanges, 0, "live frames must not invalidate the roster or header")
    }

    func testCommentarySealDoesNotLoseQueuedThought() async {
        let model = makeModel()
        let store = model.liveTurn
        defer {
            store.setStreamed("")
            model.resetLiveReasoning()
        }
        store.appendStreamed("reply")
        model.appendReasoning("queued")
        store.setStreamed("")
        store.flushFrame()
        XCTAssertTrue(model.streamingText.isEmpty)
        XCTAssertEqual(model.reasoningText, "queued")
        store.appendStreamed("new reply")
        model.appendReasoning("old thought")
        model.resetLiveReasoning()
        store.flushFrame()
        XCTAssertEqual(model.streamingText, "new reply")
        XCTAssertTrue(model.reasoningText.isEmpty)
    }

    func testBurstPublishesOnlyWhenDrainedAndKeepsSegmentIdentity() async {
        let model = makeModel()
        defer { model.resetLiveReasoning() }
        for _ in 0..<300 { model.appendReasoning("a") }
        XCTAssertTrue(model.reasoningText.isEmpty)
        XCTAssertTrue(model.liveTurnSteps.isEmpty)
        model.flushPendingReasoning()
        XCTAssertEqual(model.reasoningText, String(repeating: "a", count: 300))
        XCTAssertEqual(model.liveTurnSteps.count, 1)
        let id = model.liveTurnSteps.first?.id
        model.appendReasoning("b")
        model.flushPendingReasoning()
        XCTAssertEqual(model.liveTurnSteps.first?.id, id)
        XCTAssertEqual(model.reasoningText, String(repeating: "a", count: 300) + "b")
        guard case .thought(let segment)? = model.liveTurnSteps.first else {
            return XCTFail("expected a thought")
        }
        XCTAssertEqual(segment.text, model.reasoningText)
        model.flushPendingReasoning()
        XCTAssertEqual(model.liveTurnSteps.count, 1)
    }

    func testToolBoundaryDrainsPendingFragmentsBeforeAddingTool() async {
        let model = makeModel()
        defer { model.resetLiveReasoning() }
        model.appendReasoning("before ")
        model.appendReasoning("tool")
        model.noteActivityTool("call-1")
        model.appendReasoning("after")
        model.flushPendingReasoning()
        guard model.liveTurnSteps.count == 3 else { return XCTFail("expected three steps") }
        guard case .thought(let before) = model.liveTurnSteps[0],
              case .tool(let tool) = model.liveTurnSteps[1],
              case .thought(let after) = model.liveTurnSteps[2] else {
            return XCTFail("expected thought, tool, thought")
        }
        XCTAssertEqual(before.text, "before tool")
        XCTAssertEqual(tool, "call-1")
        XCTAssertEqual(after.text, "after")
        XCTAssertNotEqual(before.id, after.id)
        model.noteActivityTool("call-1")
        XCTAssertEqual(model.liveTurnSteps.count, 3)
    }

    func testResetDropsAnUnpublishedOldTurnAndEmptyHeartbeats() async {
        let model = makeModel()
        defer { model.resetLiveReasoning() }
        model.appendReasoning("old published")
        model.flushPendingReasoning()
        model.appendReasoning("old queued")
        model.resetLiveReasoning()
        model.flushPendingReasoning()
        XCTAssertTrue(model.reasoningText.isEmpty)
        XCTAssertTrue(model.liveTurnSteps.isEmpty)
        model.appendReasoning("")
        model.flushPendingReasoning()
        XCTAssertTrue(model.liveTurnSteps.isEmpty)
        model.appendReasoning("new turn")
        model.flushPendingReasoning()
        XCTAssertEqual(model.reasoningText, "new turn")
        XCTAssertEqual(model.liveTurnSteps.count, 1)
    }
}
#endif
