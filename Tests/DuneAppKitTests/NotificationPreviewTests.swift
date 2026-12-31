import XCTest
import DuneKit
@testable import DuneAppKit

final class NotificationPreviewTests: XCTestCase {
    func test_readable_markdown_preserves_words_lists_links_code_and_emoji() {
        let raw = """
        ## Deploy finished ✅

        **All** checks passed. See [the report](https://example.com/r) and `npm test`.

        - one item
        - two items

        ```swift
        print("hello 🌍")
        ```
        """
        let body = NotificationPreview.replyBody(raw: raw)
        for expected in ["Deploy finished ✅", "All checks passed", "the report", "npm test",
                         "one item", "two items", "print(\"hello 🌍\")"] {
            XCTAssertTrue(body.contains(expected), "missing: \(expected) in \(body)")
        }
        for forbidden in ["**", "```", "##", "[the report](", "https://example.com/r"] {
            XCTAssertFalse(body.contains(forbidden), "markdown leaked: \(forbidden)")
        }
    }

    func test_long_reply_is_bounded_generously_not_first_line_only() {
        let raw = String(repeating: "A readable sentence that matters. ", count: 100)
        let body = ReplyNotificationPolicy.completionBody(raw)
        XCTAssertGreaterThan(body.count, 500)
        XCTAssertLessThanOrEqual(body.count, ReplyNotificationPolicy.bodyLimit + 1)
        XCTAssertTrue(body.hasSuffix("…"))
    }

    func test_attachment_and_no_text_fallbacks_are_honest() {
        XCTAssertEqual(NotificationPreview.replyBody(raw: nil, attachmentNames: ["report.pdf"]),
                       "Attachment: report.pdf")
        XCTAssertEqual(NotificationPreview.replyBody(raw: "   "),
                       NotificationPreview.noReplyFallback)
        XCTAssertEqual(ReplyNotificationPolicy.completionBody(nil), NotificationPreview.noReplyFallback)
        XCTAssertEqual(ReplyNotificationPolicy.completionBody(nil, failureReason: "tool crashed"),
                       "Task failed: tool crashed")
    }

    func test_completion_policy_uses_actual_visibility_not_just_selection() {
        XCTAssertFalse(ReplyNotificationPolicy.shouldDeliver(botID: "cody", visibleBotID: "cody",
                                                              enabled: true, muted: [], appActive: true))
        XCTAssertTrue(ReplyNotificationPolicy.shouldDeliver(botID: "cody", visibleBotID: "cody",
                                                             enabled: true, muted: [], appActive: false),
                      "selected chat in a locked/background app is not being read")
        XCTAssertTrue(ReplyNotificationPolicy.shouldDeliver(botID: "cody", visibleBotID: "fino",
                                                             enabled: true, muted: [], appActive: true))
        XCTAssertFalse(ReplyNotificationPolicy.shouldDeliver(botID: "cody", visibleBotID: nil,
                                                              enabled: true, muted: ["cody"], appActive: true))
    }

    func test_notification_routes_and_threads_are_scoped() {
        let at = Date(timeIntervalSince1970: 1_700_000_000)
        let note = ReplyNotification(botID: "cody", botName: "Cody", body: "hi", badge: 1, at: at,
                                     hostID: "host-a", roomID: "ops", eventID: "evt-1")
        XCTAssertEqual(note.deepLink, "dunebot://room/ops")
        XCTAssertTrue(note.threadIdentifier.contains("host-a"))
        XCTAssertTrue(note.threadIdentifier.contains("room-ops"))
        XCTAssertEqual(note.identity, "evt-1")
        let bot = ReplyNotification(botID: "cody", botName: "Cody", body: "hi", badge: 1, at: at)
        XCTAssertEqual(bot.threadIdentifier, "dunebot.host.bot-cody")
        XCTAssertEqual(bot.deepLink, "dunebot://bot/cody")
    }
}
