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

    func testADifferentActiveCallReplacesThePhraseImmediately() {
        var reel = WorkingStepReel()
        let t0 = Date(timeIntervalSince1970: 300)
        reel.offer("running npm test", token: "call-a", at: t0)
        // A different call finishing/starting is not a phrase refresh of the same call: dwell may
        // not keep call A's completed phrase while call B is already the active representative.
        XCTAssertEqual(reel.offer("reading package.json", token: "call-b", at: t0.addingTimeInterval(0.1)), 0)
        XCTAssertEqual(reel.shown, "reading package.json")
    }

    func testAFinishedCallIsNeverHeldAsCurrent() {
        var reel = WorkingStepReel()
        let t0 = Date(timeIntervalSince1970: 200)
        reel.offer("running npm test", at: t0)
        // Nil means no tool is running this instant: the presented-tense call must clear at once,
        // not linger while the bot is thinking or writing.
        XCTAssertEqual(reel.offer(nil, at: t0.addingTimeInterval(3)), 0)
        XCTAssertNil(reel.shown)
        // A new turn's first call after the clear is accepted at once.
        XCTAssertEqual(reel.offer("searching the web", at: t0.addingTimeInterval(10)), 0)
        XCTAssertEqual(reel.shown, "searching the web")
    }

    func testWithoutAStepTheRowShowsTheStateWord() {
        // With no live call in flight the row still says what the bot is doing, so the phone's
        // fixed-height status row never collapses to face + clock with no word beside them.
        XCTAssertEqual(WorkingStatus.line(for: .working, step: nil), "Working…")
        XCTAssertEqual(WorkingStatus.line(for: .analysing, step: nil), "Analysing…")
        XCTAssertEqual(WorkingStatus.line(for: .thinking, step: "  "), "Thinking…")
        XCTAssertEqual(WorkingStatus.line(for: .reading, step: nil), "Reading…")
        XCTAssertEqual(WorkingStatus.line(for: .writing, step: nil), "Writing…")
        XCTAssertEqual(WorkingStatus.line(for: .running, step: nil), "Running code…")
        XCTAssertEqual(WorkingStatus.line(for: .searching, step: nil), "Searching…")
        XCTAssertEqual(WorkingStatus.line(for: .computer, step: nil), "Using the computer…")
        // Terminal states keep their bare word.
        XCTAssertEqual(WorkingStatus.line(for: .waiting, step: nil), WorkingStatus.phrase(for: .waiting))
        XCTAssertEqual(WorkingStatus.line(for: .blocked, step: nil), WorkingStatus.phrase(for: .blocked))
        XCTAssertEqual(WorkingStatus.line(for: .done, step: nil), WorkingStatus.phrase(for: .done))
        XCTAssertEqual(WorkingStatus.line(for: .idle, step: nil), WorkingStatus.phrase(for: .idle))
        // A live call still names itself while the bot is in any working state.
        XCTAssertEqual(WorkingStatus.line(for: .analysing, step: "running npm test"), "Running npm test…")
    }
}
