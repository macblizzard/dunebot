"""A foreground reply from another bot is an in-app capsule, not a system banner."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class ReplyPeekTests(unittest.TestCase):
    def test_the_phone_switches_to_the_peek_only_while_active(self) -> None:
        notifier = read("Apps/DuneMobile/App/ReplyNotifications.swift")
        post = notifier[notifier.index("func post(_ note: ReplyNotification)"):]
        post = post[:post.index("    /// Replace the capsule")]
        self.assertIn("if UIApplication.shared.applicationState == .active {", post)
        self.assertIn("showPeek(note)", post)
        self.assertIn("updateBadge(note.badge)", post)
        self.assertIn("return", post)
        # The suspended app still gets a real local notification.
        self.assertIn("center.add(request", notifier)

    def test_the_peek_replaces_counts_and_leaves_by_itself(self) -> None:
        notifier = read("Apps/DuneMobile/App/ReplyNotifications.swift")
        show = notifier[notifier.index("private func showPeek"):notifier.index("func openPeek()")]
        self.assertIn("current.others + 1", show)
        # Two replies from one bot have distinct identities and both count.
        self.assertIn("current.id == note.identity ? current.others : current.others + 1", show)
        self.assertIn("ReplyPeekNotice(id: note.identity", show)
        self.assertIn("Task.sleep(nanoseconds:", show)
        self.assertIn("self.peek?.id == notice.id", show)
        self.assertIn("UIAccessibility.isVoiceOverRunning", show)
        self.assertIn("func dismissPeek()", notifier)
        self.assertIn("onGraphite?(peekNote?.botID ?? notice.botID)", notifier)

    def test_the_capsule_is_a_glass_card_with_face_lines_and_tap_open(self) -> None:
        view = read("Sources/DuneUI/ReplyPeekBanner.swift")
        self.assertIn("public struct ReplyPeekBanner: View", view)
        self.assertIn("BotAvatarView(identity: notice.botID", view)
        self.assertIn("Text(\"+\\(notice.others)\")", view)
        self.assertIn(".lineLimit(2)", view)
        self.assertIn(".onTapGesture(perform: onOpen)", view)
        self.assertIn("value.translation.height < -24 { onDismiss() }", view)
        self.assertIn(".accessibilityHint(\"Opens the chat\")", view)

    def test_mac_counts_distinct_replies_while_the_banner_is_visible(self) -> None:
        root = read("Apps/DuneMac/Workspace/WorkspaceRoot.swift")
        sink = root[root.index("store.model.replyNotificationSink ="):root.index("if let peek = macPeek")]
        self.assertIn("macPeek.map { current in", sink)
        self.assertIn("current.id == replyID ? current.others : current.others + 1", sink)
        self.assertIn("} ?? 0", sink)
        self.assertIn("ReplyPeekNotice(id: replyID", sink)
        self.assertIn("others: others", sink)

    def test_the_root_view_hosts_the_overlay(self) -> None:
        app = read("Apps/DuneMobile/DuneMobileApp.swift")
        self.assertIn("MobileReplyNotifier.shared", app)
        self.assertIn(".overlay(alignment: .top) { replyPeek }", app)
        self.assertIn("ReplyPeekBanner(notice: notice", app)
        self.assertIn("replyNotifier.openPeek()", app)
        self.assertIn("replyNotifier.dismissPeek()", app)


if __name__ == "__main__":
    unittest.main()
