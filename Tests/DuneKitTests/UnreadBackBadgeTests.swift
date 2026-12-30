import XCTest
@testable import DuneKit

final class UnreadBackBadgeTests: XCTestCase {
    func testVisibleCountsAndCap() {
        XCTAssertNil(UnreadBackBadge.visible(0))
        XCTAssertNil(UnreadBackBadge.visible(-3))
        XCTAssertEqual(UnreadBackBadge.visible(1), "1")
        XCTAssertEqual(UnreadBackBadge.visible(9), "9")
        XCTAssertEqual(UnreadBackBadge.visible(10), "10")
        XCTAssertEqual(UnreadBackBadge.visible(99), "99")
        XCTAssertEqual(UnreadBackBadge.visible(100), "99+")
        XCTAssertEqual(UnreadBackBadge.visible(421), "99+")
    }

    func testAccessibilityKeepsExactCountAndPlainLabelAtZero() {
        XCTAssertEqual(UnreadBackBadge.accessibilityLabel(0), "Back to bots")
        XCTAssertEqual(UnreadBackBadge.accessibilityLabel(1), "Back to bots, 1 unread message")
        XCTAssertEqual(UnreadBackBadge.accessibilityLabel(3), "Back to bots, 3 unread messages")
        XCTAssertEqual(UnreadBackBadge.accessibilityLabel(100), "Back to bots, 100 unread messages")
    }
}
