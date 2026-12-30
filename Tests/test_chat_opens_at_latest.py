"""Opening a bot chat lands on its newest message, not the top of the session.

The phone transcript is a native upright UITableView: the first apply scrolls
to the newest end, and `settleAtBottom` re-checks after the open signal.
"""
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
PHONE = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
TABLE = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text(encoding="utf-8")


class ChatOpensAtTheLatestMessageTests(unittest.TestCase):
    def test_the_phone_transcript_is_an_upright_table_that_starts_at_the_end(self) -> None:
        self.assertIn("ChatTranscriptHost(rows: chatTableRows", PHONE)
        self.assertNotIn("table.transform =", TABLE)
        self.assertIn("return rows.reversed().map", PHONE)
        self.assertIn("endOffset(table)", TABLE)
        first = TABLE.split("if old.isEmpty {", 1)[1].split("return", 1)[0]
        self.assertIn("table.reloadData()", first)
        self.assertIn("scrollToBottom(animated: false)", first)

    def test_the_open_still_settles_when_cells_report_their_height(self) -> None:
        self.assertIn(".onChange(of: openScrollSignal) {", PHONE)
        self.assertIn("settleAtBottom()", PHONE)
        self.assertIn("private func settleAtBottom()", PHONE)
        self.assertIn("scrollController.scrollToBottom(animated:", PHONE)


if __name__ == "__main__":
    unittest.main()
