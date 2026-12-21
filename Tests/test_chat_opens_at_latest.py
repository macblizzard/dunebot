"""Opening a bot chat lands on its newest message, not the top of the session.

The phone transcript used to draw its first layout at the top of the history and only then jump
to the bottom when the open completed — a visible top-then-jump. The ScrollView now anchors to
its bottom from the first frame; `settleAtBottom` remains as the re-check for lazy rows.
"""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
PHONE = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")


class ChatOpensAtTheLatestMessageTests(unittest.TestCase):
    def test_the_phone_transcript_scroll_view_is_bottom_anchored(self) -> None:
        scroll = PHONE[PHONE.index("private var transcriptScroll: some View"):]
        scroll = scroll[:scroll.index("private var transcriptList: some View")]
        self.assertIn(".defaultScrollAnchor(.bottom)", scroll)
        # The anchor sits on the ScrollView itself, ahead of the measured-preference plumbing.
        self.assertLess(scroll.index(".defaultScrollAnchor(.bottom)"),
                        scroll.index(".coordinateSpace(name: Self.scrollSpace)"))

    def test_the_open_still_settles_as_lazy_rows_measure(self) -> None:
        self.assertIn(".onChange(of: openScrollSignal) {", PHONE)
        self.assertIn("settleAtBottom(proxy)", PHONE)


if __name__ == "__main__":
    unittest.main()
