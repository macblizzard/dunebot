"""The bot list's ＋ lights up under the pointer, every time, and takes every press.

Reported 2026-11-25 ("no mouseover effect, and sometimes click doesnt take") and again as a stuck
hover. Three fixes followed, each answering one symptom:

* the ＋ was the one control in the row with **no hover treatment at all**, while the bell beside it
  gets `hoverFill` from `DuneIconButton`;
* the title-bar band behind the row was a full-width `TitlebarDragArea()`, an AppKit `NSView` whose
  `mouseDown` takes the press and runs the window's drag loop. A band drawn *under* a control is a
  band that can eat that control's click. The band now stops where the verbs begin;
* the hover was wired `.onHoverCompat` on a borderless `Menu`, then moved to an `NSTrackingArea`
  behind it (`HoverReporter`). That reported both crossings but the press still resolved through the
  label's content shape inside the scroll view: the centre of the square was dead while its edges
  worked, and the resting `control` fill read as a permanently hovered button on a #0A0A0A panel.

The arrangement pinned here is the one that ended it — draw in SwiftUI, give the input to AppKit:

* one transparent `NSView` (`PointerButton`) laid over the square returns **itself** from `hitTest`,
  so its bounds are the press target, and installs its own tracking area so it hears both crossings;
* `onPress` fires on `mouseDown`, and the menu is popped at the pointer, so the menu's tracking loop
  owns the mouse-up;
* at rest the square has no fill and no hairline — hover *adds* both, plus the full-ink glyph.

The Swift sources are read as text here because none of this is something a Linux test can call:
there is no Swift toolchain in this checkout, and what a tracking area does is AppKit's.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

MAC = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift").read_text(encoding="utf-8")
IOS = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")
CONTROLS = (ROOT / "Sources" / "DuneUI" / "Controls.swift").read_text(encoding="utf-8")
COMPONENTS = (ROOT / "Sources" / "DuneUI" / "Components.swift").read_text(encoding="utf-8")
DRAG = (ROOT / "Apps" / "DuneMac" / "Support" / "TitlebarDragArea.swift").read_text(encoding="utf-8")
POINTER = (ROOT / "Apps" / "DuneMac" / "Support" / "PointerButton.swift").read_text(encoding="utf-8")

# The band's height, written the same way the row's is: the traffic-light strip, a 30 pt icon row,
# and `barInset` above and below it.
BAND_HEIGHT = "WorkspaceShell.titlebarStrip + 30 + Self.barInset * 2"


def block(source: str, opening: str, closing: str) -> str:
    """The text between one declaration and the next marker, exclusive."""
    assert opening in source, f"{opening!r} is gone"
    tail = source.split(opening, 1)[1]
    assert closing in tail, f"{closing!r} did not follow {opening!r}"
    return tail.split(closing, 1)[0]


class ThePressBelongsToOneAppKitView(unittest.TestCase):
    """No `Menu`, no `Button`, no reporter behind one: the overlay *is* the target."""

    def setUp(self) -> None:
        self.plus = block(MAC, "private var addMenu: some View {", "    /// The top of the list's dissolve")

    def test_the_plus_is_drawn_not_a_menu(self) -> None:
        self.assertNotIn("Menu {", self.plus,
                         "a borderless Menu is an NSPopUpButton whose cell owns the highlight and "
                         "hit-tests its title rect, not the square")
        self.assertNotIn(".menuStyle(", self.plus)
        self.assertIn('Image(systemName: "plus")', self.plus)

    def test_the_input_goes_to_a_pointer_button_overlay(self) -> None:
        self.assertIn("PointerButton(label: \"Bot list menu\"", self.plus)
        self.assertIn("onHover: { isAddMenuHovered = $0 }", self.plus)
        self.assertIn("onPress: { presentAddMenu() }", self.plus)
        self.assertNotIn("HoverReporter", self.plus.split("private func presentAddMenu", 1)[0],
                         "the tracking-area-behind-a-control shape came back")

    def test_the_view_answers_for_its_own_whole_box(self) -> None:
        self.assertIn("struct PointerButton: NSViewRepresentable", POINTER)
        hit = block(POINTER, "override func hitTest(_ point: NSPoint) -> NSView? {", "\n        }")
        self.assertIn("bounds.contains(convert(point, from: superview)) ? self : nil", hit,
                      "the view must return itself inside its bounds and nil outside them, or it "
                      "either misses the centre or swallows a neighbour's press")

    def test_a_press_fires_on_the_way_down(self) -> None:
        self.assertIn("override func mouseDown(with event: NSEvent) { onPress?() }", POINTER)
        self.assertIn("override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }", POINTER)
        # The menu is popped where the press just was, in screen coordinates (`in: nil`).
        self.assertIn("menu.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil)", MAC)

    def test_the_menu_target_outlives_the_popup(self) -> None:
        # `NSMenuItem.target` is not a strong reference: the router is held while `popUp` tracks.
        present = block(MAC, "private func presentAddMenu() {", "\n    }")
        self.assertIn("addMenuRouter = router", present)
        self.assertIn("addMenuRouter = nil", present)
        self.assertLess(present.index("addMenuRouter = router"), present.index("popUp("))
        self.assertGreater(present.index("addMenuRouter = nil"), present.index("popUp("))


class TheHoverIsVisibleAtAGlance(unittest.TestCase):
    """Hover adds fill, hairline and ink; rest carries no chrome at all."""

    def setUp(self) -> None:
        self.plus = block(MAC, "private var addMenu: some View {", "    /// The top of the list's dissolve")

    def test_the_rest_fill_is_nothing(self) -> None:
        self.assertIn(".fill(isAddMenuHovered ? Tokens.controlHover : Color.clear)", self.plus,
                      "a resting fill on this panel reads as a permanently hovered button")

    def test_the_rest_hairline_is_nothing(self) -> None:
        self.assertIn(".strokeBorder(isAddMenuHovered ? Tokens.borderStrong : Color.clear, lineWidth: 1)",
                      self.plus)

    def test_the_glyph_steps_from_a_dimmed_rest_to_full_ink(self) -> None:
        self.assertIn(".foregroundStyle(isAddMenuHovered ? Tokens.textPrimary : Tokens.textSecondary)",
                      self.plus)

    def test_all_three_move_together(self) -> None:
        self.assertEqual(self.plus.count("isAddMenuHovered ?"), 3,
                         "the hover must change exactly the fill, the glyph and the border")

    def test_a_window_opens_at_rest(self) -> None:
        # A window that opens with the pointer already over the ＋ must not start bright.
        self.assertIn(".onAppear { isAddMenuHovered = false }", self.plus)


class TheTrackingAreaHearsBothWays(unittest.TestCase):
    """Enter and exit both reach SwiftUI, so a fast pass cannot leave it bright."""

    def test_the_area_watches_both_directions_while_key(self) -> None:
        for option in (".mouseEnteredAndExited", ".activeInKeyWindow", ".inVisibleRect"):
            self.assertIn(option, POINTER, f"the tracking area is missing {option}")
        self.assertIn("removeTrackingArea(", POINTER,
                      "two areas on one view are two exits for every leave")

    def test_enter_reports_true_and_exit_reports_false(self) -> None:
        entered = block(POINTER, "override func mouseEntered(with event: NSEvent) {", "}")
        exited = block(POINTER, "override func mouseExited(with event: NSEvent) {", "}")
        self.assertIn("report(true)", entered)
        self.assertIn("report(false)", exited)

    def test_a_crossing_is_not_the_only_way_to_learn_the_truth(self) -> None:
        # Rebuilt under a resting pointer there is no crossing, so the pointer is read once.
        install = block(POINTER, "override func updateTrackingAreas() {", "override func mouseEntered")
        self.assertIn("syncToPointer()", install)
        self.assertIn("mouseLocationOutsideOfEventStream", POINTER)

    def test_a_window_that_stops_being_key_clears_it(self) -> None:
        self.assertIn("NSWindow.didResignKeyNotification", POINTER)
        self.assertIn("NSWindow.didBecomeKeyNotification", POINTER)

    def test_an_open_menu_neither_holds_it_bright_nor_leaves_it_dim(self) -> None:
        # A menu runs its own event loop in its own window: neither crossing is guaranteed, so both
        # ends of the menu's tracking are read and the state re-sampled after.
        for name in ("didBeginTrackingNotification", "didEndTrackingNotification"):
            self.assertIn(f"NSMenu.{name}", POINTER)
        end = block(POINTER, "NSMenu.didEndTrackingNotification,", "},")
        self.assertIn("syncToPointer()", end)

    def test_a_repeated_crossing_is_not_a_state_write(self) -> None:
        report = block(POINTER, "private func report(_ inside: Bool) {", "private func removeWindowObservers")
        self.assertIn("guard reported != inside", report)
        self.assertIn("onHover?(inside)", report)
        self.assertNotIn("if inside", report)


class TheMenuKeepsEveryVerb(unittest.TestCase):
    """The NSMenu replacement is the same menu: one row per verb, in the row's order."""

    def setUp(self) -> None:
        self.router = block(MAC, "func menu(showsHidden: Bool, hasUnread: Bool) -> NSMenu {", "\n    }")

    def test_every_verb_is_there(self) -> None:
        for title in ("Add bot…", "Start group chat…", "Manage bots…", "New category…",
                      "Show hidden bots", "Mark all as read"):
            self.assertIn(f'"{title}"', self.router, f"{title} left the ＋'s menu")

    def test_the_switch_and_the_disabled_row_survive(self) -> None:
        self.assertIn('let hidden = add(menu, .hidden, "Show hidden bots"', self.router)
        self.assertIn("hidden.state = showsHidden ? .on : .off", self.router)
        self.assertIn("read.isEnabled = hasUnread", self.router,
                      "Mark all as read must be disabled when nothing is unread")

    def test_the_verbs_call_the_same_doors(self) -> None:
        present = block(MAC, "private func presentAddMenu() {", "\n    }")
        for closure in ("store.isAddBotPresented = true",
                        "store.isStartGroupChatPresented = true",
                        "store.isManageBotsPresented = true",
                        "BotMenuRouter.shared.requestNewCategory()",
                        "showsHiddenBots.toggle()",
                        "store.model.markAllRead()"):
            self.assertIn(closure, present, f"{closure} is no longer wired")

    def test_each_row_carries_its_glyph(self) -> None:
        self.assertIn('NSImage(systemSymbolName: symbol, accessibilityDescription: title)', MAC)


class ThePlusAndTheBellAreTheSameFamily(unittest.TestCase):
    """The neighbouring reference: a plain `DuneIconButton` with a shared hover fill."""

    def setUp(self) -> None:
        self.bell = block(MAC, "private var notificationsButton: some View {", "    // MARK: Floor")

    def test_the_bell_brightens_its_fill(self) -> None:
        self.assertIn('DuneIconButton("bell"', self.bell)
        self.assertIn(".hoverFill(rest: .clear, hover: Tokens.controlHover", CONTROLS)
        self.assertIn(".onHoverCompat { hovering = $0 }", COMPONENTS,
                      "hover is one implementation (`HoverFill`), not a second copy per control")

    def test_both_verbs_have_a_hover(self) -> None:
        plus = block(MAC, "private var addMenu: some View {", "    /// The top of the list's dissolve")
        for name, source, treatment in (("notificationsButton", self.bell, "DuneIconButton("),
                                        ("addMenu", plus, "PointerButton(")):
            with self.subTest(control=name):
                self.assertIn(treatment, source, f"{name} has no hover treatment")


class TheTitleBarBandCannotReachAControl(unittest.TestCase):
    """The band is a title bar everywhere the row is empty — and nothing where a control is."""

    def setUp(self) -> None:
        self.header = block(MAC, "private var header: some View {", "    /// Everything waiting")
        self.band = block(self.header, ".background(alignment: .top) {", ".onPreferenceChange")
        self.verbs = block(self.header, "// The verbs as one measured box.", "Color.clear.preference")

    def test_the_catcher_is_still_a_title_bar(self) -> None:
        self.assertIn("TitlebarDragArea()", self.band)
        self.assertIn(f".frame(height: {BAND_HEIGHT})", self.band)
        self.assertIn("window.performDrag(with: event)", DRAG)

    def test_the_band_stops_at_the_verbs(self) -> None:
        self.assertIn("Color.clear", self.band,
                      "the band runs under the verbs again: a drag view there eats their clicks")
        self.assertIn(".frame(width: verbsWidth + Self.barInset)", self.band,
                      "the hole in the band does not reach the verbs' leading edge")
        drag = self.band.index("TitlebarDragArea()")
        keep_out = self.band.index("Color.clear")
        width = self.band.index(".frame(width: verbsWidth + Self.barInset)")
        self.assertLess(drag, keep_out)
        self.assertLess(keep_out, width)

    def test_no_control_is_drawn_inside_the_catcher(self) -> None:
        for control in ("notificationsButton", "usageButton", "addMenu", "DuneIconButton", "PointerButton"):
            self.assertNotIn(control, self.band, f"{control} is inside the title-bar band")

    def test_the_keep_out_is_measured_not_typed(self) -> None:
        self.assertIn("Color.clear.preference(key: VerbsWidthKey.self, value: proxy.size.width)",
                      self.header)
        self.assertIn("if abs(width - verbsWidth) > 0.5 { verbsWidth = width }", self.header)
        self.assertNotIn("frame(width: 62)", self.band)

    def test_the_row_is_the_bell_the_gauge_and_the_plus(self) -> None:
        # Three verbs since 2026-12-07: what is waiting, what is left, and what can be started.
        inner = self.verbs.split("HStack(spacing: 2) {", 1)[1].split("}", 1)[0]
        children = [line.strip() for line in inner.strip().splitlines() if line.strip()]
        self.assertEqual(children, ["notificationsButton", "usageButton", "addMenu"])


class TheClickBoxIsTheDrawnBox(unittest.TestCase):
    """A press anywhere on the 30 pt square is the ＋'s — edges and corners included."""

    def setUp(self) -> None:
        self.plus = block(MAC, "private var addMenu: some View {", "    /// The top of the list's dissolve")

    def test_the_visual_box_and_the_press_box_are_the_same(self) -> None:
        # The overlay is applied to the same framed square the fill is drawn in, so what the hand
        # aims at and what receives the press cannot drift apart.
        frame = self.plus.index(".frame(width: BarIconScale.of(24), height: BarIconScale.of(24))")
        overlay = self.plus.index(".overlay(\n                PointerButton(")
        self.assertLess(frame, overlay, "the press target must cover the framed square")
        self.assertIn("RoundedRectangle(cornerRadius: BarIconScale.of(7), style: .continuous)",
                      self.plus)

    def test_the_bell_is_the_same_box(self) -> None:
        icon = CONTROLS.split("public struct DuneIconButton", 1)[1]
        body = block(icon, "public var body: some View {", "/// An inline text action")
        frame = body.index(".frame(width: side, height: side)")
        hover = body.index(".hoverFill(rest: .clear, hover: Tokens.controlHover")
        shape = body.index(".contentShape(Rectangle())")
        self.assertLess(frame, hover)
        self.assertLess(hover, shape)


class ThePhoneIsUntouched(unittest.TestCase):
    """The Mac panel's own view; nothing here is shared with the phone's list."""

    def test_the_phone_has_none_of_this(self) -> None:
        for identifier in ("isAddMenuHovered", "VerbsWidthKey", "didBeginTrackingNotification",
                           "PointerButton", "NSTrackingArea"):
            self.assertNotIn(identifier, IOS, f"{identifier} leaked into the phone's list")

    def test_the_phones_plus_keeps_its_toolbar_behaviour(self) -> None:
        add = block(IOS, 'Image(systemName: "plus")', ".accessibilityIdentifier(\"botList.add\")")
        self.assertIn(".frame(width: Geometry.touchTarget, height: Geometry.touchTarget)", add)
        self.assertIn(".buttonStyle(.plain)", add)
        self.assertNotIn("onHover", add, "there is no pointer on the phone")


class TheComposerStillOffersBothDoors(unittest.TestCase):
    """The two-entry attach menu (Photos, Files), not the single panel that replaced it."""

    def test_the_menu_has_a_photos_entry_and_a_files_entry(self) -> None:
        menu = ROOT / "Apps" / "DuneMac" / "Conversation" / "MacAttachmentMenu.swift"
        self.assertTrue(menu.exists(), "the two-entry attach menu is gone again")
        source = menu.read_text(encoding="utf-8")
        self.assertIn("Photos", source)
        self.assertIn("Files", source)

    def test_the_single_panel_is_gone(self) -> None:
        picker = ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerPicker.swift"
        self.assertFalse(picker.exists(), "the single-panel picker is back; the menu is what he asked for")


if __name__ == "__main__":
    unittest.main()
