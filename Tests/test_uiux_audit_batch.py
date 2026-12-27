"""Contracts for the UI/UX audit batch (UI-01 … UI-14).

These are static arrangements and numeric policies the Linux suite can read without compiling
Swift. Runtime checks live in the Swift unit/UI targets and the native CI run.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def block(source: str, opening: str, closing: str) -> str:
    assert opening in source, f"{opening!r} is gone"
    tail = source.split(opening, 1)[1]
    assert closing in tail, f"{closing!r} did not follow {opening!r}"
    return tail.split(closing, 1)[0]


class RootSheetRoutesAreTypedAndSingle(unittest.TestCase):
    SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    LIST = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")

    def test_conversation_has_one_root_sheet_and_typed_route(self) -> None:
        self.assertIn("private enum ConversationRoute: String, Identifiable", self.SCREEN)
        self.assertEqual(self.SCREEN.count(".sheet(item: $route)"), 1)
        for gone in ("showWorkspace", "showModel", "showSkills", "showMCP", "showNotes",
                     "showSoul", "showMemory", "showRoutines", "showBotSettings",
                     "showApprovalSheet", "showRename", "showArchive", "showExport"):
            self.assertNotIn(f"@State private var {gone}", self.SCREEN, gone)
        # The system attachment picker stays an explicit sibling, never folded into the route.
        self.assertIn(".sheet(item: $attachmentSource)", self.SCREEN)
        self.assertIn(".fullScreenCover(isPresented: $showComputer)", self.SCREEN)

    def test_conversation_route_covers_every_feature_sheet(self) -> None:
        for case in ("workspace", "model", "skills", "mcp", "notes", "soul", "memory",
                     "routines", "botSettings", "approval", "rename", "archive", "export"):
            self.assertIn(f"case .{case}:", self.SCREEN, case)
        sheet = block(self.SCREEN, "private func conversationSheet(", "private var screenWithSheets")
        self.assertIn("ChatExportSheet(", sheet)

    def test_roster_has_one_root_sheet_and_queues_followups(self) -> None:
        self.assertIn("private enum RosterRoute: Identifiable", self.LIST)
        self.assertEqual(self.LIST.count(".sheet(item: $route, onDismiss: routeDismissed)"), 1)
        for gone in ("showAddBot", "showManageBots", "showStartGroupChat", "showAppSettings",
                     "showWaiting", "showUsage", "showMoreHub", "showGroupChats"):
            self.assertNotIn(f"@State private var {gone}", self.LIST, gone)
        self.assertIn("@State private var openRoom: RoomSummary?", self.LIST)
        self.assertIn(".fullScreenCover(item: $openRoom)", self.LIST)
        dismiss = block(self.LIST, "private func routeDismissed()", "// MARK: Rows")
        for queued in ("route = .appSettings", "route = .startGroupChat", "open(room)"):
            self.assertIn(queued, dismiss)

    def test_unsaved_rename_and_approval_are_explicit_routes(self) -> None:
        rename = block(self.SCREEN, "case .rename:", "case .archive:")
        self.assertIn("renameDraft", rename)
        self.assertIn("route = nil", rename)
        approval = block(self.SCREEN, "case .approval:", "case .rename:")
        self.assertIn("MobileApprovalSheet", approval)


class TouchTargetsAreFortyFourOnPhone(unittest.TestCase):
    COMPOSER = read("Sources", "DuneUI", "Composer.swift")
    CONTROLS = read("Sources", "DuneUI", "Controls.swift")

    def test_composer_controls_use_the_shared_touch_token(self) -> None:
        ios = block(self.COMPOSER, "#if os(iOS)", "#else")
        self.assertIn("private var controlSide: CGFloat { Geometry.touchTarget }", ios)
        self.assertIn("Geometry.touchTarget, height: Geometry.touchTarget", self.COMPOSER)
        # Mac keeps its compact pointer geometry.
        mac = block(self.COMPOSER, "#else", "#endif")
        self.assertIn("private var controlSide: CGFloat { 26 }", mac)

    def test_iconbuttons_keep_44pt_and_keep_focus(self) -> None:
        ios = block(self.CONTROLS, "public struct DuneIconButton", "private var glyphSize")
        self.assertIn("case .regular: return Geometry.touchTarget", ios)
        self.assertIn("case .small: return Geometry.touchTarget", ios)
        button = block(self.CONTROLS, "public struct DuneIconButton", "public struct TextButton")
        self.assertNotIn(".focusable(false)", button)
        self.assertIn(".duneFocusQuiet()", button)
        self.assertIn(".duneQuietFocusRing()", button)

    def test_voice_default_assistive_activation_is_hands_free(self) -> None:
        voice = block(self.COMPOSER, ".accessibilityLabel(voice.label)", ".accessibilityIdentifier(\"composer.voice\")")
        self.assertIn(".accessibilityAction {", voice)
        self.assertIn("voice.onTap()", voice)
        self.assertIn(".accessibilityValue(voice.isEnabled ? \"Ready\" : \"Unavailable\")", voice)
        self.assertIn("ComposerPreferences.dictationActionName", voice)


class FocusAndSwipeRules(unittest.TestCase):
    FOCUS = read("Sources", "DuneUI", "FocusQuiet.swift")
    LANGUAGE = read("Sources", "DuneUI", "SheetLanguage.swift")

    def test_keyboard_focus_is_quiet_until_tab_is_used(self) -> None:
        self.assertIn("public final class DuneKeyboardFocus", self.FOCUS)
        self.assertIn("event.keyCode == 48", self.FOCUS)
        self.assertIn("NSEvent.addLocalMonitorForEvents", self.FOCUS)
        self.assertIn("keyboard.isKeyboardNavigating", self.FOCUS)
        self.assertIn("Tokens.borderFocus", self.FOCUS)
        self.assertNotIn("focusable(false)", self.FOCUS)

    def test_sheet_swipe_only_starts_in_the_top_region(self) -> None:
        swipe = self.LANGUAGE.split("struct DuneSwipeToDismiss", 1)[1]
        self.assertIn("startLocation.y >= 0", swipe)
        self.assertIn("startLocation.y <= 96", swipe)
        # The old anywhere-on-the-sheet rule is gone from behavior code.
        self.assertNotIn("closes the sheet from anywhere", self.LANGUAGE)


class OfflineFixtureLaunch(unittest.TestCase):
    APP = read("Apps", "DuneMac", "DuneMacApp.swift")
    FIXTURE = read("Apps", "DuneMac", "Testing", "PreviewFixture.swift")

    def test_fixture_skips_optional_background_network_services(self) -> None:
        self.assertIn("SPUStandardUpdaterController(startingUpdater: !UITestFixture.isActive", self.APP)
        self.assertIn("if !UITestFixture.isActive", self.APP)
        self.assertIn("guard !UITestFixture.isActive else { return }", self.APP)
        self.assertIn("startPrefetch()", self.APP)
        self.assertIn("runScheduledChecks()", self.APP)

    def test_fixture_flag_has_one_definition(self) -> None:
        self.assertIn("static var isActive = false", self.FIXTURE)
        self.assertIn("static var isFixtureLaunch: Bool { isActive }", self.FIXTURE)

    def test_menu_bar_singleton_does_not_resolve_bonjour_name_at_launch(self) -> None:
        service = read("Apps", "DuneMac", "LocalComputer", "LocalComputerService.swift")
        self.assertIn("private lazy var machineName: String = DeviceName.local()", service)
        self.assertNotIn("private let machineName = Host.current()", service)
        self.assertNotIn("ProcessInfo.processInfo.hostName", service)

    def test_device_name_never_reads_hostname_at_launch(self) -> None:
        model = read("Sources", "DuneAppKit", "AppModel.swift")
        self.assertNotIn("public var deviceName: String = ProcessInfo.processInfo.hostName", model)
        self.assertIn("get { resolvedDeviceName ?? DeviceName.local() }", model)
        helper = read("Sources", "DuneKit", "DeviceName.swift")
        self.assertIn("SCDynamicStoreCopyComputerName", helper)
        self.assertIn("public enum DeviceName", helper)
        for path in (("Apps", "DuneMac", "Workspace", "WorkspaceStore.swift"),
                     ("Apps", "DuneMac", "Views", "LocalComputerSettingsView.swift"),
                     ("Sources", "DuneUI", "ClientLogView.swift")):
            source = read(*path)
            self.assertNotIn("ProcessInfo.processInfo.hostName", source, path)
            self.assertNotIn("Host.current()", source, path)


class SearchAndReadingClarity(unittest.TestCase):
    HEADER = read("Apps", "DuneMac", "Conversation", "ConversationHeader.swift")
    SCROLL = read("Apps", "DuneMac", "Conversation", "TranscriptScroll.swift")
    SEARCH = read("Sources", "DuneKit", "ConversationSearch.swift")
    PHONE = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    MARKDOWN = read("Apps", "DuneMobile", "Views", "MobileMarkdown.swift")

    def test_find_is_visible_on_both_shells(self) -> None:
        self.assertIn('accessibilityIdentifier("conversationFindButton")', self.HEADER)
        self.assertIn("store.openFindInChat()", self.HEADER)
        self.assertIn('accessibilityIdentifier("chatFindButton")', self.PHONE)
        self.assertIn("isSearching = true", self.PHONE)

    def test_search_count_is_accessible_and_history_scope_is_honest(self) -> None:
        self.assertIn("public static func accessibleStatus(query: String, matched: Int, index: Int) -> String",
                      self.SEARCH)
        self.assertIn(".accessibilityLabel(ConversationSearch.accessibleStatus(", self.SCROLL)
        self.assertIn("Searching loaded messages; load earlier for older matches", self.SCROLL)
        self.assertIn('Text("loaded")', self.SCROLL)
        self.assertIn("if model.hasEarlierHistory {", self.SCROLL)

    def test_wide_tables_and_code_signal_horizontal_overflow(self) -> None:
        self.assertRegex(self.MARKDOWN, r"ScrollView\(\.horizontal, showsIndicators: true\)")
        self.assertNotIn("ScrollView(.horizontal, showsIndicators: false)", self.MARKDOWN)


class SettingsAndDrawerInformationArchitecture(unittest.TestCase):
    SETTINGS = read("Apps", "DuneMobile", "Views", "SettingsScreen.swift")
    DRAWER = read("Apps", "DuneMobile", "Views", "ConversationDrawer.swift")

    def test_settings_root_is_a_task_index_with_a_host_summary(self) -> None:
        body = block(self.SETTINGS, "List {", "            groupHeader(\"Host\")")
        for part in ("Current host", "MobileConnectionPill", "app.hostLabel"):
            self.assertIn(part, body, part)
        for part in ("Connection & saved hosts", "Agent runtime sign-ins", "Paired devices",
                     "Chat", "Voice", "Appearance", "Notifications", "Storage & cache",
                     "Diagnostics", "Updates", "About"):
            self.assertIn(part, self.SETTINGS, part)
        self.assertIn("private struct SettingsDetail", self.SETTINGS)

    def test_drawer_first_panel_puts_model_and_search_first(self) -> None:
        first = block(self.DRAWER, "panel {", "panel {")
        self.assertLess(first.index('row("Model"'), first.index('row("Search conversations"'))
        self.assertIn("onModel", first)
        self.assertIn("onSearch", first)
        self.assertIn(".accessibilityHint(hint ?? \"\")", self.DRAWER)


class ConnectionAndStateCopy(unittest.TestCase):
    BANNER = read("Sources", "DuneUI", "ConnectionBanner.swift")

    def test_connecting_has_a_banner_and_offline_does_not_promise_queueing(self) -> None:
        self.assertIn("case connecting", self.BANNER)
        self.assertIn("case .connecting: return .connecting", self.BANNER)
        self.assertIn("Connecting to \\(host)", self.BANNER)
        self.assertNotIn("Your next message queues", self.BANNER)
        self.assertNotIn("reachable on the tailnet", self.BANNER)
        self.assertIn("reachable on this network or the tailnet", self.BANNER)

    def test_roster_accessibility_names_working_state(self) -> None:
        for path in (("Apps", "DuneMobile", "Views", "BotListScreen.swift"),
                     ("Apps", "DuneMac", "Sidebar", "SidebarBotList.swift")):
            source = read(*path)
            self.assertIn("botActivityStore.tracker.activity(for: bot.id)", source, path)
            self.assertIn("if activity != .idle { parts.append(activity.label) }", source, path)


class AccessibilityRolesAndGlass(unittest.TestCase):
    GLASS = read("Sources", "DuneUI", "LiquidGlass.swift")

    def test_glass_respects_reduce_transparency_and_increased_contrast(self) -> None:
        for part in ("@Environment(\\.accessibilityReduceTransparency)",
                     "@Environment(\\.colorSchemeContrast)",
                     "Tokens.surfaceRaised", "Tokens.borderStrong",
                     "glassEffect(interactive ? .regular.interactive() : .regular, in: shape)",
                     "shape.fill(.ultraThinMaterial)"):
            self.assertIn(part, self.GLASS)


class WebTouchAndFocus(unittest.TestCase):
    CSS = read("duned", "assets", "web", "app.css")
    SEARCH = read("duned", "src", "web", "search.rs")

    def test_pin_control_is_visible_without_hover(self) -> None:
        self.assertIn("@media (hover: none)", self.CSS)
        self.assertRegex(self.CSS, r"@media \(hover: none\) \{\s*\.pin-btn \{ opacity: 1; \}")

    def test_search_input_has_touch_width_and_focus_ring(self) -> None:
        self.assertIn('.search-form input[type="search"]:focus-visible', self.CSS)
        self.assertIn("@media (max-width: 480px)", self.CSS)
        self.assertIn('aria-label="Search every conversation"', self.SEARCH)


if __name__ == "__main__":
    unittest.main()
