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

    func testWithoutAStepTheActivityWordStands() {
        XCTAssertEqual(WorkingStatus.line(for: .working, step: nil), WorkingStatus.phrase(for: .working))
        XCTAssertEqual(WorkingStatus.line(for: .working, step: "  "), WorkingStatus.phrase(for: .working))
    }
}
