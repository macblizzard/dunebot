"""Structural guards for iOS bot-list wiring (run without the iOS SDK)."""
from pathlib import Path
import unittest

SOURCE = Path(__file__).resolve().parents[1] / "Apps/DuneMobile/Views/BotListScreen.swift"


class BotListRegressionTests(unittest.TestCase):
    def test_hidden_section_does_not_depend_on_visible_rows(self):
        source = SOURCE.read_text()
        list_body = source.split("        List {", 1)[1].split("        .listStyle", 1)[0]
        self.assertIn("            if showHidden, !hiddenBots.isEmpty {", list_body)
        # The empty state must not swallow a query's message findings: a search whose text
        # matches no bot NAME still has results to show (that was the "third character shows
        # nothing" bug).
        self.assertIn("} else if filtered.isEmpty && trimmedQuery.isEmpty", list_body)

    def test_filter_uses_explicit_reversible_action(self):
        source = SOURCE.read_text()
        self.assertIn("showHidden.toggle()", source)
        self.assertIn('showHidden ? "checkmark"', source)

    def test_bar_holds_search_and_menu_and_no_title(self):
        # The bar carries two round controls and nothing between them — search on the leading
        # corner, the menu on the trailing one — because the icon the user tapped already named
        # the app. The old guard asserted an inline title that the design deliberately dropped.
        source = SOURCE.read_text()
        self.assertIn('ToolbarItem(placement: .topBarLeading)', source)
        self.assertIn('ToolbarItemGroup(placement: .topBarTrailing)', source)
        self.assertIn('.accessibilityLabel("Add or manage")', source)
        self.assertIn('identifier: "botList.settings"', source)
        self.assertNotIn('.navigationBarTitleDisplayMode', source)

    def test_the_chats_label_is_gone_and_the_list_sits_closer(self):
        # "CHATS" over a list of chats said what the rows already were, and cost a line between the
        # bar's buttons and the first bot (reported 2026-11-14). The Mac roster dropped the same
        # caption for the same reason.
        source = SOURCE.read_text()
        self.assertNotIn('listHeading("CHATS")', source)
        self.assertIn('.contentMargins(.top, 2, for: .scrollContent)', source)

    def test_the_top_edge_fades_instead_of_banding(self):
        # The dissolve lives in the bar's own strip and ends where the first row begins. Two shapes
        # were tried and both were wrong in ways the screenshots proved: a mask inside the scroll
        # view inherited that view's safe-area inset and reached two rows down (it HID a bot), and a
        # ramp drawn downward from y = 0 veiled the section labels at rest. So: an overlay, offset
        # upward by the measured bar height, drawn only above the content's first row.
        source = SOURCE.read_text()
        self.assertIn(".overlay(alignment: .top) {", source)
        self.assertIn("if hasRowsToFade { topDissolve }", source)
        fade = source.split("private var topDissolve: some View", 1)[1].split("private var listHeading", 1)[0]
        self.assertIn("LinearGradient(", fade)
        self.assertIn("opacity(0)", fade, "it has to reach clear, or it is a band")
        self.assertIn("proxy.safeAreaInsets.top", fade,
                      "the strip's height must be measured from the bar, not guessed")
        self.assertIn(".offset(y: -bar)", fade,
                      "the dissolve has to sit ABOVE the content's origin, behind the buttons")
        self.assertIn("allowsHitTesting(false)", fade,
                      "the strip must not swallow a tap on the first row")
        self.assertNotIn("topFadeMask", source,
                         "the mask hid the first bot: its inset put the band over the rows")
        # Over an empty list there is nothing to dissolve; a gradient there would only dim the
        # empty state's hero block.
        self.assertIn("hasRowsToFade", source)

    def test_the_category_headings_scroll_with_the_rows(self):
        # `Section(header:)` pins on iOS: the category labels stuck to the bar and the bots slid
        # under them (reported on build 462). The headings are rows now, so nothing pins.
        source = SOURCE.read_text()
        self.assertNotRegex(source, r"\} header: \{",
                            "a pinned section header is back; headings must scroll with the list")
        self.assertIn('scrollingHeading { listHeading(BotGrouping.roomsName.uppercased()) }', source)
        self.assertIn("scrollingHeading { groupHeader(group) }", source)


class TheBarHasSettingsAndACreateMenu(unittest.TestCase):
    """Settings is its own control, immediately left of the +, and the + only adds things.

    He asked for it directly: "move the settings out of the 3dot menu on homescreen of ios app, and
    put it immediately on the left of the 3dot button and also change the 3dot button to a + button
    so that it makes more sense that way". Two properties follow, and both are easy to lose in a
    later tidy-up: the ORDER inside the trailing group (declaration order is screen order, so the
    gear must be declared before the menu) and the ABSENCE of Settings from the menu body.
    """

    def setUp(self) -> None:
        self.source = SOURCE.read_text(encoding="utf-8")
        self.trailing = self.source.split("ToolbarItemGroup(placement: .topBarTrailing) {", 1)[1]
        self.trailing = self.trailing.split("if !app.isPaired {", 1)[0]
        # The menu body only: everything between `Menu {` and the label block that ends it. Slicing
        # on the first `} label: {` would cut at the first Button's label.
        self.menu = self.trailing.split("Menu {", 1)[1]
        self.menu = self.menu.split('Image(systemName: "plus")', 1)[0]
        self.menu = self.menu.rsplit("} label: {", 1)[0]

    def test_the_bottom_pill_holds_usage_settings_and_more(self) -> None:
        pill = self.source.split("private var bottomPill: some View {", 1)[1].split("    private func pillButton", 1)[0]
        for symbol, identifier in (("gauge.with.dots.needle.50percent", "botList.usage"),
                                   ("gearshape", "botList.settings"),
                                   ("square.grid.2x2", "botList.more")):
            self.assertIn(f'pillButton("{symbol}"', pill)
            self.assertIn(f'identifier: "{identifier}"', pill)
        self.assertIn(".duneGlass(Capsule(), interactive: true)", pill)
        self.assertNotIn("showAppSettings = true", self.trailing)
        self.assertNotIn("gearshape", self.trailing)

    def test_settings_is_not_a_row_in_the_menu(self) -> None:
        self.assertNotIn("showAppSettings", self.menu)
        self.assertNotIn('Label("Settings"', self.menu)

    def test_the_menu_wears_a_plus(self) -> None:
        label = self.trailing.rsplit("} label: {", 1)[1]
        self.assertIn('Image(systemName: "plus")', label)
        self.assertNotIn('Image(systemName: "ellipsis")', label)

    def test_the_menu_still_holds_everything_that_adds_or_maintains(self) -> None:
        for row in ("Hidden bots", "Add bot", "Manage bots", "Add category",
                    "New group chat", "Mark all as read"):
            self.assertIn(row, self.menu, f"the menu lost {row!r} when Settings moved out")


    def test_hidden_bots_sits_at_the_foot_beside_mark_all_as_read(self) -> None:
        # "put the hidden bots option before the mark all as read on the + buttons list, right now it
        # comes on top": the menu opens from a +, so it opens with the things that add; the two
        # list-wide switches close it together.
        hidden = self.menu.index("Hidden bots")
        mark = self.menu.index("Mark all as read")
        group = self.menu.index("New group chat")
        self.assertLess(group, hidden, "Hidden bots moved below the create actions")
        self.assertLess(hidden, mark, "Hidden bots sits immediately above Mark all as read")
        tail = self.menu[hidden:]
        self.assertNotIn("Add bot", tail, "the two switches are the last thing in the menu")
