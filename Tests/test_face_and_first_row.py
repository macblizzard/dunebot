"""The face is one of eight shipped bodies, and the first row is on the traffic lights' line.

Both are appearance rules that a compiler cannot see and a screenshot review keeps having to
re-check, so they are pinned here: the body is filled and carries exactly two eyes, the eight shapes
are the reference's own path data, the picker offers them, and the chrome's top line is arithmetic
that adds up.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path
from _daemon import DAEMON, ROOT, require
require(DAEMON / "src/bridge_routes.rs")

ROOT = Path(__file__).resolve().parents[1]


def source(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text()


GALLERY = source("Sources", "DuneUI", "BotIconGallery.swift")
SHAPES = source("Sources", "DuneUI", "BotAvatarShape.swift")
AVATAR = source("Sources", "DuneUI", "BotAvatarView.swift")
HEADER = source("Apps", "DuneMac", "Conversation", "ConversationHeader.swift")
SIDEBAR = source("Apps", "DuneMac", "Sidebar", "BotSidebarView.swift")
ROOTVIEW = source("Apps", "DuneMac", "Workspace", "WorkspaceRoot.swift")
PANEL = source("Apps", "DuneMac", "Workspace", "MacBotPanel.swift")
# The host service is the Rust crate in `duned/` now; faces are stored by `bridge_routes.rs`.
BRIDGE = (DAEMON / "src" / "bridge_routes.rs").read_text(encoding="utf-8")


class TheFaceIsAShippedBody(unittest.TestCase):
    def test_the_body_is_filled_and_carries_two_eyes(self) -> None:
        # One solid mass with the two bars cut out of it — the same drawing the reference ships.
        renderer = source("Sources", "DuneUI", "BotFace", "BotFaceShapeView.swift")
        self.assertIn("resolved.shape.path(inSide: size)", AVATAR)
        self.assertIn("facePath.fill(bodyColor)", renderer)
        self.assertIn("geometry.eyes.bars", renderer)
        self.assertIn("BotAvatarPalette.eyeTone(forBody: bodyHex)", AVATAR)

    def test_the_line_art_and_the_old_portrait_are_gone(self) -> None:
        # A ring around a ring around a body was the old drawing; the mass is the whole mark now, and
        # there is exactly one face system in the tree.
        self.assertNotIn("BotIconPortrait", GALLERY)
        self.assertNotIn("BotSilhouette", AVATAR)
        self.assertNotIn("public enum BotIcon", GALLERY)

    def test_the_eight_shapes_are_the_reference_paths(self) -> None:
        order = re.search(r"case hex, wedge, squircle, tablet, pebble, blob, teardrop, cloud", SHAPES)
        self.assertIsNotNone(order, "the shipped order is the index order a shape_N refers to")
        for kind in ("case .hex", "case .wedge", "case .squircle", "case .tablet",
                     "case .pebble", "case .blob", "case .teardrop", "case .cloud"):
            self.assertIn(kind, SHAPES, f"{kind} has no path")

    def test_the_host_stores_a_face_the_apps_draw(self) -> None:
        # Retargeted from `dune_bridge/bot_icons.py` (deleted with the Python bridge): one string,
        # `#RRGGBB::shape_N`, kept per bot in the host's own document. NOTE: duned stores the
        # string as sent — it does not re-validate the grammar the way the bridge's `AVATAR` regex
        # did; that difference is reported with this change.
        self.assertIn('const DOC_ICONS: &str = "bot_icons"', BRIDGE)
        self.assertIn('body.get("avatar").and_then(|v| v.as_str())', BRIDGE)
        # The entry is merged rather than replaced, because a face can now travel beside a generated
        # avatar (`definition`/`color`); the string is still stored under `avatar`, unchanged.
        self.assertIn('entry["avatar"] = json!(avatar)', BRIDGE)
        self.assertIn("faces.insert(bot, entry)", BRIDGE)

    def test_the_picker_offers_eight_bodies_and_the_palette(self) -> None:
        picker = GALLERY.split("public struct BotFacePicker", 1)[1]
        self.assertIn("count: 8", picker)
        self.assertIn("ForEach(BotAvatarShape.shipped.indices, id: \\.self)", picker)
        self.assertIn("BotAvatarPalette.colors", picker)
        # A live preview, drawn by the same view every other surface uses.
        self.assertIn("BotAvatarView(identity: identity, color: draft.raw, activity: .idle, size: 76)",
                      picker)

    def test_a_choice_round_trips_as_the_reference_string(self) -> None:
        # `#RRGGBB::shape_N`, built in one place and read back through the module's own parser.
        self.assertIn("public static func make(colorHex: String, shapeIndex: Int) -> BotFaceChoice", GALLERY)
        self.assertIn("normalisedHex(colorHex)", GALLERY)
        self.assertIn("::shape_", GALLERY)
        self.assertIn("public var stored: BotAvatarStoredValue { BotAvatarIdentity.parse(raw) }", GALLERY)


class TheFirstRowIsOnTheLightsLine(unittest.TestCase):
    def test_the_strip_and_the_row_add_up_to_the_pill_centre(self) -> None:
        # 4 pt strip + the row; the row's 30 pt icon is centred in it, so its centre is
        # titlebarStrip + barInset + 15 — the same line the chat header's pill sits on.
        strip = re.search(r"static let titlebarStrip: CGFloat = (\d+)", ROOTVIEW)
        self.assertIsNotNone(strip)
        self.assertEqual(int(strip.group(1)), 4)
        self.assertIn(".frame(height: WorkspaceShell.titlebarStrip + 30 + Self.barInset * 2)", SIDEBAR)
        self.assertIn(".frame(width: width, height: Geometry.chatHeaderPill + 2)", HEADER)

    def test_the_drag_band_is_its_own_and_the_window_moves_by_its_background(self) -> None:
        self.assertIn("static let dragStrip: CGFloat = 6", ROOTVIEW)
        self.assertIn(".frame(height: WorkspaceShell.dragStrip)", ROOTVIEW)
        self.assertIn("isMovableByWindowBackground = true",
                      source("Apps", "DuneMac", "Support", "TitlebarDragArea.swift"))


class ThePanelStaysAboutTheBot(unittest.TestCase):
    def test_no_palette_no_settings_no_shortcut_hints(self) -> None:
        self.assertNotIn('row("Command palette"', PANEL)
        self.assertNotIn('row("Settings"', PANEL)
        self.assertNotIn('detail: "⌘', PANEL)

    def test_the_pill_carries_no_dots(self) -> None:
        pill = HEADER.split("private func pill(width: CGFloat)", 1)[1]
        self.assertNotIn('systemName: "ellipsis"', pill)


if __name__ == "__main__":
    unittest.main()


class TheLaunchIsAConversation(unittest.TestCase):
    """A paired host is dialled at launch, and the last conversation is what comes back."""

    STORE = source("Apps", "DuneMac", "Workspace", "WorkspaceStore.swift")
    APP = source("Apps", "DuneMac", "DuneMacApp.swift")

    def test_the_window_dials_a_paired_host_without_being_asked(self) -> None:
        self.assertIn("await store.connectOnLaunchIfPaired()", self.APP)
        self.assertIn("func connectOnLaunchIfPaired() async", self.STORE)
        # …and not while a launch with several saved hosts is still asking which one.
        self.assertIn("guard isPaired, !connectAttempted, !didDisconnectThisRun, !isHostChoicePending "
                      "else { return }",
                      self.STORE)

    def test_an_explicit_disconnect_survives_the_next_launch(self) -> None:
        # The one thing that stops the dial is the user's own Disconnect.
        self.assertIn("didDisconnectThisRun = true", self.STORE)
        self.assertIn("didDisconnectThisRun = false", self.STORE)

    def test_the_last_bot_comes_back(self) -> None:
        self.assertIn('"dunebot.lastBot.', self.STORE)
        self.assertIn("func restoreLastBot()", self.STORE)
        self.assertIn("rememberGraphite()", self.STORE)
        # Restored before the "nothing on screen yet" open, so the two do not both open a bot.
        restore = self.STORE.index("restoreLastBot()")
        needed = self.STORE.index("await openConversationIfNeeded()")
        self.assertLess(restore, needed)

    def test_connecting_is_not_not_connected(self) -> None:
        sidebar = source("Apps", "DuneMac", "Sidebar", "BotSidebarView.swift")
        # The caption claims the host, not a state of the engine's socket: dialling is CONNECTING,
        # and the alternative is the host not answering — never "not connected" to the engine.
        self.assertIn('model.connection == .connecting ? "CONNECTING" : "CAN\'T REACH THE HOST"', sidebar)
        self.assertNotIn('"NOT CONNECTED"', sidebar)


class ThePanelIsOnlyVerbs(unittest.TestCase):
    PANEL = source("Apps", "DuneMac", "Workspace", "MacBotPanel.swift")

    def test_the_header_is_the_phones_header(self) -> None:
        # It used to be a lone ✕ on the argument that the pill already says the name. True — and the
        # panel still looked like a settings column rather than the page the phone opens from the
        # same pill, so the face and the name are back, with Edit beside them (2026-11-14).
        self.assertIn("BotAvatarView(identity: bot.id", self.PANEL)
        self.assertIn("size: 56", self.PANEL)
        self.assertIn('Text(bot?.displayName ?? "No bot")', self.PANEL)
        self.assertIn('Text("Edit")', self.PANEL)
        self.assertIn("store.openSettings(for: bot)", self.PANEL)

    def test_no_connection_row(self) -> None:
        self.assertNotIn("connectionRow", self.PANEL)
        self.assertNotIn('"Disconnect"', self.PANEL)
        self.assertNotIn('"Pair host…"', self.PANEL)

    def test_the_close_button_stays(self) -> None:
        self.assertIn('DuneIconButton("xmark", label: "Close the bot panel"', self.PANEL)


class ThePhoneFloatsLikeTheWindow(unittest.TestCase):
    """The phone's chat is the desktop's arrangement: chrome over the transcript, not around it."""

    CHAT = source("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    MAC_SCROLL = source("Apps", "DuneMac", "Conversation", "TranscriptScroll.swift")

    def test_no_navigation_bar_and_the_three_dots_is_the_drawer_door(self) -> None:
        self.assertIn(".toolbar(.hidden, for: .navigationBar)", self.CHAT)
        self.assertNotIn("ToolbarItem(placement: .topBarTrailing)", self.CHAT)
        # The ⋯ floats in the header (not a toolbar item) and opens the same drawer the pill does.
        header = self.CHAT.split("private var floatingTop: some View", 1)[1].split("private var pill", 1)[0]
        self.assertIn('Image(systemName: "ellipsis")', header)
        self.assertIn("showDrawer.toggle()", header)
        self.assertIn('accessibilityIdentifier("chatMoreButton")', header)

    def test_the_pill_is_the_door(self) -> None:
        pill = self.CHAT.split("private var pill: some View", 1)[1]
        self.assertIn("showDrawer.toggle()", pill)
        self.assertIn('accessibilityIdentifier("chatDrawerButton")', pill)

    def test_the_transcript_runs_behind_both_ends(self) -> None:
        self.assertIn(".overlay(alignment: .top) {", self.CHAT)
        self.assertIn("floatingTop", self.CHAT)
        self.assertIn("header: AnyView(floatingTop.environmentObject(app))", self.CHAT)
        self.assertIn(".overlay(alignment: .bottom)", self.CHAT)
        self.assertIn("floatingComposer", self.CHAT)
        # No safe-area insets: those are what clipped the transcript short of the chrome.
        self.assertNotIn(".safeAreaInset(edge: .top", self.CHAT)
        self.assertNotIn(".safeAreaInset(edge: .bottom", self.CHAT)
        # The table's bottom content inset leaves room for the floating composer.
        self.assertIn("ChatTranscriptHost(rows: chatTableRows", self.CHAT)
        self.assertIn("bottomInset: transcriptBottomInset", self.CHAT)

    def test_the_composer_no_longer_draws_a_rule(self) -> None:
        composer = self.CHAT.split("private var composerArea: some View", 1)[1]
        head = composer.split("if let reply = model.replyTarget", 1)[0]
        self.assertNotIn("Hairline(", head)

    def test_the_mac_stops_following_new_messages(self) -> None:
        # Off while the blank-out is chased: a scroll request per token is the shape of the bug.
        self.assertIn("static let followsNewMessages = false", self.MAC_SCROLL)
        follow = self.MAC_SCROLL.split("private func follow(", 1)[1]
        self.assertIn("guard Self.followsNewMessages else { return }", follow)


class ThePhoneKeepsItsWayBack(unittest.TestCase):
    """Hiding the bar must not take the swipe with it, and the chrome is a thumb's target."""

    CHAT = source("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    DRAWER = source("Apps", "DuneMobile", "Views", "ConversationDrawer.swift")
    ENabler = source("Apps", "DuneMobile", "Views", "PopGestureEnabler.swift")

    def test_swipe_release_discards_a_flick_after_a_pause(self) -> None:
        release = self.ENabler.split("override func touchesEnded", 1)[1].split("state = .ended", 1)[0]
        # A short drag can exceed the speed threshold, then stop until lift-off.
        self.assertIn("touch.timestamp - lastTime > 0.1", release)
        self.assertIn("speedX = 0", release)
        self.assertIn("travel = max(0, touch.location(in: view).x - start.x)", release)

    def test_the_swipe_back_is_restored(self) -> None:
        # UIKit refuses the interactive pop while the bar is hidden; ours owns the gesture.
        self.assertIn(".restoresSwipeBack(enabled: !showDrawer)", self.CHAT)
        # A recogniser that reads the touches itself (shouldBegin can be asked with zero
        # translation), plus the left-edge recogniser for the edge band.
        self.assertIn("SwipeBackRecognizer(target: self", self.ENabler)
        self.assertIn("UIScreenEdgePanGestureRecognizer", self.ENabler)
        self.assertIn("edge.edges = .left", self.ENabler)
        self.assertIn("let target = navigation.view", self.ENabler)
        # Both drive a finger-tracked interactive pop with our own slide animator.
        self.assertIn("UIPercentDrivenInteractiveTransition", self.ENabler)
        self.assertIn("SlidePopAnimator", self.ENabler)
        self.assertIn("interactionControllerFor", self.ENabler)
        # Both system pop recognisers stay off: ours is the only pop.
        self.assertIn("interactivePopGestureRecognizer?.isEnabled = false", self.ENabler)
        self.assertIn("interactiveContentPopGestureRecognizer?.isEnabled = false", self.ENabler)
        # The transcript's scroll pan waits for ours; touches are not cancelled.
        self.assertIn("cancelsTouchesInView = false", self.ENabler)
        self.assertNotIn("require(toFail: swipe)", self.ENabler)
        self.assertIn("Simultaneous recognition keeps", self.ENabler)
        self.assertIn("abs(t.x) > abs(t.y)", self.ENabler)

    def test_the_swipe_pop_keeps_swiftuis_path_in_step(self) -> None:
        # The finger-tracked pop runs on UIKit's navigation controller, which does not shrink
        # SwiftUI's bound path: the path stayed [bot], a tap on that same row removed and re-added
        # the same value (no push), and the row sat on "Opening…" with dead taps. A completed pop
        # must post the sync notice; a cancelled one must not; the stack's owner drops the last.
        app = source("Apps", "DuneMobile", "DuneMobileApp.swift")
        self.assertIn("let finished = !transitionContext.transitionWasCancelled", self.ENabler)
        self.assertIn("self.onComplete?(finished)", self.ENabler)
        self.assertIn("owner?.popTransitionFinished(completed: finished)", self.ENabler)
        finish = self.ENabler.split("func popTransitionFinished", 1)[1].split("// MARK: Handlers", 1)[0]
        self.assertIn("guard completed else { return }", finish)
        self.assertIn("NotificationCenter.default.post(name: .duneSwipePopCompleted, object: nil)", finish)
        self.assertIn("static let duneSwipePopCompleted", self.ENabler)
        self.assertIn("publisher(for: .duneSwipePopCompleted)", app)
        self.assertIn("guard path.count > 0 else { return }", app)
        self.assertIn("path.removeLast()", app)

    def test_a_stale_open_marker_cannot_wedge_a_row(self) -> None:
        # The marker a tap sets must never outlive the open it stood for: a stale one (no open
        # task behind it) is cleared by the next tap, a joiner clears an ownerless gate, and the
        # deadline clears it too so the row stops saying "Opening…" and the Retry path works.
        model = source("Sources", "DuneAppKit", "AppModel.swift")
        begin = model.split("public func beginOpen(_ botID: String) -> Bool {", 1)[1] \
            .split("/// Ask the host to open this bot's harness", 1)[0]
        self.assertIn("if openingBotID == botID {", begin)
        self.assertIn("guard openTask == nil else { return false }", begin)
        opennow = model.split("public func openNow(_ botID: String) async -> SessionID? {", 1)[1] \
            .split("/// Leave an open.", 1)[0]
        self.assertIn("let result = await inFlight.value", opennow)
        self.assertIn("if openingBotID == botID, openTask == inFlight {", opennow)
        self.assertIn("self.openingBotID = nil", opennow)

    def test_the_composer_floats_so_it_has_no_border(self) -> None:
        self.assertIn("floats: true", self.CHAT)

    def test_the_chrome_is_a_thumbs_target(self) -> None:
        self.assertIn(".frame(height: 52)", self.CHAT)          # the pill
        self.assertIn("size: 32,", self.CHAT)                   # its portrait
        self.assertIn(".frame(width: 44, height: 44)", self.CHAT)  # the back pill

    def test_the_drawer_names_the_bot_once(self) -> None:
        # The pill is not beside it any more — the page covers the chat — so the page says whose
        # page it is, with one Edit verb, and never the description.
        self.assertIn("Text(title)", self.DRAWER)
        self.assertNotIn("if let subtitle", self.DRAWER)
        self.assertIn('Text("Edit")', self.DRAWER)


class TheChromeIsGlass(unittest.TestCase):
    """Liquid Glass where the OS has it, the theme's surface where it does not — one shape either way."""

    CHAT = source("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    GLASS = source("Sources", "DuneUI", "LiquidGlass.swift")
    COMPOSER = source("Sources", "DuneUI", "Composer.swift")

    def test_the_helper_is_the_platform_s_glass(self) -> None:
        # The hand-built wash-and-rim recipe is gone. It existed because an opaque canvas band sat
        # behind the composer and the real material had nothing to refract; that band is removed, so
        # the platform's glass is both the right answer and the one that reads as native.
        self.assertIn("glassEffect(interactive ? .regular.interactive() : .regular, in: shape)",
                      self.GLASS)
        self.assertIn("#available(iOS 26.0, macOS 26.0, *)", self.GLASS)
        # Accessibility settings replace the glass with a token surface and strong rim.
        self.assertIn("@Environment(\\.accessibilityReduceTransparency)", self.GLASS)
        self.assertIn("@Environment(\\.colorSchemeContrast)", self.GLASS)
        self.assertIn("Tokens.surfaceRaised", self.GLASS)
        # The fallback is a material, not a flat theme fill.
        self.assertIn("shape.fill(.ultraThinMaterial)", self.GLASS)

    def test_every_floating_pill_uses_it(self) -> None:
        self.assertIn(".duneGlass(Circle(), interactive: true)", self.CHAT)   # back pill
        self.assertIn(".duneGlass(Capsule(), interactive: true)", self.CHAT)  # bot pill
        # Seven: the two above, the Find circle, the ⋯ drawer button, the way to the newest
        # message, the search field, and the search-earlier pill under it.
        presentation = source("Apps", "DuneMobile", "Chat", "ChatPresentation.swift")
        self.assertEqual((self.CHAT + presentation).count("duneGlass"), 7)

    def test_the_floating_shape_has_one_radius(self) -> None:
        # The mismatched shapes left the canvas showing in every corner: a pill inside a rounded
        # rectangle. One shape now, and its radius is capped so eight lines is not a lozenge with
        # semicircular ends.
        self.assertIn("static var floatingShape: RoundedRectangle", self.COMPOSER)
        self.assertIn("static let floatingRadius: CGFloat = 26", self.COMPOSER)
        # One shape for the fill, one for nothing else: no stroke at all on the floating field.
        self.assertIn("Self.floatingShape", self.COMPOSER)
        self.assertNotIn("GlassSurface.rim", self.COMPOSER)

    def test_the_composer_is_glass_only_when_it_floats(self) -> None:
        # The composer wears the same glass as every other floating shape — the platform's, in its
        # own radius — with nothing painted over it.
        self.assertIn("Color.clear.duneGlass(Self.floatingShape, interactive: true)", self.COMPOSER)
        self.assertNotIn(".fill(Tokens.surface.opacity(0.97))", self.COMPOSER)
        self.assertNotIn("GlassSurface", self.COMPOSER, "no wash or rim drawn on the glass")
        # No drop shadow and no uniform border on it: the rim is the edge. A bar keeps its rule.
        self.assertNotIn("radius: 16, y: 6", self.COMPOSER)
        self.assertIn("if !floats {", self.COMPOSER)
        # A bar keeps the rounded rect and its control fill.
        self.assertIn(".fill(Tokens.control)", self.COMPOSER)

    def test_the_way_back_to_the_newest_message_clears_the_composer(self) -> None:
        control = self.CHAT.split("private var scrollToBottomControl: some View", 1)[1]
        self.assertIn("ChatJumpBand", control)
        self.assertIn(".padding(.bottom, composerHeight + 2)", self.CHAT)
        self.assertIn("ChatChromeGeometry.transcriptBottomInset", self.CHAT)


class NoTabBarAndTwoFades(unittest.TestCase):
    """The bot list is the app, and the transcript leaves the screen instead of being cut by it."""

    APP = source("Apps", "DuneMobile", "DuneMobileApp.swift")
    LIST = source("Apps", "DuneMobile", "Views", "BotListScreen.swift")
    CHAT = source("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    MENU = source("Apps", "DuneMobile", "Views", "AttachmentMenu.swift")
    PICKER = source("Apps", "DuneMobile", "Views", "AttachmentPicker.swift")

    def test_the_bottom_pill_is_gone(self) -> None:
        self.assertNotIn("TabView(selection:", self.APP)
        self.assertNotIn("tabItem", self.APP)
        # The bot list is the root, and it is the whole root.
        self.assertIn("BotsTab(model: app.model)", self.APP)

    def test_settings_still_has_a_door(self) -> None:
        # A button of its own in the trailing corner now, not the last row of the menu.
        self.assertIn("route = .appSettings", self.LIST)
        self.assertIn('pillButton("gearshape", label: "Settings"', self.LIST)
        self.assertIn('identifier: "botList.settings"', self.LIST)
        # And the door is a sheet with its own navigation stack: Settings pushes Caching and
        # Devices, and a bare `SettingsScreen` in a sheet has no container for those links.
        self.assertIn("SettingsSheet(model: model)", self.LIST)

    def test_nothing_is_masked_or_faded_over_the_transcript(self) -> None:
        # Not a fade at the foot, not a fade at the top, not a gradient laid over the words. Every
        # one of those is a shade above the compose box on a near-black canvas, and the glass has to
        # have the transcript under it — at full strength — to look like anything.
        self.assertNotIn(".mask(", self.CHAT)
        self.assertNotIn("LinearGradient", self.CHAT)

    def test_nothing_opaque_sits_under_the_glass_composer(self) -> None:
        # The slab was the black box: an opaque gradient under a glass capsule.
        self.assertNotIn("Tokens.canvas, Tokens.canvas],\n                               startPoint: .top, endPoint: .center",
                         self.CHAT)

    def test_the_attach_menu_is_a_panel_of_three_rows(self) -> None:
        self.assertIn("static let rowHeight: CGFloat = 56", self.MENU)
        self.assertIn("static let width: CGFloat = 252", self.MENU)
        # No rules between rows: the spacing is the separator.
        self.assertEqual(self.MENU.count("Hairline("), 0)
        # File first, as the reference has it.
        self.assertIn("static let menuOrder: [AttachmentSource] = [.files, .camera, .photos]",
                      self.PICKER)
