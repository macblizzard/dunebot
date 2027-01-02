from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CHAT = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
GROUP = (ROOT / "Sources/DuneUI/GroupChatViews.swift").read_text(encoding="utf-8")


class AttachmentMenus867(unittest.TestCase):
    def test_mac_picker_only_reports_errors_from_this_batch(self) -> None:
        menu = (ROOT / "Apps/DuneMac/Conversation/MacAttachmentMenu.swift").read_text()
        batch = menu.split("for url in panel.urls {", 1)[1].split("let alert = NSAlert()", 1)[0]
        self.assertIn("let before = model.pendingAttachments.count", batch)
        self.assertLess(batch.index("model.addPendingAttachment("), batch.index("if model.pendingAttachments.count == before"))
        self.assertIn("if let failure = firstFailure {", batch)
        self.assertNotIn("firstFailure ?? model.lastSendError", batch)

    def test_bot_chat_plus_menu_dismisses_outside_focus_and_draft_change(self) -> None:
        scrim = CHAT[CHAT.index("private var transcriptWithAttachmentScrim: some View {"):CHAT.index("private var baseScreen: some View {")]
        base = CHAT[CHAT.index("private var baseScreen: some View {"):CHAT.index("// The speaker finished", CHAT.index("private var baseScreen: some View {"))]
        catcher = scrim.index("if showAttachmentMenu {")
        self.assertLess(CHAT.index("private var transcriptWithAttachmentScrim"), CHAT.index("private var baseScreen"))
        self.assertIn("transcriptWithAttachmentScrim", base)
        self.assertIn(".overlay(alignment: .bottom)", base)
        self.assertIn("floatingComposer", base)
        self.assertIn(".onChange(of: composerFocused)", base)
        self.assertIn(".onChange(of: model.draft)", base)
        self.assertIn("Color.clear", scrim[catcher:])
        self.assertIn(".contentShape(Rectangle())", scrim[catcher:])
        self.assertIn(".onTapGesture", scrim[catcher:])
        self.assertIn("closeAttachmentMenu()", scrim[catcher:])
        self.assertIn("if focused { closeAttachmentMenu() }", CHAT)
        self.assertIn("if showAttachmentMenu { closeAttachmentMenu() }", CHAT)
        # The card is still anchored to the composer's + and still closes before picking.
        self.assertIn("AttachmentMenu(onPick: pick)", CHAT)
        self.assertIn("private func closeAttachmentMenu()", CHAT)

    def test_group_attach_menu_is_anchored_card_not_a_centered_dialog(self) -> None:
        self.assertNotIn('confirmationDialog("Attach to the group"', GROUP)
        self.assertIn("RoomAttachmentMenu { choice in", GROUP)
        self.assertIn("offset(y: -(RoomAttachmentMenu.height + 10))", GROUP)
        self.assertIn("transition(.scale(scale: 0.9, anchor: .bottomLeading)", GROUP)
        self.assertIn("showingAttachOptions.toggle()", GROUP)
        self.assertIn('row("Photo Library", systemImage: "photo")', GROUP)
        self.assertIn('row("File…", systemImage: "folder")', GROUP)
        self.assertIn(".duneGlass(RoundedRectangle(cornerRadius: Self.corner, style: .continuous))", GROUP)
        self.assertIn(".buttonStyle(.plain)\n        .duneFocusQuiet()", GROUP)
        # Outside tap catcher sits on the transcript area below the composer.
        core = GROUP[GROUP.index("private var core: some View {"):GROUP.index("private func activeSendLabel", GROUP.index("private var core: some View {"))] if "private func activeSendLabel" in GROUP else GROUP
        self.assertIn("if showingAttachOptions {", GROUP)
        self.assertIn("withAnimation(.easeOut(duration: 0.16)) { showingAttachOptions = false }", GROUP)
        self.assertIn("showingAttachOptions = false\n                            switch choice", GROUP)


if __name__ == "__main__":
    unittest.main()
