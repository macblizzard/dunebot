from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
POP = ROOT.joinpath("Apps", "DuneMobile", "Views", "PopGestureEnabler.swift").read_text(encoding="utf-8")
PREVIEW = ROOT.joinpath("Sources", "DuneUI", "MarkdownPreviewText.swift").read_text(encoding="utf-8")


class ScrollPerformanceRegression(unittest.TestCase):
    def test_scroll_pans_are_not_made_to_wait_for_the_swipe_recognizer(self) -> None:
        self.assertNotIn("require(toFail: swipe)", POP)
        self.assertNotIn("claimScrollPans()", POP)
        self.assertIn("Scroll pans are deliberately not claimed", POP)
        self.assertIn("let t = Timer(timeInterval: 1.0", POP)

    def test_touch_check_happens_once_and_edge_only_in_should_receive(self) -> None:
        delegate = POP.split("func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,\n                               shouldReceive touch: UITouch) -> Bool {", 1)[1].split("func gestureRecognizer", 1)[0]
        self.assertIn("guard gestureRecognizer === edgePan, let host else { return true }", delegate)
        self.assertNotIn("gestureRecognizer === swipe", delegate)
        self.assertIn("includeHorizontal: false", delegate)
        self.assertIn("let hit = host.hitTest(point, with: nil)", POP)
        self.assertEqual(POP.count("host.hitTest(point, with: nil)"), 1)

    def test_preview_plain_fast_path_and_state_cache(self) -> None:
        self.assertIn('raw.rangeOfCharacter(from: CharacterSet(charactersIn: "*_`~[<\\\\"))', PREVIEW)
        self.assertIn("@State private var rendered: AttributedString?", PREVIEW)
        self.assertIn("Text(rendered)", PREVIEW)
        body = PREVIEW.split("public var body: some View {", 1)[1]
        self.assertNotIn("PreviewMarkdownCache.shared.attributed", body.split(".onChange(of: raw)", 1)[0])


if __name__ == "__main__":
    unittest.main()
