import XCTest
@testable import DuneUI

final class TouchTargetMetricsTests: XCTestCase {
    func testPhoneTouchTargetIsFortyFourPoints() {
        XCTAssertEqual(Geometry.touchTarget, 44)
        XCTAssertGreaterThanOrEqual(Geometry.touchTarget, 44)
    }

    func testRosterMetricsClampAndKeepAUsableRowAtEveryScale() {
        XCTAssertEqual(BotListMetrics(scale: .nan).scale, BotListMetrics.defaultScale)
        XCTAssertEqual(BotListMetrics(scale: 0.01).scale, BotListMetrics.minScale)
        XCTAssertEqual(BotListMetrics(scale: 99).scale, BotListMetrics.maxScale)
        for scale in [0.85, 0.9, 1.0, 1.2, 1.35] {
            let metrics = BotListMetrics(scale: scale)
            XCTAssertGreaterThanOrEqual(metrics.rowHeight, 44,
                                        "a roster row must never shrink below a touch target")
            XCTAssertGreaterThan(metrics.avatar, 0)
            XCTAssertGreaterThan(metrics.nameSize, 0)
            XCTAssertGreaterThan(metrics.previewSize, 0)
        }
    }

    func testSidebarNarrowAndConversationMinimumLeaveRoomForControls() {
        XCTAssertGreaterThan(Geometry.sidebarMin, Geometry.sidebarCompact)
        XCTAssertGreaterThanOrEqual(Geometry.conversationMin, 320,
                                    "the reading column's minimum must fit a small window")
    }
}
