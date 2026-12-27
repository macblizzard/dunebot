"""Settings navigation: a vertical sidebar on the Mac, the same groups on the phone.

Thirteen panes in a horizontal `TabView` pushed the last ones behind an overflow chevron, so a
settings window's contents depended on its width — and the owner reported tabs they could not reach
without discovering the chevron. The navigation is now one enumerated list drawn as a sidebar, with
the window resizable and the sidebar scrollable. (Fourteen now: Desktop was added beside Connection,
and this list is how a sixteenth would be caught.)

The promise these guards hold is not "it looks like a sidebar". It is **nothing is unreachable**:
every pane the window had is a case, every case is drawn by the sidebar, and every case has a view
in an exhaustive `switch` — so a new pane cannot be added without appearing in the sidebar, and a
pane cannot silently disappear.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MAC = ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift"
PHONE = ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift"

MAC_SRC = MAC.read_text(encoding="utf-8")
PHONE_SRC = PHONE.read_text(encoding="utf-8")

#: Every pane the window had before the sidebar, and still has after it.
PANES = [
    "Chat", "Bots", "Approvals", "Agent runtimes", "Integrations", "Computer", "Connection",
    "Desktop", "Vault", "Appearance", "Notifications", "Caching", "Jobs", "Shortcuts", "About",
]

GROUPS = ["Conversations", "Host", "Account", "This Mac"]


def section_body(source: str) -> str:
    start = source.index("enum SettingsSection")
    end = source.index("enum SettingsGroup")
    return source[start:end]


class TheMacHasASidebarNotATabStrip(unittest.TestCase):
    def test_no_tab_view_and_no_tab_items(self):
        for token in ("TabView", "tabItem", "overflow"):
            hits = [line.strip() for line in MAC_SRC.splitlines() if token.lower() in line.lower()]
            self.assertEqual(hits, [], f"{token} is still in the settings window: {hits}")

    def test_the_sidebar_scrolls_and_the_window_resizes(self):
        self.assertIn("ScrollView(.vertical)", MAC_SRC)
        self.assertIn(".frame(width: 200)", MAC_SRC)
        # A minimum, not a fixed size: the window is resizable.
        self.assertIn(".frame(minWidth: 820, minHeight: 500)", MAC_SRC)
        self.assertNotIn(".frame(width: 820, height: 500)", MAC_SRC)

    def test_the_selected_row_is_marked_with_the_brand_accent(self):
        self.assertIn("Tokens.accentSoft", MAC_SRC)
        self.assertIn("Tokens.accent", MAC_SRC)
        self.assertIn("selected ? Tokens.accentText : Tokens.textSecondary", MAC_SRC)

    def test_each_row_is_an_icon_and_a_label(self):
        body = MAC_SRC[MAC_SRC.index("private func sidebarRow("):]
        body = body[:body.index("\n    /// The selected pane")]
        self.assertIn("Image(systemName: item.icon)", body)
        self.assertIn("Text(item.title)", body)


class EveryPaneIsReachable(unittest.TestCase):
    def test_every_pane_is_a_case_with_a_title(self):
        body = section_body(MAC_SRC)
        cases = re.findall(r"^\s+case (\w+)", body, flags=re.MULTILINE)
        # The grouped `case a, b, c` lines are part of the enumeration too.
        grouped = re.findall(r"^\s+case ((?:\w+, )+\w+)$", body, flags=re.MULTILINE)
        names = set(cases)
        for line in grouped:
            names.update(part.strip() for part in line.split(","))
        self.assertEqual(len(names), len(PANES), f"cases: {sorted(names)}")
        for pane in PANES:
            self.assertIn(f'return "{pane}"', body, f"{pane} has no title")

    def test_the_switch_draws_every_case(self):
        body = MAC_SRC[MAC_SRC.index("@ViewBuilder\n    var detail: some View"):]
        drawn = set(re.findall(r"case \.(\w+):", body))
        cases = set(re.findall(r"^\s+case (\w+)", section_body(MAC_SRC), flags=re.MULTILINE))
        for line in re.findall(r"^\s+case ((?:\w+, )+\w+)$", section_body(MAC_SRC), flags=re.MULTILINE):
            cases.update(part.strip() for part in line.split(","))
        self.assertEqual(drawn, cases,
                         "the sidebar and the switch must name the same panes — a missing arm is "
                         "a blank window, and Swift's exhaustiveness check is the second guard")

    def test_the_sidebar_draws_the_enumerated_list_group_by_group(self):
        body = MAC_SRC[MAC_SRC.index("var sidebar: some View"):]
        body = body[:body.index("private func sidebarRow")]
        self.assertIn("ForEach(SettingsGroup.allCases)", body)
        self.assertIn("SettingsSection.allCases.filter { $0.group == group }", body)

    def test_the_four_groups_and_their_members(self):
        body = MAC_SRC[MAC_SRC.index("enum SettingsGroup"):]
        body = body[:body.index("// MARK: - The sidebar")]
        for name in ("conversations", "host", "account", "thisMac"):
            self.assertIn(f"case {name}", body)
        # Conversations / Host / Account carry the panes the report asked for.
        mapping = section_body(MAC_SRC)
        self.assertIn("case .chat, .bots, .approvals: return .conversations", mapping)
        # Connection leads the Host group (owner, 2026-12-07): the enum's order is the sidebar's.
        self.assertIn("case .connection, .providers, .integrations, .computer, .desktop: return .host", mapping)
        self.assertIn("case .vault, .appearance, .notifications, .caching, .jobs: return .account", mapping)

    def test_every_settings_view_is_still_constructed(self):
        for view in ("ChatSettingsTab", "BotsSettingsTab", "ApprovalSettingsTab",
                     "ProvidersSettingsTab", "IntegrationsTab", "LocalComputerSettingsView",
                     "ConnectionSettingsTab", "DesktopSettingsPane", "VaultSettingsTab",
                     "AppearanceSettingsTab", "NotificationsSettingsTab", "CachingSettingsTab",
                     "ShortcutsSettingsTab", "AboutSettingsTab", "JobsSettingsTab"):
            self.assertIn(view + "(", MAC_SRC, f"{view} is no longer reachable")


class ThePhoneSettingsAreGrouped(unittest.TestCase):
    def test_the_same_four_groups_in_the_same_order(self):
        # Host leads on both apps (owner, 2026-12-07): the screen is about one host, and the
        # conversation panes under it are about bots that already exist.
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]
        groups = ["Host", "Conversations", "Account", "This phone"]
        positions = [body.index(f'groupHeader("{group}")') for group in groups]
        self.assertEqual(positions, sorted(positions), "the groups are out of order")

    def test_the_sections_sit_under_their_group(self):
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]

        def order(*names: str) -> list[int]:
            return [body.index(name) for name in names]

        host = order('groupHeader("Host")', "Connection & saved hosts",
                     "Agent runtime sign-ins", "Integrations", "Secrets vault",
                     "Paired devices", 'groupHeader("Conversations")')
        self.assertEqual(host, sorted(host))
        conversations = order('groupHeader("Conversations")', '"Chat"', '"Voice"',
                              "Bots & backup", "Approvals", "Scheduled jobs",
                              'groupHeader("Account")')
        self.assertEqual(conversations, sorted(conversations))
        account = order('groupHeader("Account")', '"Appearance"', '"Notifications"',
                        "Storage & cache", 'groupHeader("This phone")')
        self.assertEqual(account, sorted(account))
        phone = order('groupHeader("This phone")', '"Diagnostics"', '"Updates"', '"About"')
        self.assertEqual(phone, sorted(phone))

    def test_the_phone_has_not_lost_a_section(self):
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]
        # Every previous settings section is reachable: either in a focused subpage or behind
        # its existing dedicated screen.
        for section in ("connectionSection", "desktopSection", "savedHostsSection",
                        "setupInstructionsSection", "chatSection", "voiceSection",
                        "rosterSection", "approvalsSection", "jobsSection",
                        "appearanceSection", "notificationsSection", "storageSection",
                        "diagnosticsSection", "updateSection", "aboutSection"):
            self.assertIn(section, body, f"{section} is no longer reachable from Settings")
        for screen in ("ProviderLoginsScreen(model: model)", "IntegrationsScreen(model: model)",
                       "VaultScreen(model: model)", "DevicesScreen()"):
            self.assertIn(screen, body, f"{screen} is no longer reachable from Settings")

    def test_the_root_is_an_index_without_eager_detail_loads(self):
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]
        for label in ("Appearance", "Chat", "Voice", "Notifications"):
            self.assertIn(f'"{label}"', body, f"{label} is not a root destination")
        # Root-level modifiers (after the List closes) must not start any of the seven detail loads.
        root = PHONE_SRC[PHONE_SRC.index(".listStyle(.insetGrouped)"):]
        root = root[:root.index(".sheet(isPresented: $showLog)")]
        for eager in ("loadDevices", "loadBotDefaults", "loadCacheState", "loadApprovals",
                      "loadReasoning", "loadVoice", "refreshHarnesses"):
            self.assertNotIn(eager, root, f"{eager} still runs when Settings opens")
        # Detail-specific loads live on their destinations.
        self.assertIn(".task { await loadReasoning() }", body)
        self.assertIn(".task { await loadVoice() }", body)
        self.assertIn(".task { await loadApprovals() }", body)
        self.assertIn(".task { await model.loadBotDefaults() }", body)


class NoSettingsButtonPromisesASheetItDoesNotOpen(unittest.TestCase):
    """Complaint 4: `Settings…`, `Connect a new server…`, `Sign out…`, `Manage Devices…`,
    `Check for Updates…`.

    On macOS a trailing ellipsis is a promise: "this opens something else". Four of those five did
    not — Settings opened a sheet from a label that read like one, `Connect a new server…` did, and
    `Sign out…`, `Manage Devices…` and `Check for Updates…` did not. The owner asked for them all
    gone from the settings window and About, so the rule here is the simple one: **no button title
    in either window ends in an ellipsis** (ASCII three dots count too). Labels only — every button
    that opened a sheet still opens it, which the pane tests check on their own.
    """

    #: Every view the Settings window draws, plus the two shared panes it puts in the Bots list —
    #: and nothing else. A bot's own settings sheet is a different window and keeps its `Memory…`.
    FILES = (
        "Apps/DuneMac/Views/MacSettingsView.swift",
        "Apps/DuneMac/Views/AboutSettingsTab.swift",
        "Apps/DuneMac/Views/AppearanceSettingsTab.swift",
        "Apps/DuneMac/Views/ApprovalSettingsTab.swift",
        "Apps/DuneMac/Views/CachingSettingsTab.swift",
        "Apps/DuneMac/Views/IntegrationsTab.swift",
        "Apps/DuneMac/Views/LocalComputerSettingsView.swift",
        "Apps/DuneMac/Views/NotificationsSettingsTab.swift",
        "Apps/DuneMac/Views/ProvidersSettingsTab.swift",
        "Apps/DuneMac/Views/ShortcutsSettingsTab.swift",
        "Apps/DuneMac/Credentials/VaultPane.swift",
        "Sources/DuneUI/BotSettingsPanes.swift",
    )

    ELLIPSIS = ("\u2026", "...")

    def titles(self, source: str) -> list[str]:
        """Every string literal passed as a button's title.

        Two shapes, because SwiftUI has two: `Button("Title")` (and the brand's `DuneButton` /
        `TextButton`, which take one too, ternaries included) and `Button { } label: { Text("Title") }`.
        Comments are stripped first: a commented-out label is not a label.
        """
        text = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
        text = "\n".join(line.split("//", 1)[0] for line in text.splitlines())
        titles: list[str] = []
        literal = r'"((?:[^"\\]|\\.)*)"'
        for match in re.finditer(r'(?:Button|DuneButton|TextButton)\((?:[^()"]|"(?:[^"\\]|\\.)*")*\)', text):
            titles += re.findall(literal, match.group(0))
        for match in re.finditer(r"label:\s*\{\s*Text\(([^\n]*)", text):
            titles += re.findall(literal, match.group(1))
        return titles

    def test_no_button_title_ends_in_an_ellipsis(self) -> None:
        offenders = []
        for relative in self.FILES:
            path = ROOT / relative
            self.assertTrue(path.exists(), f"{relative} is gone")
            for title in self.titles(path.read_text(encoding="utf-8")):
                if title.endswith(self.ELLIPSIS):
                    offenders.append(f"{relative}: {title!r}")
        self.assertEqual(offenders, [], "these settings buttons still promise a sheet: " + ", ".join(offenders))

    def test_the_five_he_named_are_the_new_labels(self) -> None:
        for gone in ('"Settings…"', '"Connect a new server…"', '"Sign out…"',
                     '"Manage Devices…"', '"Check for Updates…"'):
            self.assertNotIn(gone, MAC_SRC, f"{gone} is still a button in the settings window")
        source = (ROOT / "Apps" / "DuneMac" / "Views" / "AboutSettingsTab.swift").read_text(encoding="utf-8")
        for gone in ('"Check for Updates…"', '"View log…"', '"Checking…"'):
            self.assertNotIn(gone, source, f"{gone} is still a button in About")
        self.assertIn('Button("Settings")', MAC_SRC)
        self.assertIn('Button("Connect a server")', MAC_SRC)
        self.assertIn('Button("Manage Devices", action: openDevices)', MAC_SRC)
        self.assertIn('Button("Sign out"', MAC_SRC)
        self.assertIn('Button("Check for Updates")', source)
        self.assertIn('Button("View log")', source)

    def test_the_menu_bar_keeps_its_own_convention(self) -> None:
        # A menu item's ellipsis is macOS's, not this window's: `Check for Updates…` in the app menu
        # still opens Sparkle's panel, and `Find in Conversation…` still opens the find bar.
        menu = (ROOT / "Apps" / "DuneMac" / "DuneMacApp.swift").read_text(encoding="utf-8")
        self.assertIn('Button("Check for Updates…")', menu)


class TheFlyoutStillOpensWhatItSays(unittest.TestCase):
    """The labels lost their ellipses; the presentations behind them stayed."""

    def test_the_settings_row_still_opens_the_bot_sheet(self) -> None:
        self.assertIn("Button(\"Settings\") { botForSettings = bot }", MAC_SRC)
        self.assertIn(".sheet(item: $botForSettings)", MAC_SRC)

    def test_about_still_opens_the_log_and_asks_the_updater(self) -> None:
        source = (ROOT / "Apps" / "DuneMac" / "Views" / "AboutSettingsTab.swift").read_text(encoding="utf-8")
        self.assertIn('Button("View log") { showLog = true }', source)
        self.assertIn(".sheet(isPresented: $showLog)", source)
        self.assertIn('Button("Check for Updates") {\n                    checkForUpdates()', source)

    def test_connect_a_server_still_presents_the_connect_step(self) -> None:
        self.assertIn(".sheet(isPresented: $showAddHost) {", MAC_SRC)
        self.assertIn("OnboardingView(store: store, flow: .anotherHost)", MAC_SRC)


if __name__ == "__main__":
    unittest.main()
