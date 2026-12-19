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
