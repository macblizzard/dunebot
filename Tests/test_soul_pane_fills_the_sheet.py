"""The soul pane uses the height it is given.

The pane drew a hole. Two editors at a fixed 132 points sat at the top of a sheet that is much
taller, and the rest of the sheet was empty — space the owner could see and nothing could use, next
to a text box too small for the file he was editing.

So one box grows: the soul document takes what the pane has above the floor, and the persona — a
sentence or two — stays at the floor. The pane is a `VStack` that fills, not a `ScrollView`, because a
scroll view sizes its content to the content and would hand the flexible editor nothing to grow into.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VIEWS = ROOT / "Sources" / "DuneUI" / "BotAdminViews.swift"


class TheSoulPaneFillsItsSheet(unittest.TestCase):
    def setUp(self) -> None:
        self.text = VIEWS.read_text()
        self.pane = self.text.split("public struct SoulEditorSheet: View {", 1)[1]

    def test_the_soul_editor_grows_and_the_persona_does_not(self) -> None:
        frame = re.search(r"\.frame\(minHeight: Self\.editorHeight,\s*\n\s*maxHeight:\s*(.+?)\)", self.pane)
        self.assertIsNotNone(frame, "the editors no longer take a floor with a per-field ceiling")
        assert frame is not None
        ceiling = frame.group(1)
        self.assertIn('field.id == "soul"', ceiling,
                      "the growing box must be the soul document, not whichever field came last")
        self.assertIn(".infinity", ceiling, "no editor can take the pane's spare height")
        self.assertIn("Self.editorHeight", ceiling, "the persona's box lost its fixed height")

    def test_no_editor_is_pinned_to_one_height(self) -> None:
        self.assertNotIn(".frame(height: Self.editorHeight)", self.pane,
                         "a fixed height would leave the pane's spare space empty again")

    def test_the_pane_is_not_a_scroll_view(self) -> None:
        # A `ScrollView` sizes its content to the content: the flexible editor would get nothing.
        self.assertNotIn("ScrollView {", self.pane,
                         "a scroll view wraps the sections again, so the growing editor gets nothing")
        self.assertIn(".frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)",
                      self.pane, "the section stack no longer fills the pane")

    def test_the_footer_says_what_was_saved(self) -> None:
        # The footer is an outcome now — which document the bot reads on its next turn — and it is
        # drawn only after a save. The sentence about a turn already running is gone with the rest
        # of the ambient copy.
        self.assertIn("Saved — this is the text", self.pane)
        self.assertIn("if saved {", self.pane)
        self.assertNotIn("A turn already running keeps the text it started with", self.pane)


if __name__ == "__main__":
    unittest.main()
