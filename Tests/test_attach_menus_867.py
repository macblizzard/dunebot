from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CHAT = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
GROUP = (ROOT / "Sources/DuneUI/GroupChatViews.swift").read_text(encoding="utf-8")


class AttachmentMenus867(unittest.TestCase):
    def test_bot_chat_plus_menu_dismisses_outside_focus_and_draft_change(self) -> None:
        base = CHAT[CHAT.index("private var baseScreen: some View {"):CHAT.index("// The speaker finished", CHAT.index("private var baseScreen: some View {"))]
        catcher = base.index("if showAttachmentMenu {")
        self.assertLess(catcher, base.index(".overlay(alignment: .bottom) { floatingComposer }"))
        self.assertIn("Color.clear", base[catcher:])
        self.assertIn(".contentShape(Rectangle())", base[catcher:])
        self.assertIn(".onTapGesture", base[catcher:])
        self.assertIn("closeAttachmentMenu()", base[catcher:])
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
