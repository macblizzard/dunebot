"""The chat uses independent table rows for message text, cards and message metadata."""

from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
ROW = (ROOT / "Apps/DuneMobile/Views/MobileTranscript.swift").read_text(encoding="utf-8")
TABLE = (ROOT / "Apps/DuneMobile/Views/TranscriptTable.swift").read_text(encoding="utf-8")


class TranscriptRowPartitionTests(unittest.TestCase):
    def test_native_cards_are_independent_table_rows(self) -> None:
        self.assertIn("rows.append(contentsOf: transcriptRows(for: entry))", SCREEN)
        body = SCREEN.split("private func transcriptRows(for entry:", 1)[1].split("private func separateCardRefs", 1)[0]
        self.assertIn("transcriptPart: .message", body)
        self.assertIn("transcriptPart: .card(ref, index: index)", body)
        self.assertIn("transcriptPart: .metadata", body)
        self.assertIn('id: "card::\\(entry.id)::\\(index)::\\(ref.id)"', body)
        self.assertIn('id: "metadata::\\(entry.id)"', body)
        self.assertIn("for (index, ref) in refs.enumerated().reversed()", body)
        self.assertIn("anchorIDs: [entry.id]", body)

    def test_the_message_part_does_not_render_cards_or_metadata(self) -> None:
        self.assertIn("case .metadata:\n                metadataRow", ROW)
        self.assertIn("case .card(let ref, _):", ROW)
        self.assertIn("case .complete, .message:", ROW)
        self.assertIn("if transcriptPart == .complete, let emoji = reaction", ROW)
        self.assertIn("if transcriptPart == .message {\n                    cardProse(cardScan)", ROW)
        self.assertIn("if transcriptPart == .complete { messageTime }", ROW)
        self.assertIn("private var metadataRow: some View", ROW)

    def test_cards_load_and_change_height_inside_their_own_cell(self) -> None:
        self.assertIn(".task(id: cardTaskKey(for: ref)) { await loadCard(ref) }", ROW)
        self.assertIn("private func loadCard(_ ref: CardRef) async", ROW)
        self.assertIn("private func noteRenderedHeight(_ height: CGFloat, rowID: String, fingerprint: String)", TABLE)
        self.assertIn("pendingHeights[key] = measured", TABLE)
        self.assertIn("heightCache[key] = measured", TABLE)
        self.assertIn("table.beginUpdates()", TABLE)
        self.assertIn("restore(anchor)", TABLE)

    def test_height_estimates_use_the_same_hosting_configuration_as_visible_cells(self) -> None:
        self.assertIn("sizingCell.fittingHeight(for: row, width: width)", TABLE)
        self.assertIn("layoutFingerprint ?? row.fingerprint", TABLE)
        self.assertIn("var layoutFingerprint: String? = nil", TABLE)
        self.assertIn("func containerDidLayout()", TABLE)
        self.assertIn("systemLayoutSizeFitting(", TABLE)
        self.assertIn(".minSize(width: nil, height: 0)", TABLE)
        self.assertIn("environmentObject(app)", SCREEN)


if __name__ == "__main__":
    unittest.main()
