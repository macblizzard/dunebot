import Foundation
import XCTest
@testable import DuneAppKit
import DuneKit

/// The pure half of reply notifications: who deserves a banner, what the badge reads, and what a
/// banner says. Runs on Linux in the scratch package, which is the only place these decisions can
/// be proven without a device.
final class ReplyNotificationPolicyTests: XCTestCase {

    func testDeliversForABotThatIsNotOnScreen() {
        XCTAssertTrue(ReplyNotificationPolicy.shouldDeliver(botID: "cody",
                                                            visibleBotID: nil,
                                                            enabled: true,
                                                            muted: []))
        XCTAssertTrue(ReplyNotificationPolicy.shouldDeliver(botID: "cody",
                                                            visibleBotID: "fino",
                                                            enabled: true,
                                                            muted: []))
    }

    func testDoesNotDeliverForTheBotOnScreen() {
        // "Not currently reading" is literal: the open transcript has already said it.
        XCTAssertFalse(ReplyNotificationPolicy.shouldDeliver(botID: "cody",
                                                             visibleBotID: "cody",
                                                             enabled: true,
                                                             muted: []))
    }

    func testDoesNotDeliverWhenTurnedOffOrQuieted() {
        XCTAssertFalse(ReplyNotificationPolicy.shouldDeliver(botID: "cody",
                                                             visibleBotID: nil,
                                                             enabled: false,
                                                             muted: []))
        XCTAssertFalse(ReplyNotificationPolicy.shouldDeliver(botID: "cody",
                                                             visibleBotID: nil,
                                                             enabled: true,
                                                             muted: ["cody"]))
        XCTAssertTrue(ReplyNotificationPolicy.shouldDeliver(botID: "cody",
                                                            visibleBotID: nil,
                                                            enabled: true,
                                                            muted: ["fino"]))
    }

    func testAnEmptyBotIDNeverNotifies() {
        XCTAssertFalse(ReplyNotificationPolicy.shouldDeliver(botID: "",
                                                             visibleBotID: nil,
                                                             enabled: true,
                                                             muted: []))
    }

    func testBadgeCountsBotsAndRoomsTogether() {
        XCTAssertEqual(ReplyNotificationPolicy.badge(unread: ["cody": 2, "fino": 1],
                                                     rooms: ["ops": 3]), 6)
        XCTAssertEqual(ReplyNotificationPolicy.badge(unread: [:]), 0)
        XCTAssertEqual(ReplyNotificationPolicy.badge(unread: ["cody": 0], rooms: ["ops": 0]), 0)
    }

    func testBadgeIsClampedToTheCeiling() {
        XCTAssertEqual(ReplyNotificationPolicy.badge(unread: ["cody": 140]), 99)
        XCTAssertEqual(ReplyNotificationPolicy.badge(unread: ["cody": 60], rooms: ["ops": 60]), 99)
        // A negative from a host that miscounted is not allowed to lower the total.
        XCTAssertEqual(ReplyNotificationPolicy.badge(unread: ["cody": 3, "fino": -5]), 3)
    }

    func testBodyKeepsReadableMultipleLines() {
        XCTAssertEqual(ReplyNotificationPolicy.body("Deploy is green\nsecond line"), "Deploy is green\nsecond line")
    }

    func testBodyFallsBackWhenThereIsNothingToSay() {
        XCTAssertEqual(ReplyNotificationPolicy.body(nil), "New reply")
        XCTAssertEqual(ReplyNotificationPolicy.body("   \n\n"), "New reply")
        XCTAssertEqual(ReplyNotificationPolicy.body("", fallback: "Done"), "Done")
    }

    func testBodyIsClippedAtTheSharedLimit() {
        let long = String(repeating: "a", count: ReplyNotificationPolicy.bodyLimit + 40)
        let clipped = ReplyNotificationPolicy.body(long)
        // The ellipsis is one character on top of the limit; both platforms must agree on where
        // the sentence stops, or the same reply reads differently on the Mac and the phone.
        XCTAssertEqual(clipped.count, ReplyNotificationPolicy.bodyLimit)
        XCTAssertTrue(clipped.hasSuffix("…"))
    }

    func testTitlePrefersTheDisplayNameAndCapitalisesAnID() {
        XCTAssertEqual(ReplyNotificationPolicy.title(botName: "Cody", botID: "cody"), "Cody")
        XCTAssertEqual(ReplyNotificationPolicy.title(botName: "  ", botID: "fino"), "Fino")
        XCTAssertEqual(ReplyNotificationPolicy.title(botName: nil, botID: ""), "Dunebot")
    }

    func testIdentityIsOneHostMessageNotOneArrival() throws {
        let at = Date(timeIntervalSince1970: 1_700_000_000)
        let first = ReplyNotification(botID: "cody", botName: "Cody", body: "a", badge: 1, at: at)
        let again = ReplyNotification(botID: "cody", botName: "Cody", body: "a", badge: 1, at: at)
        let later = ReplyNotification(botID: "cody", botName: "Cody", body: "b", badge: 2,
                                      at: at.addingTimeInterval(60))
        XCTAssertEqual(first.identity, again.identity)
        XCTAssertNotEqual(first.identity, later.identity)
    }
}
