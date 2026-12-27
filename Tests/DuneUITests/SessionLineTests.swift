import XCTest
@testable import DuneUI

final class SessionLineTests: XCTestCase {
    func testMeasuredZeroIsDrawnWhileUnknownIsNil() {
        XCTAssertNil(SessionLine.context(used: nil, limit: 4_000_000),
                     "the host has not reported usage; no number may be invented")
        XCTAssertEqual(SessionLine.context(used: 0, limit: 4_000_000), "0/4M",
                       "a measured zero is distinct from an unreported context")
        XCTAssertEqual(SessionLine.context(used: 0, limit: nil), "0")
        XCTAssertEqual(SessionLine.unknownCount, "—")
    }

    func testGaugeClampsPastTheWindowAndKeepsOverflowExactElsewhere() {
        XCTAssertEqual(SessionLine.context(used: 5_000_000, limit: 4_000_000), "over 4M")
        XCTAssertEqual(SessionLine.context(used: 123_000, limit: nil), "123k")
        XCTAssertEqual(SessionLine.context(used: 1_048_576, limit: 1_048_576), "1M/1M")
    }
}
