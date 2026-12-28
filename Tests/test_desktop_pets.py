"""Desktop pets: an icon-only window per bot, its idle motion, and the ask/answer balloon.

The design (`docs/DESKTOP-PETS.md`) calls the window the one requirement that decides whether the
feature feels like a pet or like a widget, and says so in four properties that look correct in code
review and wrong on a desktop. Those four are pinned here, with the pass-through hit test, the route
and body of `askBot`, the two `UserDefaults` keys the toggle and the controller must agree about, and
the fact that closing a pet from its own menu switches its setting off.

These are source guards, not behaviour tests: CI is the only Swift compiler, so the assertions are
about what the code says. The arithmetic behind the clamping and the balloon's transitions is covered
by XCTest in `Tests/DuneKitTests`.
"""
from __future__ import annotations

import re
import subprocess
import unittest
from pathlib import Path
from _daemon import DAEMON

ROOT = Path(__file__).resolve().parents[1]
PETS = ROOT / "Apps" / "DuneMac" / "Pets"

PANEL = (PETS / "DesktopPetPanel.swift").read_text(encoding="utf-8")
COMPOSER = (ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift").read_text(encoding="utf-8")
VIEW = (PETS / "PetView.swift").read_text(encoding="utf-8")
BALLOON = (PETS / "PetBalloonView.swift").read_text(encoding="utf-8")
SETTINGS = (PETS / "PetSettings.swift").read_text(encoding="utf-8")
CONTROLLER = (PETS / "DesktopPetController.swift").read_text(encoding="utf-8")
BADGE = (PETS / "PetBadge.swift").read_text(encoding="utf-8")
PRESENCE = (PETS / "PetWindowPresence.swift").read_text(encoding="utf-8")

SHEET = (ROOT / "Apps" / "DuneMac" / "Views" / "MacBotSettingsSheet.swift").read_text(encoding="utf-8")
WORKSPACE = (ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift").read_text(encoding="utf-8")

KIT = ROOT / "Sources" / "DuneKit"
PLACEMENT = (KIT / "PetPlacement.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
BOT_ASK = (KIT / "BotAsk.swift").read_text(encoding="utf-8")
POINTER = (KIT / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
STATE = (KIT / "PetBalloonState.swift").read_text(encoding="utf-8")
CHAT = (KIT / "PetChat.swift").read_text(encoding="utf-8")


class TheWindowIsOnlyAnIcon(unittest.TestCase):
    """Where the feature is won: a window with no frame, no fill and no shadow."""

    def test_style_mask_is_borderless_and_nonactivating(self):
        self.assertIn("styleMask: [.borderless, .nonactivatingPanel]", PANEL,
                      "a titled window is a widget with a title bar; a borderless one is furniture")

    def test_the_window_draws_no_fill_and_no_shadow(self):
        for line in ("isOpaque = false", "backgroundColor = .clear", "hasShadow = false"):
            self.assertIn(line, PANEL,
                          f"{line} is what keeps the desktop visible around the icon")

    def test_titlebar_appears_transparent(self):
        self.assertIn("titlebarAppearsTransparent = true", PANEL)

    def test_it_floats_on_every_space_and_over_full_screen_apps(self):
        self.assertIn("level = .floating", PANEL)
        self.assertIn("collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]", PANEL)

    def test_a_pet_never_takes_the_keyboard(self):
        self.assertIn("override var canBecomeKey: Bool { false }", PANEL)
        self.assertIn("override var canBecomeMain: Bool { false }", PANEL)

    def test_nothing_behind_the_icon_is_drawn(self):
        # A material, a hairline or a rounded plate behind the picture would be exactly the widget
        # feel the design rules out. The balloon is a separate window and may draw its own bubble.
        for text, name in ((PANEL, "DesktopPetPanel.swift"), (VIEW, "PetView.swift")):
            for banned in ("NSVisualEffectView", ".ultraThinMaterial", ".regularMaterial",
                           "NSBox", "windowBackgroundColor"):
                self.assertNotIn(banned, text, f"{name} draws {banned} behind the icon")

    def test_the_icon_is_the_bots_own_face(self):
        self.assertIn("BotAvatarStill(identity: pet.botID, color: pet.face, size: side)", VIEW)
        self.assertIn("PetGeometry.iconSide", VIEW)

    def test_the_window_is_the_icon_plus_a_clear_motion_ring(self):
        placement = (KIT / "PetPlacement.swift").read_text(encoding="utf-8")
        self.assertIn("static let iconSide: Double = 96", placement)
        self.assertIn("static let motionMargin: Double = 12", placement,
                      "a hop has to have somewhere to go, or the window clips its own icon")
        self.assertIn("static func windowSide(icon: Double) -> Double", placement)
        self.assertIn("DesktopPetPanel(side: windowSide)", CONTROLLER,
                      "the panel is created at the icon's size plus that ring, not a guessed one")


class TheTransparentPartsAreNotClickable(unittest.TestCase):
    """`hitTest` declines a hit where the icon has no alpha — otherwise a 96 pt square eats clicks."""

    def test_the_content_view_overrides_hit_test(self):
        self.assertIn("override func hitTest(_ point: NSPoint) -> NSView?", PANEL)

    def test_the_hit_is_declined_where_the_icon_has_no_ink(self):
        block = PANEL.split("override func hitTest", 1)[1].split("override func acceptsFirstMouse", 1)[0]
        self.assertIn("guard let iconMask", block)
        # The rule itself lives in `hasTarget`, because the controller's window-server pass-through
        # has to ask the same question: two answers would be two different pets.
        self.assertIn("hasTarget(at: iconPoint)", block)
        self.assertIn("return nil", block)
        self.assertLess(block.index("return nil"), block.index("return super.hitTest"),
                        "the nil has to come before the delegation, or the view is always hit")
        target = PANEL.split("func hasTarget(at iconPoint: CGPoint) -> Bool {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("iconMask.hasInk(at: iconPoint)", target,
                      "the icon's own alpha is still the boundary against the desktop")
        self.assertIn("return false", target, "no mask, no pet")

    def test_the_mask_is_the_drawn_shape_or_the_photos_alpha(self):
        self.assertIn("resolved.shape.path(inSide: side)", VIEW,
                      "the body is the only opaque ink, so its path is the alpha")
        self.assertIn("alphaComponent", VIEW,
                      "a photo face answers from its own pixels")

    def test_the_click_really_passes_through_at_the_window_level(self):
        # A borderless transparent window still receives the click on macOS; declining the hit only
        # stops a view. The controller makes it real by ignoring mouse events over empty space.
        self.assertIn("ignoresMouseEvents", CONTROLLER)
        self.assertIn("NSEvent.mouseLocation", CONTROLLER)
        self.assertIn("ignoresMouseEvents = true", PANEL,
                      "a pet starts click-through so its first frame cannot eat a click")


class TheIdleMotionIsCheapAndKinder(unittest.TestCase):
    def test_the_moves_are_transform_only(self):
        # The gaze rides in the same offset as the move: `offset(x: gaze …, y: motion.offset.height)`.
        for modifier in (".offset(x: gaze * side * PetEyes.drift, y: motion.offset.height)",
                         ".rotationEffect(", ".scaleEffect("):
            self.assertIn(modifier, VIEW)
        self.assertIn("BotAvatarStill", VIEW,
                      "no second animation asset: the same face, moved")

    def test_the_interval_is_eight_to_thirty_seconds(self):
        self.assertIn("Double.random(in: 8...30)", VIEW)

    def test_reduce_motion_is_read_from_the_system(self):
        self.assertIn("NSWorkspace.shared.accessibilityDisplayShouldReduceMotion", VIEW)
        self.assertIn("guard !reduceMotion else { return .bob }", VIEW,
                      "under Reduce Motion only the smallest move survives — never a hop")

    def test_an_occluded_panel_stops_animating(self):
        self.assertIn("occlusionState", CONTROLLER)
        self.assertIn(".task(id: pet.isVisible)", VIEW)
        self.assertIn("pet.model.isVisible", CONTROLLER)


class TheRouteIsTheDocumentedOne(unittest.TestCase):
    def test_the_ask_route_is_built_from_the_documented_parts(self):
        self.assertIn('appendingPathComponent("v1")', BOT_ASK)
        self.assertIn('appendingPathComponent("bots")', BOT_ASK)
        self.assertIn('appendingPathComponent("ask")', BOT_ASK)

    def test_the_body_is_question_from_timeout(self):
        for key in ('"question": question', '"from": from', '"timeout": timeout'):
            self.assertIn(key, BOT_ASK)

    def test_the_pet_signs_its_questions(self):
        self.assertIn('fromDesktopPet = "desktop-pet"', BOT_ASK)
        self.assertIn("from: BotAsk.fromDesktopPet", CONTROLLER,
                      "the host's transcript has to show where the question came from")

    def test_the_pointer_posts_it_with_a_ticket(self):
        # The bridge implementation, not the protocol's default (which has the same signature and
        # simply says "unreachable").
        block = POINTER.split("/// `POST /v1/bots/{profile}/ask` — the pet's whole conversation model.", 1)[1]
        self.assertIn('request.httpMethod = "POST"', block)
        self.assertIn("BotAsk.url(base: endpoint.baseURL, profile: profile)", block)
        self.assertIn("request.httpBody = try BotAsk.body(", block)
        self.assertIn('forHTTPHeaderField: "Authorization"', block)

    def test_the_protocol_and_the_client_carry_it(self):
        self.assertIn("func ask(profile: String, question: String, from: String, timeout: Double)"
                      " async throws -> BotAnswer", POINTER)
        self.assertIn("public func ask(profile: String, question: String,", POINTER)
        self.assertIn("public func askBot(profile: String, question: String,", MODEL)
        self.assertIn("try await client.ask(profile: profile", MODEL)

    def test_a_timeout_is_an_answer_not_an_error(self):
        self.assertIn("case unanswered(question: String)", STATE)
        self.assertIn('unansweredText = "Sent — it hasn\'t answered yet."', STATE)

    def test_the_hosts_refusal_is_shown_unchanged(self):
        self.assertIn("case host(String)", BOT_ASK)
        self.assertIn("case .host(let detail): return detail.isEmpty"
                      " ? \"The host refused the question.\" : detail", BOT_ASK)

    def test_an_unreachable_host_has_its_own_sentence(self):
        self.assertIn('unreachableText = "Can\'t reach the host right now."', STATE)


class OneSwitchOneSetting(unittest.TestCase):
    """The toggle, the controller and the pet's own menu write and read the same two keys."""

    def test_the_keys_are_built_in_exactly_one_place(self):
        self.assertIn('static let enabledPrefix = "pets.enabled."', SETTINGS)
        self.assertIn('static let positionPrefix = "pets.position."', SETTINGS)
        self.assertIn("static func enabledKey(for botID: String) -> String", SETTINGS)
        self.assertIn("static func positionKey(for botID: String) -> String", SETTINGS)

    def test_no_other_file_spells_the_keys_itself(self):
        for text, name in ((SHEET, "MacBotSettingsSheet.swift"),
                           (CONTROLLER, "DesktopPetController.swift"),
                           (VIEW, "PetView.swift")):
            self.assertNotIn('"pets.enabled.', text, f"{name} writes its own copy of the switch")
            self.assertNotIn('"pets.position.', text, f"{name} writes its own copy of the position")

    def test_the_sheet_uses_the_settings_type(self):
        self.assertIn("PetSettings.isEnabled(bot.id)", SHEET)
        self.assertIn("DesktopPetController.shared.setEnabled(enabled, for: bot)", SHEET)
        self.assertIn('Toggle(isOn: Binding(get: { petEnabled },', SHEET)
        self.assertIn('Text("Show \\(bot.displayName) on the desktop")', SHEET)

    def test_bring_it_here_centres_the_pet(self):
        self.assertIn('DuneButton("Bring it here"', SHEET)
        self.assertIn("DesktopPetController.shared.bringHere(bot)", SHEET)
        self.assertIn("PetGeometry.centre(in: rect(screen.visibleFrame)", CONTROLLER)

    def test_the_controller_reads_the_switch_the_toggle_writes(self):
        self.assertIn("PetSettings.isEnabled(botID)", CONTROLLER)
        self.assertIn("PetSettings.setEnabled(enabled, for: bot.id)", CONTROLLER)

    def test_closing_from_the_pets_own_menu_writes_false(self):
        menu = VIEW.split(".contextMenu", 1)[1]
        self.assertIn('Button("Close pet", role: .destructive) { onClose() }', menu)
        self.assertIn('close(botID, reason: "closed from its own menu", writesSetting: true',
                      CONTROLLER)
        self.assertIn("if writesSetting { PetSettings.setEnabled(false, for: botID) }", CONTROLLER)
        self.assertIn("if forgetPosition { PetSettings.setPosition(nil, for: botID) }",
                      CONTROLLER, "a closed pet comes back centred, not where it was dragged")

    def test_the_sheet_follows_a_pet_closed_elsewhere(self):
        self.assertIn("static let changedNotification", SETTINGS)
        self.assertIn("PetSettings.changedNotification", SHEET)

    def test_positions_are_clamped_on_launch_and_on_screen_changes(self):
        self.assertIn("PetGeometry.clamp(saved, side: side, to: rect(target.visibleFrame))",
                      CONTROLLER)
        self.assertIn("NSApplication.didChangeScreenParametersNotification", CONTROLLER)

    def test_a_pet_whose_bot_vanished_is_closed_and_forgotten(self):
        self.assertIn("let gone = !present.contains(botID)", CONTROLLER)
        self.assertIn('"bot removed"', CONTROLLER)
        self.assertIn("forgetPosition: gone", CONTROLLER)


class WiredExactlyOnce(unittest.TestCase):
    def test_the_controller_is_attached_from_one_place(self):
        self.assertIn("DesktopPetController.shared.attach(store: store)", WORKSPACE)
        self.assertEqual(WORKSPACE.count("DesktopPetController.shared.attach"), 1,
                         "attaching twice would double every pet")

    def test_attach_is_idempotent_and_quit_closes_cleanly(self):
        self.assertIn("guard self.store !== store else { return }", CONTROLLER)
        self.assertIn("NSApplication.willTerminateNotification", CONTROLLER)
        self.assertIn('close(botID, reason: "app quit", writesSetting: false, forgetPosition: false)',
                      CONTROLLER)

    def test_the_log_says_what_happened(self):
        for line in ('"pet shown: ', '"pet closed: ', "question sent", "answer arrived",
                     "no answer by the timeout"):
            self.assertIn(line, CONTROLLER + BALLOON, f"the log never mentions {line}")
        self.assertIn('category: "pets"', CONTROLLER)
        self.assertIn('category: "pets"', BALLOON)

    def test_one_question_at_a_time(self):
        self.assertIn(".disabled(!model.acceptsInput)", BALLOON)
        # One turn in flight per pet, and the cap is one number the model owns.
        self.assertIn("var acceptsInput: Bool { !isAsking && !conversation.isFull }", BALLOON)
        self.assertIn("guard acceptsInput else { return }", BALLOON)
        self.assertIn("public static let maxMessages = 20", CHAT)

    def test_the_balloon_is_a_separate_window_beside_the_pet(self):
        self.assertIn("NSWindow.Level.floating.rawValue + 1", BALLOON)
        self.assertIn("PetCalloutPlacement.place(", BALLOON)
        self.assertIn("let placed = PetCalloutPlacement.place(", BALLOON)
        self.assertIn("pet: petRect", BALLOON,
                      "the placement is given the pet's frame, not a centre point: that frame is "
                      "the thing the bubble must not cover")
        self.assertIn("PetCalloutMetrics.transcriptHeight(of: model.conversation.messages)", BALLOON,
                      "the thread's height is measured before the bubble settles on its size")
        self.assertIn("hosting.sizingOptions = [.preferredContentSize]", BALLOON,
                      "the window is still only as big as the view that fills it")
        self.assertIn("setString(text, forType: .string)", BALLOON)
        self.assertIn("event.keyCode == 53", BALLOON, "Escape dismisses even with the field focused")

    def test_an_answer_makes_the_pet_hop(self):
        # The hop is the pet's reaction to the bot writing, whether the balloon was open or not.
        self.assertIn("pet.model.celebrate()", CONTROLLER)
        bot_wrote = CONTROLLER.split("private func botWrote(botID: String) {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("pet.model.celebrate()", bot_wrote)
        self.assertIn(".onChange(of: pet.celebrations)", VIEW)
        self.assertIn("accessibilityDisplayShouldReduceMotion else { return }", VIEW,
                      "Reduce Motion takes the hop away; it does not resize it")


class AReplyWhileHeIsAwayHopsAndWaits(unittest.TestCase):
    """Minimise the window, ask a bot something, and its pet hops and wears a dot.

    The owner chose exactly this, and not an auto-popping balloon: the hop is the attention, the dot
    is the fact, and the reply arrives when *he* clicks the pet. So the guards here are about
    restraint as much as about behaviour — one source of truth for the count (`AppModel`), one hop
    path (`play(.hop)`), one clearing rule (`markBotRead`), and nothing that opens itself.
    """

    @staticmethod
    def _refresh() -> str:
        """`refreshUnread`: the whole decision, from the model's counts to the pet's hop."""
        return CONTROLLER.split("private func refreshUnread() {", 1)[1].split("private static func", 1)[0]

    @staticmethod
    def _unread_section() -> str:
        return CONTROLLER.split("// MARK: - Unread", 1)[1].split("// MARK: - Screens", 1)[0]

    def test_the_badge_reads_the_apps_own_counters(self):
        refresh = self._refresh()
        self.assertIn("let model = store.model", refresh)
        self.assertIn("Self.unreadCount(botID: botID, in: model)", refresh,
                      "the pet's badge is the model's number, read where it is decided")
        unread = CONTROLLER.split("private static func unreadCount", 1)[1].split("\n    }", 1)[0]
        self.assertIn("model.unreadCounts[botID] ?? 0", unread)
        self.assertIn("model.unreadBots.contains(botID) ? 1 : 0", unread,
                      "a bot marked unread without a count still has one turn waiting")
        # One subscription per concern, on the publisher that owns it — no second notification
        # system, and none per pet. The unread watch reads the model; the faces watch reads the
        # store's `botFaces` and `botAvatars`, which is how a save reaches the pet.
        self.assertIn("store.model.objectWillChange", CONTROLLER)
        self.assertIn("store.model.botActivityStore.objectWillChange", CONTROLLER)
        self.assertEqual(3, CONTROLLER.count(".sink {"),
                         "one watch per concern (unread, faces, isolated activity), not one per pet")
        self.assertNotIn("private var unread: Int", CONTROLLER,
                         "the controller must not keep a count of its own")

    def test_the_badge_is_the_models_number_shown(self):
        self.assertIn("@Published private(set) var unread = 0", VIEW)
        self.assertIn("PetUnreadBadge(count: pet.unread)", VIEW)
        self.assertIn("if pet.unread > 0 {", VIEW, "zero draws nothing at all")
        # The dot: accent fill, a white hairline, the count only above one.
        self.assertIn("Circle().fill(Tokens.accent)", BADGE)
        self.assertIn("Circle().strokeBorder(Color.white.opacity(0.92), lineWidth: 1)", BADGE,
                      "the hairline is what keeps the accent readable on a light wallpaper")
        self.assertIn("if count > 1 {", BADGE, "one waiting turn is a dot, not a '1'")
        self.assertNotIn("Tokens.text", BADGE, "the text is pinned white, not a theme ink")

    @staticmethod
    def _constant(pattern: str, text: str) -> float:
        """The number in a `static let … = <n>` line, from whichever file declares it."""
        match = re.search(pattern, text)
        assert match is not None, f"no constant matching {pattern!r}"
        return float(match.group(1))

    def test_the_badge_fits_inside_the_icons_own_box(self):
        icon = self._constant(r"static let iconSide: Double = ([\d.]+)", PLACEMENT)
        side = self._constant(r"static let side: CGFloat = ([\d.]+)", BADGE)
        inset = self._constant(r"static let inset: CGFloat = ([\d.]+)", BADGE)
        self.assertGreaterEqual(icon - side - inset, 0,
                                "the dot has to sit inside the icon's square, or the window grows")
        self.assertLessEqual(side, icon / 4, "a badge on a pet, not a second face")
        self.assertGreaterEqual(inset, 1, "a dot flush against the corner reads as a crop")
        self.assertIn("CGRect(x: iconSide - side - inset, y: inset, width: side, height: side)",
                      BADGE)

    def test_the_badge_is_part_of_the_pet_you_can_click(self):
        target = PANEL.split("func hasTarget(at iconPoint: CGPoint) -> Bool {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("if hasBadge, PetBadge.contains(iconPoint, iconSide: iconMask.side)",
                      target, "the dot sits on a corner the icon's own ink often leaves empty")
        self.assertIn("iconMask.hasInk(at: iconPoint)", target)
        self.assertIn("var hasBadge = false", PANEL)
        self.assertIn("pet.hitView.hasBadge = count > 0", CONTROLLER,
                      "the hit view has to be told, or the dot is drawn but passes clicks through")
        self.assertIn("pet.hitView.hasTarget(at: local)", CONTROLLER,
                      "the window-server pass-through asks the same shape the view answers")
        self.assertNotIn("iconMask?.hasInk(at: local)", CONTROLLER,
                         "a second, ink-only answer there would make the dot click-through")

    def test_a_dot_is_hit_as_a_circle_not_as_its_box(self):
        contains = BADGE.split("static func contains(", 1)[1].split("\n    }", 1)[0]
        self.assertIn("dx * dx + dy * dy <= radius * radius", contains,
                      "the corners of an 18 pt square over a blob are not pet")
        self.assertIn("let radius = side / 2", contains)

    def test_the_hop_needs_a_window_he_cannot_see(self):
        refresh = self._refresh()
        self.assertIn("let away = PetWindowPresence.isAway()", refresh)
        self.assertIn("setUnread(count, hopWhenAway: away)", refresh,
                      "the count and the window's state travel together; one cannot apply without "
                      "the other")
        self.assertIn("if NSApp.isHidden { return true }", PRESENCE, "⌘H is hidden, not minimised")
        self.assertIn("return !workspace.contains { !$0.isMiniaturized && $0.isVisible }", PRESENCE,
                      "a minimised window stops being visible, and is asked both ways anyway")
        self.assertIn("$0.canBecomeMain && !($0 is NSPanel)", PRESENCE,
                      "a pet panel can never be mistaken for the window it reports on")
        self.assertIn("guard !workspace.isEmpty else { return true }", PRESENCE)

    def test_no_hop_when_he_is_looking(self):
        # The gate is on the model, not the view: a visible window means no `notices` bump at all.
        setter = VIEW.split("func setUnread(_ count: Int, hopWhenAway: Bool) -> Bool {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("let grew = count > unread", setter, "a stale republish is not a new reply")
        self.assertIn("guard grew, hopWhenAway else { return false }", setter)
        self.assertLess(setter.index("guard grew, hopWhenAway"),
                        setter.index("notices += 1"),
                        "nothing hops before both facts are true")

    def test_the_hop_is_the_pets_existing_hop(self):
        self.assertIn("@Published private(set) var notices = 0", VIEW)
        hop = VIEW.split(".onChange(of: pet.notices)", 1)[1].split(".onChange(of: pet.taps)", 1)[0]
        self.assertIn("Task { await play(.hop) }", hop,
                      "the same move an answer gets; a second animation would be a second pet")
        self.assertIn("accessibilityDisplayShouldReduceMotion else { return }", hop,
                      "Reduce Motion takes the hop away, as it does for an answer")
        self.assertNotIn("withAnimation", hop, "the hop's curve belongs to `play`")
        self.assertIn('ClientLog.note("pet \\(botID): hopped', CONTROLLER)
        self.assertIn("count) waiting with the window away", CONTROLLER,
                      "the log says why it hopped")

    def test_the_balloon_opening_clears_the_badge(self):
        open_balloon = CONTROLLER.split("private func openBalloon(botID: String, focus: Bool = true) {", 1)[1]
        self.assertIn("if focus { clearUnread(for: botID) }", open_balloon,
                      "a balloon he opened is the reading; one that opened itself for a bot's "
                      "message is not a read of the bot's own chat")
        self.assertLess(open_balloon.index("clearUnread(for: botID)"),
                        open_balloon.index("if let existing = pet.balloon"),
                        "the clear must come before the re-present early return")
        clear = CONTROLLER.split("private func clearUnread(for botID: String) {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("store?.model.markBotRead(botID)", clear,
                      "the app's rule, not a copy of it")
        self.assertIn("pets[botID]?.hitView.hasBadge = false", clear)
        self.assertIn("setUnread(0, hopWhenAway: false)", clear,
                      "clearing is never a hop")

    def test_the_app_clears_through_one_door(self):
        door = MODEL.split("public func markBotRead(_ botID: String) {", 1)[1].split("\n    }", 1)[0]
        self.assertEqual("clearUnread(botID)", door.strip(),
                         "the smallest possible door onto the rule that already exists")
        self.assertIn("private func clearUnread(_ botID: String)", MODEL,
                      "which stays private: the pet is not a second owner of the badge")

    def test_the_apps_own_clear_reaches_the_pet(self):
        # The badge is a projection: the publish that clears the bot list's dot is the one that
        # takes the pet's away, with nothing to go stale in between.
        self.assertIn("store.model.objectWillChange", CONTROLLER)
        self.assertIn(".debounce(for: .milliseconds(150), scheduler: DispatchQueue.main)", CONTROLLER,
                      "an answer streams a delta at a time; the count is read once it settles")
        self.assertIn("Task { @MainActor in self?.refreshUnread() }", CONTROLLER,
                      "objectWillChange is sent before the mutation, so the read waits a turn")
        self.assertIn("guard watchedModel != identity else { return }", CONTROLLER,
                      "a re-pair replaces the model, and a stale watch would go quiet")
        self.assertIn("unreadWatch = nil", CONTROLLER, "and quitting drops it")

    def test_an_open_balloon_is_not_announced_to_itself(self):
        refresh = self._refresh()
        self.assertIn("let count = pet.balloon == nil ? Self.unreadCount(botID: botID, in: model) : 0",
                      refresh,
                      "the bubble he is reading is not a reply he needs telling about — the pet's "
                      "own ask lands as a message in the app's own count")

    def test_only_a_bot_message_opens_the_balloon_by_itself(self):
        """Two ways in, and nothing else presents a balloon.

        The owner changed his mind here: the balloon used to be click-only, and now a bot message
        that lands while it is closed opens it. What must not change is the restraint — the unread
        and hop path still presents nothing, and the reply opens it *without* focus.
        """
        self.assertEqual(2, CONTROLLER.count("openBalloon(botID: botID"),
                         "the click and the reply — nothing else presents a balloon")
        click = CONTROLLER.split("private func clicked(botID: String) {", 1)[1].split("private func", 1)[0]
        self.assertIn("openBalloon(botID: botID)", click)
        wrote = CONTROLLER.split("private func botWrote(botID: String) {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("guard pet.balloon == nil else { return }", wrote,
                      "a balloon already showing the answer is not re-presented")
        self.assertIn("openBalloon(botID: botID, focus: false)", wrote,
                      "the reply opens it without taking the keyboard")
        unread = self._unread_section()
        self.assertNotIn("openBalloon", unread, "the unread path never presents a window")
        self.assertNotIn("present()", unread)
        self.assertNotIn("pet.model.tap()", unread, "nor fakes a click to get one")

    def test_nothing_else_notifies(self):
        # The app already has banners, sound and the Dock tile, and this adds none of them.
        for text, name in ((CONTROLLER, "the controller"), (VIEW, "the view"),
                           (BADGE, "the badge"), (PRESENCE, "the presence check")):
            for banned in ("NSSound", "UNUserNotificationCenter", "ReplyNotifier",
                           "dockTile", "updateBadge", "requestUserAttention",
                           "NSApplication.requestUserAttention", "appearance = "):
                self.assertNotIn(banned, text, f"{name} reached for {banned}")

    def test_the_badge_rides_the_icon_and_never_resizes_the_window(self):
        overlay = VIEW.split(".overlay(alignment: .topTrailing)", 1)[1].split(".brightness(", 1)[0]
        self.assertIn("PetUnreadBadge(count: pet.unread)", overlay)
        self.assertIn(".allowsHitTesting(false)", BADGE,
                      "the pet's menu and its click come from the panel and the base view")
        # Drawn before the transforms, so the hop carries the dot with it.
        body = VIEW.split("var body: some View {", 1)[1]
        self.assertLess(body.index(".overlay(alignment: .topTrailing)"), body.index(".scaleEffect(motion.scale)"),
                        "an overlay applied after the move would stay put while the pet hops")


class NothingElseWasTouched(unittest.TestCase):
    """macOS only: no iOS app, no cards — and the host only where the `ask` route must route it.

    The pet used to be invisible to `duned/` entirely. Fast pet asks changed that by one
    constant: the balloon's sender is now a routing key in `bot_message.rs`, and the test below
    pins that to being the whole of it.
    """

    def test_new_files_are_all_in_the_mac_target(self):
        for name in ("DesktopPetPanel.swift", "PetView.swift", "PetBalloonView.swift",
                     "PetSettings.swift", "DesktopPetController.swift",
                     "PetCalloutPlacement.swift", "PetBadge.swift", "PetWindowPresence.swift"):
            path = PETS / name
            self.assertTrue(path.is_file(), f"{name} is missing")
            self.assertEqual(PETS, path.parent)
        self.assertEqual([], sorted(p.name for p in PETS.iterdir() if p.suffix != ".swift"),
                         "everything in Pets/ is a Mac source file")
        project = (ROOT / "project.yml").read_text(encoding="utf-8")
        self.assertIn("- path: Apps/DuneMac", project,
                      "the folder glob picks up a new file in Pets/ without a project edit")

    def test_the_ios_app_knows_nothing_about_pets(self):
        mobile = ROOT / "Apps" / "DuneMobile"
        for path in mobile.rglob("*.swift"):
            text = path.read_text(encoding="utf-8", errors="ignore")
            for word in ("DesktopPet", "PetSettings", "PetBalloon", "PetGeometry"):
                self.assertNotIn(word, text, f"{path.relative_to(ROOT)} mentions {word}")

    def test_the_host_names_the_pet_only_as_the_ask_sender(self):
        """The pet's whole footprint in the service is one routing key in the `ask` route.

        It used to be none at all. Fast pet asks answer a balloon question in the bot's own bounded
        session instead of the endless conversation, which means `bot_message.rs` has to recognise
        `from: "desktop-pet"` — and that recognition has to be the entire leak. The balloon, the
        geometry, the settings and the ask *call* all stay in the Mac target.
        """
        named = []
        for path in (DAEMON / "src").rglob("*.rs"):
            text = path.read_text(encoding="utf-8", errors="ignore")
            for word in ("desktop-pet", "desktop_pet"):
                if word in text:
                    named.append((str(path.relative_to(ROOT)), word))
        self.assertEqual(
            [(f"{DAEMON.name}/src/bot_message.rs", "desktop-pet")],
            [entry for entry in named if entry[1] == "desktop-pet"],
            "the pet may be named only by the route that has to route it",
        )
        self.assertEqual([], [entry for entry in named if entry[1] == "desktop_pet"],
                         "the host keeps one spelling of the sender, the one the app sends")
        message = (DAEMON / "src" / "bot_message.rs").read_text(encoding="utf-8")
        self.assertIn("message: if sender == PET_SENDER {", message,
                      "the sender decides the route, not a field a caller could add")

    def test_the_cards_renderer_was_not_changed(self):
        cards = ROOT / "Sources" / "DuneCards"
        for path in cards.rglob("*.swift"):
            text = path.read_text(encoding="utf-8", errors="ignore")
            self.assertNotIn("PetGeometry", text)

    def test_the_pet_itself_reaches_nothing_outside_the_mac_app(self):
        """The pet may not depend on the phone app or the service.

        This used to scan the whole branch diff, which stopped meaning anything once a sweep
        (a focus pass, an avatar change) legitimately touched the phone and the host in the same
        commit. The question worth asking is about the pet's own files: they are macOS-only, and a
        pet that reads a phone-only type or a host module is the leak this test exists for.
        """
        pets = ROOT / "Apps" / "DuneMac" / "Pets"
        forbidden = ("Apps/DuneMobile", "DuneMobile", "duned::")
        offenders = []
        for path in sorted(pets.rglob("*.swift")):
            text = path.read_text(encoding="utf-8", errors="ignore")
            for needle in forbidden:
                if needle in text:
                    offenders.append(f"{path.relative_to(ROOT)} mentions {needle}")
        self.assertEqual([], offenders, "the desktop pet is a macOS feature")


def _changed_files() -> list[str] | None:
    """Every path this branch adds or edits, against `origin/main`; None when git cannot say."""
    try:
        base = subprocess.check_output(
            ["git", "merge-base", "HEAD", "origin/main"], cwd=ROOT, text=True,
            stderr=subprocess.DEVNULL).strip()
        if not base:
            return None
        diff = subprocess.check_output(
            ["git", "diff", "--name-only", base, "HEAD"], cwd=ROOT, text=True).splitlines()
        status = subprocess.check_output(
            ["git", "status", "--porcelain"], cwd=ROOT, text=True).splitlines()
    except (OSError, subprocess.CalledProcessError):
        return None
    untracked = [line[3:].strip() for line in status if line.startswith("??")]
    return [line for line in diff if line.strip()] + [line for line in untracked if line.strip()]


class ProjectFilePicksThemUp(unittest.TestCase):
    def test_the_mac_target_is_a_folder_glob(self):
        project = (ROOT / "project.yml").read_text(encoding="utf-8")
        self.assertIn("- path: Apps/DuneMac", project)
        self.assertNotIn("Pets", project,
                         "the glob already includes Pets/; registering it by hand means a new file "
                         "can be added and never compiled")

    def test_no_entitlement_or_permission_request_was_added(self):
        self.assertNotIn("NSScreenCaptureUsageDescription", PANEL + VIEW + CONTROLLER)
        self.assertNotIn("AXIsProcessTrusted", PANEL + VIEW + CONTROLLER)
        self.assertNotIn("CGRequestScreenCaptureAccess", PANEL + VIEW + CONTROLLER)


class AFaceChangeReachesThePetWithoutARosterPass(unittest.TestCase):
    """The save is when a pet's face changes, and the save does not move `botFaces`.

    Editing a bot's drawn avatar — its shape, colour or material — while its classic face stays
    empty leaves `store.botFaces` exactly as it was. `WorkspaceRoot`'s `.onChange(of: store.botFaces)`
    therefore never fires, `sync()` never runs, and a pet that took its face at construction wore
    the old body until a relaunch (owner, 0.1.688: "when updating the bot avatar, it should update
    the pet as well"). The fix is the pet's explicit source: the controller holds the store, and
    observes its two face maps directly. These guards pin that path.
    """

    @staticmethod
    def _watch() -> str:
        return CONTROLLER.split("private func watchFaces() {", 1)[1].split("private func refreshFaces", 1)[0]

    @staticmethod
    def _refresh() -> str:
        return CONTROLLER.split("private func refreshFaces() {", 1)[1].split("\n    }\n", 1)[0]

    def test_the_pet_faces_are_an_observed_source_not_a_snapshot(self):
        attach = CONTROLLER.split("func attach(store:", 1)[1].split("func sync()", 1)[0]
        self.assertIn("watchFaces()", attach, "the store's faces are subscribed at attach")
        watch = self._watch()
        self.assertIn("Publishers.CombineLatest(store.$botFaces, store.$botAvatars)", watch,
                      "both maps: a drawn-avatar save changes only `botAvatars`")
        self.assertIn(".sink {", watch, "a change in either map refreshes the pets")

    def test_the_refresh_reads_the_live_maps(self):
        refresh = self._refresh()
        self.assertIn("store.botFaces[bot.id]?.raw", refresh)
        self.assertIn("store.botAvatars[bot.id]", refresh,
                      "the drawn document, read now — not a copy taken when the pet was built")
        self.assertIn("pets[bot.id]?.updateFace(", refresh)

    def test_the_refresh_reaches_the_drawn_document_the_pet_draws(self):
        # What the pet draws: the whole document — body, colour, material — not just the classic
        # string. The colour and the material travel with the definition, one fact.
        self.assertIn("OpenBotAvatarView(definition: avatar.definition,", VIEW)
        self.assertIn("color: avatar.color,", VIEW)
        self.assertIn("material: avatar.material,", VIEW)

    def test_the_refresh_rederives_the_hit_mask_from_the_same_document(self):
        update = CONTROLLER.split("func updateFace(", 1)[1].split("/// Owns one floating panel", 1)[0]
        self.assertIn("PetIconMask(identity: bot.id,", update)
        self.assertIn("avatar: avatar,", update,
                      "the click-through is the saved shape's alpha, not the old one's")

    def test_a_repetition_stops_at_the_model(self):
        # Both maps are re-read after every save, so the same face arrives twice: the second pass
        # must not republish or rebuild anything.
        update = CONTROLLER.split("func updateFace(", 1)[1].split("/// Owns one floating panel", 1)[0]
        self.assertIn("guard model.face != face || model.avatar != avatar || model.state != state else { return }", update)

    def test_the_phone_s_card_resolves_the_face_per_turn_too(self):
        # The other platform with a pet: the Live Activity card. It cannot re-read its attributes
        # mid-activity (ActivityKit fixes them at request), so the rule there is *resolve at request
        # time from the live map* — a save shows on the next turn's card, no relaunch.
        coordinator = (ROOT / "Apps" / "DuneMobile" / "Views" / "LiveActivityCoordinator.swift"
                       ).read_text(encoding="utf-8")
        self.assertIn("let stored = faces(id)", coordinator,
                      "the lookup happens now, not at attach")
        self.assertIn("DuneTurnAttributes(botName: name, face: face(for: turn.botID))", coordinator)
        shell = (ROOT / "Apps" / "DuneMobile" / "DuneMobileApp.swift").read_text(encoding="utf-8")
        self.assertIn("liveActivity.attach(to: app.model) { id in (app.botAvatars[id], app.botFaces[id]) }", shell)


if __name__ == "__main__":
    unittest.main()


class TheComposerNamesTheBot(unittest.TestCase):
    """The Mac's empty composer says "Message Cody", the same words the phone shows."""

    def test_the_placeholder_names_the_selected_bot(self):
        self.assertIn("placeholder: composerTitle", COMPOSER)
        self.assertIn('model.selectedBot.map { "Message \\($0.displayName)" } ?? "Message"', COMPOSER)
        self.assertNotIn('placeholder: ""', COMPOSER,
                         "an empty placeholder was the complaint: nothing told you who you were writing to")

    def test_the_placeholder_never_names_the_host(self):
        # A bot is the conversation; the host is where it lives. Borrowing the host's name is the
        # placeholder that was reported, so the no-bot case is a neutral "Message".
        self.assertNotIn("?? model.hostName", COMPOSER)
