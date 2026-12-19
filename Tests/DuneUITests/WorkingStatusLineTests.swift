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

    func testWithoutAStepTheActivityWordStands() {
        XCTAssertEqual(WorkingStatus.line(for: .working, step: nil), WorkingStatus.phrase(for: .working))
        XCTAssertEqual(WorkingStatus.line(for: .working, step: "  "), WorkingStatus.phrase(for: .working))
    }
}
