import Foundation
import XCTest
@testable import DuneUI
@testable import DuneKit

final class WorkingStatusLineTests: XCTestCase {

    func testTheStepReplacesTheBareStateWord() {
        XCTAssertEqual(WorkingStatus.line(for: .working, step: "running npm test"), "Running npm test…")
        XCTAssertEqual(WorkingStatus.line(for: .reading, step: "reading package.json"), "Reading package.json…")
        // One ellipsis, never two.
        XCTAssertEqual(WorkingStatus.line(for: .working, step: "running npm test…"), "Running npm test…")
    }

    func testAStoppedOrPausedStateWinsOverARunningStep() {
        // A tool marked running while the bot has stopped to ask, failed or finished must not
        // overwrite the state word: the state row and the live call never fight.
        XCTAssertEqual(WorkingStatus.line(for: .waiting, step: "running npm test"), WorkingStatus.phrase(for: .waiting))
        XCTAssertEqual(WorkingStatus.line(for: .blocked, step: "running npm test"), WorkingStatus.phrase(for: .blocked))
        XCTAssertEqual(WorkingStatus.line(for: .done, step: "running npm test"), WorkingStatus.phrase(for: .done))
    }

    func testAFastCallIsHeldForTheMinimumDwell() {
        var reel = WorkingStepReel()
        let t0 = Date(timeIntervalSince1970: 100)
        XCTAssertEqual(reel.offer("reading a.swift", at: t0), 0)
        XCTAssertEqual(reel.shown, "reading a.swift")
        // A faster call cannot replace it yet: it waits out the rest of the dwell.
        let wait = reel.offer("reading b.swift", at: t0.addingTimeInterval(0.25))
        XCTAssertEqual(wait, WorkingStatus.minimumDwell - 0.25, accuracy: 0.0001)
        XCTAssertEqual(reel.shown, "reading a.swift")
        // After the dwell a different call replaces it immediately.
        XCTAssertEqual(reel.offer("reading c.swift", at: t0.addingTimeInterval(1.2)), 0)
        XCTAssertEqual(reel.shown, "reading c.swift")
    }

    func testABetweenCallsGapKeepsTheLastCall() {
        var reel = WorkingStepReel()
        let t0 = Date(timeIntervalSince1970: 200)
        reel.offer("running npm test", at: t0)
        // Nil means no tool running this instant; the held call stays on the line.
        XCTAssertEqual(reel.offer(nil, at: t0.addingTimeInterval(3)), 0)
        XCTAssertEqual(reel.shown, "running npm test")
        // A new turn's first call after the terminal clear is accepted at once.
        reel.clear()
        XCTAssertNil(reel.shown)
        XCTAssertEqual(reel.offer("searching the web", at: t0.addingTimeInterval(10)), 0)
        XCTAssertEqual(reel.shown, "searching the web")
    }

    func testWithoutAStepNoStateWordIsShown() {
        // Between tool calls the row is face + clock only: no guessed "Analysing…"/"Thinking…" word
        // that would flip in and out beside the live call line.
        XCTAssertEqual(WorkingStatus.line(for: .working, step: nil), "")
        XCTAssertEqual(WorkingStatus.line(for: .analysing, step: nil), "")
        XCTAssertEqual(WorkingStatus.line(for: .thinking, step: "  "), "")
        XCTAssertEqual(WorkingStatus.line(for: .reading, step: nil), "")
        // A live call still names itself while the bot is in any working state.
        XCTAssertEqual(WorkingStatus.line(for: .analysing, step: "running npm test"), "Running npm test…")
    }
}
