"""Settings navigation: a vertical sidebar on the Mac, the same groups on the phone.

Thirteen panes in a horizontal `TabView` pushed the last ones behind an overflow chevron, so a
settings window's contents depended on its width — and the owner reported tabs they could not reach
without discovering the chevron. The navigation is now one enumerated list drawn as a sidebar, with
the window resizable and the sidebar scrollable.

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
    "Chat", "Bots", "Approvals", "Providers", "Integrations", "Computer", "Connection",
    "Vault", "Appearance", "Notifications", "Caching", "Shortcuts", "About",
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
    def test_all_thirteen_panes_are_cases_with_a_title(self):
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
        self.assertIn("case .providers, .integrations, .computer, .connection: return .host", mapping)
        self.assertIn("case .vault, .appearance, .notifications, .caching: return .account", mapping)

    def test_every_settings_view_is_still_constructed(self):
        for view in ("ChatSettingsTab", "BotsSettingsTab", "ApprovalSettingsTab",
                     "ProvidersSettingsTab", "IntegrationsTab", "LocalComputerSettingsView",
                     "ConnectionSettingsTab", "VaultSettingsTab", "AppearanceSettingsTab",
                     "NotificationsSettingsTab", "CachingSettingsTab", "ShortcutsSettingsTab",
                     "AboutSettingsTab"):
            self.assertIn(view + "(", MAC_SRC, f"{view} is no longer reachable")


class ThePhoneSettingsAreGrouped(unittest.TestCase):
    def test_the_same_four_groups_in_the_same_order(self):
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]
        groups = ["Conversations", "Host", "Account", "This phone"]
        positions = [body.index(f'groupHeader("{group}")') for group in groups]
        self.assertEqual(positions, sorted(positions), "the groups are out of order")

    def test_the_sections_sit_under_their_group(self):
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]

        def order(*names: str) -> list[int]:
            return [body.index(name) for name in names]

        conversations = order('groupHeader("Conversations")', "chatSection", "rosterSection",
                              "approvalsSection", 'groupHeader("Host")')
        self.assertEqual(conversations, sorted(conversations))
        host = order('groupHeader("Host")', "connectionSection", "providersSection",
                     "accountsSection", 'groupHeader("Account")')
        self.assertEqual(host, sorted(host))
        account = order('groupHeader("Account")', "vaultSection", "appearanceSection",
                        "notificationsSection", "storageSection", 'groupHeader("This phone")')
        self.assertEqual(account, sorted(account))
        self.assertGreater(body.index('groupHeader("This phone")'), body.index("storageSection"))

    def test_the_phone_has_not_lost_a_section(self):
        body = PHONE_SRC[PHONE_SRC.index("    var body: some View {"):]
        body = body[:body.index(".listStyle(.insetGrouped)")]
        for section in ("chatSection", "rosterSection", "approvalsSection", "connectionSection",
                        "providersSection", "accountsSection", "vaultSection", "appearanceSection",
                        "notificationsSection", "storageSection", "devicesSection",
                        "diagnosticsSection", "updateSection", "aboutSection"):
            self.assertIn(section, body, f"{section} is no longer on the screen")


if __name__ == "__main__":
    unittest.main()
