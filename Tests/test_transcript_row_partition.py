"""The chat uses independent table rows for message text and native cards, with the timestamp
reserved inside the bubble instead of a separate metadata row."""

from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCREEN = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Apps" / "DuneMobile" / "Chat" / "ChatRowModel.swift").read_text(encoding="utf-8")
ROW = (ROOT / "Apps" / "DuneMobile" / "Chat" / "ChatRowView.swift").read_text(encoding="utf-8")
TABLE = (ROOT / "Apps" / "DuneMobile" / "Chat" / "ChatTranscriptController.swift").read_text(encoding="utf-8")


class TranscriptRowPartitionTests(unittest.TestCase):
    def test_native_cards_are_independent_fixed_height_rows(self) -> None:
        self.assertIn("ChatRowModelBuilder.build(transcriptRows: grouped", SCREEN)
        self.assertIn('let cardRowID = "card::\\(entry.id)::\\(index)::\\(ref.id)"', MODEL)
        self.assertIn("kind: .card(entry, ref, index)", MODEL)
        self.assertIn("layoutFingerprint: \"\\(entry.hashValue)|card|", MODEL)
        self.assertIn("anchorIDs: [entry.id]", MODEL)
        self.assertNotIn("metadata::", MODEL)

    def test_the_message_row_owns_its_timestamp_not_a_metadata_row(self) -> None:
        self.assertIn("timestampSize: stampSize", MODEL)
        self.assertIn("timestampFrame: base.timestampFrame", MODEL)
        self.assertIn("if let stampFrame, let at = entry.at", ROW)
        self.assertIn("Text(MessageTime.label(for: at))", ROW)
        self.assertNotIn("metadataRow", ROW)

    def test_cards_load_and_change_height_inside_their_own_cell(self) -> None:
        self.assertIn("ChatCardMetrics.height(for: state", MODEL)
        self.assertIn("onCardState(rowID, state)", ROW)
        self.assertIn("updateHeightCache(newRows)", TABLE)
        self.assertIn("restore(anchor)", TABLE)
        self.assertIn("pendingRows", TABLE)
        self.assertNotIn("systemLayoutSizeFitting(", TABLE)

    def test_row_heights_are_precomputed_not_self_sized(self) -> None:
        self.assertIn("table.estimatedRowHeight = 0", TABLE)
        self.assertIn("func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat", TABLE)
        self.assertIn("heightTable[row.id] ?? row.height", TABLE)
        self.assertNotIn("UIHostingConfiguration", TABLE)
        self.assertNotIn("fittingHeight", TABLE)
        self.assertNotIn("preference(key: TranscriptRowHeightKey", TABLE)
        self.assertIn("height: row.height", SCREEN)


if __name__ == "__main__":
    unittest.main()
