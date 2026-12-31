from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
def read(*p: str) -> str:
    return ROOT.joinpath(*p).read_text(encoding="utf-8")

CHAT = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
ROW = read("Apps", "DuneMobile", "Chat", "ChatRowView.swift")
SHEET = read("Apps", "DuneMobile", "Views", "ToolDetailsSheet.swift")
CONTENT = read("Sources", "DuneUI", "ToolDetailsContent.swift")
BADGE = read("Sources", "DuneKit", "UnreadBackBadge.swift")


class UnreadBackPill(unittest.TestCase):
    def test_one_glass_capsule_with_number_and_plain_chevron_at_zero(self) -> None:
        label = CHAT[CHAT.index("private var backButtonLabel: some View {"):CHAT.index("/// The pill itself", CHAT.index("private var backButtonLabel"))]
        for token in ('Image(systemName: "chevron.left")', "UnreadBackBadge.visible(unreadElsewhere)",
                      ".monospacedDigit()", ".padding(.horizontal, unreadElsewhere > 0 ? 12 : 0)",
                      ".frame(minWidth: 44, minHeight: 44)", ".duneGlass(Capsule(), interactive: true)",
                      ".contentShape(Capsule())"):
            self.assertIn(token, label)
        self.assertEqual(label.count(".duneGlass("), 1, "glass is applied once to the containing shape")
        self.assertIn("dismiss()", CHAT)
        self.assertIn("Haptics.selection()", CHAT)

    def test_separate_unread_chip_removed_and_no_empty_row(self) -> None:
        self.assertNotIn('StatusChip("\\(unreadElsewhere) unread"', CHAT)
        self.assertNotIn("if unreadElsewhere > 0 || model.isCompressing", CHAT)
        self.assertIn("if model.isCompressing {", CHAT)
        self.assertIn("UnreadBackBadge.accessibilityLabel(unreadElsewhere)", CHAT)
        # Unread changes no longer force a new header measurement/key.
        key = CHAT[CHAT.index("headerLayoutKey:"):CHAT.index("onEdgeSwipe:", CHAT.index("headerLayoutKey:"))]
        self.assertNotIn("unreadElsewhere", key)
        self.assertIn("dynamicTypeSize", key)
        self.assertIn("isSearching", key)

    def test_badge_semantics_use_messages_and_cap_visual_count(self) -> None:
        for token in ("public static let visibleCap = 99", "count > visibleCap ? \"\\(visibleCap)+\" : String(count)",
                      "return \"\\(backLabel), \\(count) unread \\(noun)\"", "let noun = count == 1 ? \"message\" : \"messages\""):
            self.assertIn(token, BADGE)


class ToolDetailsModal(unittest.TestCase):
    def test_primary_card_opens_details_for_entries_with_or_without_output(self) -> None:
        card = ROW[ROW.index("struct ChatToolCard: View {"):ROW.index("private struct ChatRowFrameKey")]
        self.assertIn("let onOpen: () -> Void", card)
        self.assertIn("onOpen()", card)
        self.assertNotIn("guard output != nil else { return }", card)
        self.assertNotIn("expansions.toggleTool(entry.id)", ROW[ROW.index("struct ChatToolCard"):ROW.index("private struct ChatRowFrameKey")])
        # Separate preview disclosure button exists only when output is present.
        self.assertIn('Text(expanded ? "Hide preview" : "Preview")', card)
        self.assertIn('accessibilityLabel(expanded ? "Hide output preview" : "Show output preview")', card)
        self.assertIn("onToggle()", card)
        # Both standalone and grouped entries pass the open callback.
        self.assertGreaterEqual(ROW.count("onOpen: { onOpenToolDetails(entry) }"), 2)
        self.assertIn("var onOpenToolDetails: (TranscriptEntry) -> Void", ROW)
        self.assertIn("onOpenToolDetails: { entry in openToolDetails(entry) }", CHAT)

    def test_sheet_is_screen_owned_scoped_and_updates_or_labels_stale(self) -> None:
        for token in ("struct ToolDetailsSelection: Identifiable, Equatable",
                      "let origin: String", "let botID: String", "let sessionID: SessionID?",
                      "let entryID: String", "let callID: String?",
                      ".sheet(item: $toolDetailsSelection)",
                      "guard identity.origin == app.hostOrigin",
                      "identity.botID == (model.selectedBotID ?? bot.id)",
                      "identity.sessionID == model.selectedSessionID",
                      "onChange(of: entry.tool)", "onChange(of: isRunning)",
                      "isStale: current == nil",
                      "Last known details — this call is no longer in the open transcript.",
                      "toolDetailsSelection = nil",
                      "onChange(of: model.selectedSessionID)"):
            self.assertIn(token, CHAT + SHEET)
        # Opening never touches the expansion store or scroll controller.
        opener = CHAT[CHAT.index("private func openToolDetails"):CHAT.index("private func resolvedToolEntry")]
        self.assertNotIn("chatExpansions", opener)
        self.assertNotIn("scrollController", opener)

    def test_details_show_full_invocation_output_copy_and_missing_states(self) -> None:
        for token in ("public let invocation: String?", "public let output: String?", "public let rawResult: String?",
                      "public let exitCode: Int?", "Full command/arguments were not provided by the host.",
                      "Waiting for output", "No output was returned.",
                      "context ?? ToolPayload.headline(raw: invocation)",
                      "let rawResult = (payload != nil && readable != nil && readable != rawContent) ? rawContent : nil",
                      "text.contains(\"cancelled\") || text.contains(\"canceled\")"):
            self.assertIn(token, CONTENT)
        for token in ("Label(\"Copy invocation\"", "Label(\"Copy output\"",
                      ".disabled(content.copyInvocationText == nil)",
                      ".disabled(content.copyOutputText == nil)",
                      ".textSelection(.enabled)", "design: .monospaced",
                      "Raw result (JSON and error fields)", "Button(\"Done\")",
                      "Summary only (not the full invocation)"):
            self.assertIn(token, SHEET)
        self.assertIn("ToolDetailsContent.make(entry: entry, isRunning: isRunning)", SHEET)
        self.assertIn("onChange(of: entry.tool)", SHEET)


if __name__ == "__main__":
    unittest.main()
