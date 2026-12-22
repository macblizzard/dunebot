"""Hermes-style Thought rows on phone and Mac: flat, italic, expanded, inline chevron."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MOBILE = (ROOT / "Apps/DuneMobile/Views/MobileTranscript.swift").read_text(encoding="utf-8")
MAC_ROW = (ROOT / "Apps/DuneMac/Conversation/TranscriptRowView.swift").read_text(encoding="utf-8")
MAC_SCROLL = (ROOT / "Apps/DuneMac/Conversation/TranscriptScroll.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    a = source.index(start)
    b = source.index(end, a)
    return source[a:b]


class ThoughtStyleTests(unittest.TestCase):
    def test_mobile_thought_block_is_flat_italic_and_expanded(self) -> None:
        row = block(MOBILE, "struct MobileReasoningBlock: View {", "/// Live cards are not transcript rows")
        self.assertIn('Text("Thought")', row)
        self.assertNotIn('Text("Reasoning")', row)
        self.assertNotIn("sparkles", row)
        self.assertIn(".italic()", row)
        self.assertIn("chevron.down", row)
        self.assertIn("startsExpanded: Bool = true", row)
        self.assertNotIn("Tokens.sheetInset", row)

    def test_mac_thought_row_matches(self) -> None:
        row = block(MAC_ROW, "private var reasoningRow: some View {", "// MARK: System")
        self.assertIn('Text("Thought")', row)
        self.assertNotIn('Text("Reasoning")', row)
        self.assertNotIn("sparkles", row)
        self.assertIn(".italic()", row)
        self.assertIn("chevron.down", row)
        start = MAC_SCROLL.index("struct MacReasoningBlock")
        live = MAC_SCROLL[start:start + 2600]
        self.assertIn('Text("Thought")', live)
        self.assertNotIn("sparkles", live)
        self.assertIn("startsExpanded: Bool = true", live)
        self.assertNotIn("Tokens.surface.opacity(0.7)", live)
        self.assertIn("reasoningExpanded: model.reasoningExpandedByDefault", MAC_SCROLL)

    def test_thought_is_open_by_default(self) -> None:
        self.assertIn("reasoningExpandedByDefault = defaults.object(forKey: Keys.reasoningExpanded) as? Bool ?? true", MODEL)


if __name__ == "__main__":
    unittest.main()
