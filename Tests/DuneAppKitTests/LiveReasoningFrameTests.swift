#if canImport(Combine)
import Foundation
import XCTest
@testable import DuneAppKit

@MainActor
final class LiveReasoningFrameTests: XCTestCase {
    private func makeModel() -> AppModel {
        AppModel(client: ScriptedHost(session: "s1"), hostName: "reasoning-test-\(UUID().uuidString)")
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
