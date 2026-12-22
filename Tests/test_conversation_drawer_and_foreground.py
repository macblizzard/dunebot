"""The conversation's verbs are a page you swipe in; a foreground must not blank the chat.

Two reports from the phone, 2026-11-12:

1. "every time i minimize the app and open it again, it shows chat as blank for a second then loads
   the chat, and it starts from somewhere within the chat instead of the end of it" — a foreground
   used to answer with `select(sid)`, which empties `transcript` before it asks the host anything
   and then replaces the rows after a fresh layout pass, so the scroll view kept its offset. It now
   asks the host's turn registry and re-reads the transcript in place, keeping the rows on screen.
2. "change the 3dot menu into a full page upon swiping from right … then dont need the 3dot menu on
   chats anymore, just on main screen should be fine".
"""
from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MOBILE = ROOT / "Apps" / "DuneMobile" / "Views"
SCREEN = (MOBILE / "ConversationScreen.swift").read_text(encoding="utf-8")
DRAWER = (MOBILE / "ConversationDrawer.swift").read_text(encoding="utf-8")
TABLE = (MOBILE / "TranscriptTable.swift").read_text(encoding="utf-8")
LIST = (MOBILE / "BotListScreen.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")


class TheChatHasOneDoor(unittest.TestCase):
    def test_the_bar_no_longer_carries_a_menu(self) -> None:
        self.assertNotIn("toolbarContent", SCREEN)
        self.assertNotIn("ellipsis.circle", SCREEN,
                         "the ⋯ moved into the drawer; a second door is what he asked to remove")

    def test_the_pill_keeps_its_portrait_and_title(self) -> None:
        # The nav bar is gone: the portrait and the name live in the floating pill, over the
        # transcript, the way the desktop draws them.
        self.assertNotIn("ToolbarItem(placement: .principal)", SCREEN)
        self.assertIn('.toolbar(.hidden, for: .navigationBar)', SCREEN)
        pill = SCREEN.split("private var pill: some View", 1)[1]
        self.assertIn("BotAvatarView(identity: bot.id", pill)
        self.assertIn("Text(title)", pill)

    def test_the_bot_list_keeps_its_own_menu(self) -> None:
        # The list still owns its control in the trailing corner; it is a + now, because the menu
        # only creates and maintains things. Settings moved out into a button of its own.
        self.assertIn('Image(systemName: "plus")', LIST,
                      "he asked for the list to keep the menu")

    def test_the_drawer_is_a_page_that_rises(self) -> None:
        self.assertIn(".overlay {", SCREEN)
        self.assertIn("ConversationDrawer(", SCREEN)
        # From the bottom, not the side: the bot's own page belongs to this chat.
        self.assertIn("transition(.move(edge: .bottom))", DRAWER)
        self.assertNotIn("NavigationStack", DRAWER, "a page belonging to the chat, not a second app")
        # And drawn above the chrome it covers, or the pill floats over the page.
        self.assertIn(".zIndex(2)", SCREEN)

    def test_it_carries_the_verbs_and_only_those(self) -> None:
        # The row names he settled on (reported 2026-11-14): "Library" for this bot's files,
        # "MCP" for the servers, "Search conversations" for the find, and a new Routines door.
        for label in ("Computer", "Library", "Skills", "MCP", "Routines", "Soul", "Memory",
                      "Search conversations", "Reset chat"):
            self.assertIn(f'"{label}"', DRAWER, f"{label} must still be reachable")
        for gone in ('row("Workspace"', 'row("MCP servers"', 'row("Search"'):
            self.assertNotIn(gone, DRAWER, f"{gone} was renamed")
        # Compaction, the unread sweep and spoken replies left this page: the first two happen on
        # their own, and the third belongs beside the microphone.
        # Settings is gone too: Edit in the header opens the same sheet.
        for gone in ("Mark all as read", "Speak replies", "Compacting…", '"Settings"'):
            self.assertNotIn(gone, DRAWER, f"{gone} should no longer be a row here")

    def test_the_search_field_is_glass_not_bare_text(self) -> None:
        # Tapping "Search conversations" used to open a field drawn straight onto the transcript,
        # so it read as part of the conversation instead of a control over it (reported
        # 2026-11-14). It wears the same glass as the bot pill above it.
        bar = SCREEN.split("private var searchBar: some View", 1)[1].split("private func moveSearch", 1)[0]
        self.assertIn(".duneGlass(Capsule(), interactive: true)", bar)
        self.assertNotIn("Tokens.surface", bar, "a flat fill is not the glass the rest of the chrome uses")

    def test_the_page_does_not_explain_how_to_leave_it(self) -> None:
        self.assertNotIn("Swipe down, or tap the back button", DRAWER)
        self.assertIn('accessibilityLabel("Close the bot page")', DRAWER)

    def test_it_closes_the_way_it_opened(self) -> None:
        # The back button is always in the corner; a downward swipe does the same thing.
        self.assertIn('accessibilityLabel("Close the bot page")', DRAWER)
        self.assertIn("value.translation.height > 80", DRAWER, "and a swipe down does")
        # The Model row made the page scrollable; a plain `.gesture` then lost to the ScrollView pan,
        # so the dismiss drag must be simultaneous and only fire from the top of the content.
        self.assertIn(".simultaneousGesture(", DRAWER)
        self.assertIn("scrollOffset >= -2", DRAWER)
        self.assertIn(".coordinateSpace(name: \"dunebot-drawer-scroll\")", DRAWER)
        self.assertIn("DrawerScrollOffsetKey", DRAWER)


class AnEdgeSwipeOpensIt(unittest.TestCase):
    def test_the_gesture_is_a_right_screen_edge_recognizer(self) -> None:
        self.assertIn("UIScreenEdgePanGestureRecognizer", TABLE)
        self.assertIn("edge.edges = .right", TABLE)
        self.assertIn("window.addGestureRecognizer(edge)", TABLE)

    def test_the_transcript_table_adds_no_competing_drag_gesture(self) -> None:
        self.assertNotIn(".simultaneousGesture(DragGesture", SCREEN)
        body = SCREEN.split("onEdgeSwipe: {", 1)[1].split("},", 1)[0]
        self.assertIn("showDrawer = true", body)
        self.assertIn("Haptics.impact()", body)

    def test_an_edge_swipe_does_not_read_as_the_reader_parking_the_scroll(self) -> None:
        self.assertIn("parent.followsStream = following", TABLE)
        self.assertNotIn("guard !isDrawerSwipe(value)", SCREEN)


class AForegroundDoesNotBlankTheChat(unittest.TestCase):
    def test_a_ready_re_reads_in_place_rather_than_reselecting(self) -> None:
        body = MODEL.split("private func reconcile(afterReconnect", 1)[1].split("\n    }", 1)[0]
        self.assertIn("refreshHarnessTurnState(bot)", body)
        self.assertIn("await refreshHarnessTranscript(bot)", body)
        self.assertNotIn("await select(sid)", body,
                         "select() empties the transcript first — that is the blank pane")

    def test_the_refresh_never_empties_what_is_on_screen(self) -> None:
        body = MODEL.split("private func refreshHarnessTranscript", 1)[1].split("\n    }\n", 1)[0]
        self.assertNotIn("transcript = []", body)
        self.assertIn("transcript = rows + pending", body,
                      "the host's page is merged with the rows it predates, never assigned over them")
        self.assertIn("transcriptReloads += 1", body,
                      "the shell needs the signal to land at the newest message")

    def test_a_failed_refresh_keeps_the_rows(self) -> None:
        body = MODEL.split("private func refreshHarnessTranscript", 1)[1].split("\n    }\n", 1)[0]
        failure = body.split("catch {", 1)[1]
        self.assertNotIn("transcript = []", failure,
                         "a failed re-read must not invent a data loss")
        self.assertIn("ClientLog.note", failure)

    def test_the_shell_lands_at_the_end_when_the_rows_are_replaced(self) -> None:
        self.assertIn(".onChange(of: model.transcriptReloads)", SCREEN)
        block = SCREEN.split(".onChange(of: model.transcriptReloads)", 1)[1].split("})", 1)[0]
        self.assertIn("if followsStream { settleAtBottom() }", block)


if __name__ == "__main__":
    unittest.main()
