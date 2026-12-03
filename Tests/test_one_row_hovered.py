"""One row under the pointer, ever: the roster's hover has a single owner.

Reported by the owner, with a screenshot of the Mac sidebar: "sometimes when switching between
bots, it seems as if multiple bots got selected, because the mouseover stays with multiple bots".
Several rows kept the hover fill at once, so the list looked like it held two or three selections.

What was actually happening. The list keeps one `hoveredRow` for rooms, findings and hidden bots —
entering a row replaces whatever was lit, so two rows cannot both be hovered. But each *bot* row was
wrapped in `HoverRow`, a small view that kept `@State private var inside` and drew its own fill from
it. SwiftUI delivers `onHover(false)` when the pointer leaves a row; it delivers nothing when the row
leaves the pointer — a scroll under a resting cursor, a row re-created at a different index, a
re-filtered list — so those rows kept their flag and their fill for as long as they lived.

The fix is the one the panel already uses for every other row kind: one hovered key on the list, one
rule for the fill, and the key dropped whenever it cannot still be true (the list scrolled, the
selection moved, the window stopped being key). These tests read the Swift, not the pixels: a Linux
run cannot compile a macOS view, and what is being pinned is an arrangement — where the hover lives
and who is allowed to clear it.

Rules held here:

* the roster and the sessions sheet own exactly one hovered key each, and no row holds a hover flag;
* every row reports entry and exit up through one helper, which replaces on entry — so a lost exit
  can only ever leave the wrong *single* row lit, never two;
* the key is cleared on the three movements that send no exit: a scroll, a selection change, and a
  window that is no longer key (plus the sheet's own filter, which rebuilds the list under the
  pointer);
* the scroll signal is read from AppKit's clip view, because `onScrollPhaseChange` is newer than this
  app's macOS 14 floor;
* a row's fill comes from one function with two facts — selected, then hovered, then neither — and
  the row body never reads the hovered key itself.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAC = ROOT / "Apps" / "DuneMac"

LIST = (MAC / "Sidebar" / "SidebarBotList.swift").read_text(encoding="utf-8")
SHEET = (MAC / "Sidebar" / "BotSessionsSheet.swift").read_text(encoding="utf-8")
HOVER = (MAC / "Support" / "HoverReporter.swift").read_text(encoding="utf-8")


def without_comments(source: str) -> str:
    """The file with its line comments removed.

    The doc comments are where this repo explains the bug it is replacing, so a `not in` assertion
    has to read the code and not the prose that names the old shape.
    """
    return "\n".join(line for line in source.splitlines() if not line.strip().startswith("//"))


def block(source: str, start: str, end: str = "\n    }") -> str:
    """The text from `start` to the first `end` after it."""
    return source.split(start, 1)[1].split(end, 1)[0]


def holds(case: unittest.TestCase, needle: str, source: str, why: str = "this guard pins it") -> None:
    """`assertIn` that names the needle instead of echoing a whole Swift file into the log."""
    case.assertTrue(needle in source, f"{why}: expected {needle!r}")


def absent(case: unittest.TestCase, needle: str, source: str, why: str = "this guard pins it") -> None:
    case.assertNotIn(needle, source, f"{why}: did not expect {needle!r}")


class OneHoveredKey(unittest.TestCase):
    """The roster holds the hover, and it is the only thing that does."""

    def test_the_roster_holds_exactly_one_hover_state(self):
        code = without_comments(LIST)
        owners = re.findall(r"@State private var (\w*[Hh]over\w*)", code)
        self.assertEqual(owners, ["hoveredRow"],
                         "the roster must own one hovered key and no row may keep its own flag")
        absent(self, "HoverRow", code,
               "the per-row hover wrapper is exactly the state that outlived its row")
        absent(self, "@State private var inside", code,
               "a row's own `inside` flag survives a scroll it never hears about")

    def test_every_row_reports_up_through_one_helper(self):
        code = without_comments(LIST)
        hover = block(code, "private func hovering(_ key: String, inside: Bool) {")
        holds(self, "if inside { hoveredRow = key }", hover,
              "entering a row must replace whatever was lit, so a lost exit cannot leave two lit")
        holds(self, "else if hoveredRow == key { hoveredRow = nil }", hover,
              "an exit may only clear the key it owns")

        # Every hovered row kind — room, finding, bot, hidden bot — goes through that helper. An
        # inline `onHover` that branches on its own is the shape this fix deletes.
        absent(self, ".onHover { inside in", code,
               "no row may decide its hover inline")
        self.assertEqual(code.count(".onHover {"), code.count("hovering(") - 1,
                         "every onHover must be a call to `hovering` (one call site per row kind)")

    def test_a_bot_row_reads_the_lists_hover_and_keeps_nothing(self):
        code = without_comments(LIST)
        body = block(code, "private func row(for bot: Bot, isHovered: Bool = false,",
                     "\n    private func hiddenRow")
        self.assertNotIn("hoveredRow", body,
                         "the row body must take the hover as `isHovered`, never read the key itself")
        holds(self, "wakesOnHover: isHovered", body,
              "the face still wakes on the parent's answer, so hover reaches the row it means")

    def test_the_key_is_one_namespace_across_row_kinds(self):
        code = without_comments(LIST)
        for key in ('private func botKey(_ id: String) -> String { "bot-\\(id)" }',
                    'private func roomKey(_ id: RoomSummary.ID) -> String { "room-\\(id)" }',
                    'private func hitKey(_ id: BotSearchHit.ID) -> String { "hit-\\(id)" }',
                    'private func hiddenKey(_ id: String) -> String { "hidden-\\(id)" }'):
            holds(self, key, code, "a shared key namespace is what lets one value name any row")


class HoverIsDroppedWhenItCannotBeTrue(unittest.TestCase):
    """Scroll, selection, and window focus all move the point without sending an exit."""

    def test_the_roster_drops_it_on_a_scroll(self):
        code = without_comments(LIST)
        holds(self, ".reportingScrollMovement { clearHover() }", code,
              "a scroll under a resting pointer sends no `onHover(false)` to the row that leaves")
        clear = block(code, "private func clearHover() {")
        holds(self, "guard hoveredRow != nil else { return }", clear,
              "clearing is guarded, so a scroll does not write state for nothing")
        holds(self, "hoveredRow = nil", clear, "the one owner is what gets cleared")

    def test_the_roster_drops_it_on_a_new_selection(self):
        code = without_comments(LIST)
        holds(self, ".onChange(of: model.selectedBotID) { _, _ in clearHover() }", code,
              "the row that was hovered is no longer the row under the pointer once the bot changes")
        holds(self, ".onChange(of: model.activeRoom?.id) { _, _ in clearHover() }", code,
              "a room taking the selection moves the bot rows' meaning under the pointer")

    def test_the_roster_drops_it_when_the_window_stops_being_key(self):
        code = without_comments(LIST)
        holds(self, "@Environment(\\.controlActiveState) private var controlActive", code,
              "AppKit stops tracking a non-key window and sends no exit for it")
        holds(self, ".onChange(of: controlActive) { _, state in", code,
              "the window's key status is the edge that drops the hover")
        holds(self, "if state != .key { clearHover() }", code,
              "only a key window can have a pointer over a row")

    def test_the_sheet_drops_it_the_same_way(self):
        code = without_comments(SHEET)
        holds(self, ".reportingScrollMovement { clearHover() }", code,
              "the sheet is the same list and scrolls the same way")
        holds(self, ".onChange(of: model.selectedSessionID) { _, _ in clearHover() }", code,
              "resuming a session changes which row is marked OPEN")
        holds(self, ".onChange(of: query) { _, _ in clearHover() }", code,
              "the filter rebuilds the rows under the pointer")
        holds(self, ".onChange(of: controlActive) { _, state in", code,
              "a non-key sheet window keeps no hover")
        holds(self, "if state != .key { clearHover() }", code,
              "only a key window can have a pointer over a row")


class OneFillRule(unittest.TestCase):
    """Selected, hovered, neither — decided in one place, for every row kind."""

    def test_the_fill_answers_selected_before_hovered(self):
        code = without_comments(LIST)
        fill = block(code, "private func rowFill(selected: Bool, hovered: Bool) -> Color {")
        order = [fill.index("Tokens.controlActive"),
                 fill.index("Tokens.controlHover"),
                 fill.index(".clear")]
        self.assertEqual(order, sorted(order),
                         "one fill rule: selected wins, then hovered, then neither — never both")

        sheet = without_comments(SHEET)
        sheet_fill = block(sheet, "private func rowFill(selected: Bool, hovered: Bool) -> Color {")
        self.assertIn("Tokens.controlActive", sheet_fill,
                      "the sheet draws the same three answers as the roster")
        self.assertIn("Tokens.controlHover", sheet_fill, "hover is the second answer")

    def test_every_row_kind_names_its_fill_function(self):
        code = without_comments(LIST)
        for call in (".fill(roomFill(room))", ".fill(hitFill(hit))",
                     ".fill(rowFill(selected: false, hovered: isHovered))",
                     ".fill(botFill(bot,"):
            holds(self, call, code, "a row's fill is one named function, not an inline expression")
        holds(self, "private func roomFill(_ room: RoomSummary) -> Color {", code,
              "the rooms row answers through the shared rule")
        holds(self, "private func hitFill(_ hit: BotSearchHit) -> Color {", code,
              "the finding row answers through the shared rule")
        holds(self, "private func botFill(_ bot: Bot, isHovered: Bool,", code,
              "the bot row answers through the shared rule")

    def test_no_fill_is_decided_where_the_row_cannot_see_the_owner(self):
        for source, name in ((LIST, "SidebarBotList"), (SHEET, "BotSessionsSheet")):
            code = without_comments(source)
            for line in code.splitlines():
                if ".fill(" not in line:
                    continue
                self.assertNotIn("isHovered ?", line,
                                 f"{name}: a ternary hover fill is a second rule")
                self.assertNotIn("isSelected || isKeyboardSelected", line,
                                 f"{name}: the selection and the hover must be one answer")

    def test_the_sheet_holds_one_key_and_no_row_flag(self):
        code = without_comments(SHEET)
        owners = re.findall(r"@State private var (\w*[Hh]over\w*)", code)
        self.assertEqual(owners, ["hoveredID"],
                         "the sheet owns one hovered id, the way the roster owns one key")
        absent(self, ".onHover { inside in", code, "no row decides its hover inline")
        holds(self, ".onHover { hovering(session.id, inside: $0) }", code,
              "the row reports the crossing and reads the answer back")
        holds(self, ".fill(rowFill(selected: isCurrent, hovered: isHovered))", code,
              "the sheet's fill is the same three-answer rule")


class TheScrollSignalIsTheOlderApi(unittest.TestCase):
    """macOS 14 is the floor: the scroll fact comes from AppKit, not the newer phase callback."""

    def test_no_view_reaches_for_scroll_phases(self):
        for source, name in ((LIST, "SidebarBotList"), (SHEET, "BotSessionsSheet")):
            absent(self, "onScrollPhaseChange", without_comments(source),
                   f"{name}: the phase callback is newer than this app's floor")

    def test_the_reporter_watches_the_clip_view(self):
        reporter = without_comments(HOVER)
        holds(self, "struct ScrollMovementReporter: NSViewRepresentable", reporter,
              "the scroll fact is measured from AppKit, as the viewport probe does")
        holds(self, "boundsDidChangeNotification", reporter,
              "a clip view's bounds are what a scroll moves")
        holds(self, "func reportingScrollMovement(_ action: @escaping () -> Void)", reporter,
              "one modifier, so the roster and the sheet spell it the same way")
        holds(self, "postsBoundsChangedNotifications = true", reporter,
              "AppKit only posts when it is asked to")


if __name__ == "__main__":
    unittest.main()
