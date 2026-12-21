"""Empty chats offer three starters; picking one fills the draft and never sends."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class ChatStarterTests(unittest.TestCase):
    def test_the_shared_model_offers_three_role_aware_starters(self) -> None:
        model = read("Sources/DuneKit/ChatStarters.swift")
        self.assertIn("public static func suggestions(bot: String, about: String?) -> [ChatStarter]", model)
        for role in ('"code", "coding", "developer"', '"research", "researcher"', '"notes", "meetings"'):
            self.assertIn(role, model)
        self.assertIn("Help me plan today", model)
        self.assertIn("Review recent changes", model)

    def test_the_shared_rows_only_fill_the_draft(self) -> None:
        rows = read("Sources/DuneUI/ChatStarterList.swift")
        self.assertIn("public struct ChatStarterList: View", rows)
        self.assertIn("public let onPick: (ChatStarter) -> Void", rows)
        self.assertIn("Fills the message box for you to edit.", rows)

    def test_both_shells_show_the_rows_and_fill_the_draft(self) -> None:
        phone = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        self.assertIn("ChatStarterList(starters: starters)", phone)
        self.assertIn("model.draft = starter.draft", phone)
        blank = phone[phone.index("private var blankState: some View"):phone.index("private var starters:")]
        self.assertIn("ChatStarterList(starters: starters)", blank)
        self.assertNotIn("model.send()", blank)
        mac = read("Apps/DuneMac/Conversation/TranscriptScroll.swift")
        self.assertIn("ChatStarterList(starters: ChatStarter.suggestions", mac)
        pick = mac[mac.index("ChatStarterList(starters: ChatStarter.suggestions"):]
        pick = pick[:pick.index(".frame(maxWidth: 460)")]
        self.assertIn("model.draft = starter.draft", pick)
        self.assertNotIn("model.send()", pick)


if __name__ == "__main__":
    unittest.main()
