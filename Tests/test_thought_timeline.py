"""Thought blocks interleave with tool calls in the order the turn produced them."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text(encoding="utf-8")
STORE = (ROOT / "Sources/DuneAppKit/LiveTurnStore.swift").read_text(encoding="utf-8")
PHONE = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
MAC = (ROOT / "Apps/DuneMac/Conversation/TranscriptScroll.swift").read_text(encoding="utf-8")


class ThoughtTimelineTests(unittest.TestCase):
    def test_timeline_records_thoughts_and_tools_in_order(self) -> None:
        self.assertIn("public enum LiveTurnStep", MODEL)
        self.assertIn("case thought(ThoughtSegment)", MODEL)
        self.assertIn("case tool(String)", MODEL)
        self.assertIn("public var visibleLiveTurnEntries: [TranscriptEntry]", MODEL)
        self.assertIn("liveTurnSteps.append(.thought(ThoughtSegment(", STORE)
        self.assertIn("liveTurnSteps.append(.tool(callID))", STORE)
        self.assertIn("noteActivityTool(callID)", MODEL)
        self.assertIn("private func flushLiveTurnStep()", MODEL)
        self.assertIn("for item in liveTurnSteps {", MODEL)
        complete = MODEL[MODEL.index("case .messageComplete("):]
        complete = complete[:complete.index("case .request(")]
        self.assertIn("flushLiveTurnStep()", complete)
        self.assertIn("appendAssistantRow(id: UUID().uuidString, text: finalText, at: Date())", complete)

    def test_both_shells_append_the_timeline_not_a_single_reasoning_block(self) -> None:
        for name, source in (("phone", PHONE), ("mac", MAC)):
            self.assertIn("appending: model.visibleLiveTurnEntries", source, name)
        self.assertNotIn("MobileReasoningBlock(text: model.reasoningText", PHONE)
        self.assertNotIn("MacReasoningBlock(text: model.reasoningText", MAC)


if __name__ == "__main__":
    unittest.main()
