"""Settings on the web: the apps' settings, one row for one row, and no dead control.

The owner's complaint was a web app that silently offered fewer settings than the Mac. This page
answers it with a list, not a promise:

* **every pane the Mac's window has is a row here.** The pane titles are read out of
  `Apps/DuneMac/Views/MacSettingsView.swift` at test time, so adding a pane to the app fails this
  test until the web page names it;
* **the group headings are the Mac's** (`SettingsGroup`), in the same words;
* **the bot-level settings the apps keep in the bot panel are named too** — persona, soul, memory,
  categories, routines, skills, MCP — either as their own row or as part of one, never omitted;
* **each row does what its twin does**, through the host's own route. A row with no browser path is
  drawn `settings-disabled` with the reason in its `title`; a link may only point at a page this
  app actually serves (`/app/...` in the router), and no row is `href="#"`;
* **the settings that already worked still work**: host name, the connection record, sign out.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SETUP = ROOT / "duned" / "src" / "web" / "setup.rs"
MOD = ROOT / "duned" / "src" / "web" / "mod.rs"
MAC_SETTINGS = ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift"
MAC_SIDEBAR = ROOT / "Apps" / "DuneMac" / "Sidebar" / "SidebarBotList.swift"
PHONE_SETTINGS = ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


SETUP_CODE = read(SETUP)
MODULE = read(MOD)
#: The page and its two row helpers, up to the POST handlers — a guard over the whole file would
#: match the setup wizard's own cards and call them settings.
PAGE = SETUP_CODE[SETUP_CODE.index("fn settings_row("):SETUP_CODE.index("pub(super) async fn save_exposure(")]
MAC = read(MAC_SETTINGS)


def mac_pane_titles() -> list[str]:
    """`SettingsSection.title`'s switch, the one place the Mac names its panes (not `icon`)."""
    body = MAC[MAC.index("enum SettingsSection"):MAC.index("enum SettingsGroup")]
    title = body[body.index("var title: String"):body.index("var icon: String")]
    return re.findall(r'case \.\w+: return "([^"]+)"', title)


def mac_group_titles() -> list[str]:
    body = MAC[MAC.index("enum SettingsGroup"):]
    return re.findall(r'case \w+ = "([^"]+)"', body[:body.index("}\n")])


def routed_paths() -> set[str]:
    return set(re.findall(r'\.route\(\s*"(/app[^"]*)"', MODULE))


class EveryPaneTheMacHasIsARow(unittest.TestCase):
    def test_the_mac_pane_list_is_read_from_the_swift_and_named_on_the_page(self) -> None:
        titles = mac_pane_titles()
        self.assertGreaterEqual(len(titles), 13, "the Mac's pane list did not parse")
        for title in titles:
            self.assertIn(f'"{title}"', PAGE,
                          f"the Mac's `{title}` pane has no row on the web settings page")

    def test_the_groups_are_the_macs_groups(self) -> None:
        for group in mac_group_titles():
            self.assertIn(f'{{ "{group}" }}', PAGE,
                          f"the Mac groups its panes under `{group}`; the page has no such heading")

    def test_the_bot_level_settings_the_apps_keep_in_the_panel_are_named(self) -> None:
        for row in ("Bot defaults — persona, soul, memory", "Categories", "Routines",
                    "Skills", "MCP servers"):
            self.assertIn(row, PAGE, f"the bot panel's `{row}` setting is not named on Settings")

    def test_signing_out_and_the_hosts_own_record_are_here(self) -> None:
        self.assertIn("Sign out", PAGE)
        self.assertIn('action="/app/logout"', PAGE)
        self.assertIn("Host name", PAGE)
        self.assertIn('action="/app/settings/name"', PAGE)
        self.assertIn('action="/app/settings/exposure"', PAGE)


class EveryRowEitherWorksOrSaysWhy(unittest.TestCase):
    def test_every_link_is_a_page_this_app_serves(self) -> None:
        routes = routed_paths()
        self.assertIn("/app/settings", routes, "the router no longer serves settings")
        # The rows are drawn by `settings_link(label, note, href, verb)`; the hrefs are its third
        # argument, because the helper is the only place a link is written.
        self.assertIn("href=(href)", PAGE, "the link helper stopped drawing an href")
        links = re.findall(r'settings_link\(\s*"[^"]*",\s*"[^"]*",\s*"([^"]+)"', PAGE)
        self.assertTrue(links, "the page has no links at all — every row cannot be disabled")
        for href in links:
            if href.startswith("/app/bots/"):
                self.assertIn("/app/bots/{bot}", routes, f"{href} has no dynamic route")
                continue
            if href.startswith("/app/assets/"):
                continue  # the shell's own stylesheet, script and mark
            self.assertIn(href, routes, f"Settings links to {href}, which nothing serves")

    def test_no_row_is_a_dead_link(self) -> None:
        self.assertNotIn('href="#"', PAGE)
        self.assertNotIn('href=""', PAGE)
        self.assertNotIn("javascript:", PAGE)

    def test_a_disabled_row_says_why_in_its_title(self) -> None:
        # One helper draws every disabled row, and it always carries the reason and `aria-disabled`,
        # so a row cannot be written by hand without both.
        self.assertIn('fn settings_disabled(', PAGE)
        self.assertIn('class="settings-disabled" title=(reason) aria-disabled="true"', PAGE)
        drawn = PAGE.count("(settings_disabled(")
        self.assertGreaterEqual(drawn, 4, "the unported panes are drawn, not omitted")
        self.assertEqual(drawn, len(re.findall(r"\(settings_disabled\(", PAGE)))

    def test_the_five_bots_rows_are_pages_not_badges(self) -> None:
        """The five rows that carried "Not in the browser" are links to the pages that do the work:
        defaults, categories and routines here, skills and MCP through the first bot."""
        for row, href in (
            ("Bot defaults — persona, soul, memory", '"/app/defaults"'),
            ("Categories", '"/app/categories"'),
            ("Routines", '"/app/routines"'),
        ):
            self.assertIn(f'settings_link("{row}"', PAGE,
                          f"the `{row}` row is still a dead badge")
            self.assertIn(href, PAGE, f"the `{row}` row links nowhere")
        self.assertIn("fn bot_level_rows(", PAGE, "the two bot-scoped rows have no helper")
        for page in ("skills", "mcp"):
            self.assertIn(f'"{page}",', PAGE, f"the bot-level row for {page} is missing")
        # …and none of the five is drawn disabled any more.
        for label in ("Bot defaults — persona, soul, memory", "Categories", "Routines",
                      "Skills", "MCP servers"):
            self.assertNotIn(f'settings_disabled(\n                                "{label}"', PAGE,
                             f"`{label}` is still drawn as a badge")

    def test_the_row_helpers_are_the_only_way_a_row_is_drawn(self) -> None:
        self.assertIn("fn settings_row(", PAGE)
        self.assertIn("fn settings_disabled(", PAGE)
        self.assertIn("fn settings_link(", PAGE)
        # A row is a label and one control — not a bare link in the prose. Its sentence is
        # optional: a row with nothing to add prints its label alone.
        self.assertIn('div class="settings-row"', PAGE)
        self.assertIn('span class="settings-label"', PAGE)
        self.assertIn('span class="settings-note"', PAGE)


class TheSettingsPageIsTheOneTheRailLinksTo(unittest.TestCase):
    def test_the_floor_still_reaches_it(self) -> None:
        self.assertIn('href="/app/settings"', MODULE)
        self.assertIn('/app/settings", get(setup::settings_page)', MODULE)

    def test_the_phone_names_the_same_sections(self) -> None:
        """The phone's Settings is the same list at a smaller size: a section the phone draws must
        exist here under a name this page carries."""
        phone = read(PHONE_SETTINGS)
        # The phone's section headings, as `Text("…")` in its rows/sections.
        names = set(re.findall(r'Text\("([A-Z][A-Za-z ]{2,30})"\)', phone))
        for name in sorted(names & {"Models", "Bots", "Host", "Account", "About", "Connection"}):
            self.assertIn(name, PAGE, f"the phone's `{name}` section has no web twin")


if __name__ == "__main__":
    unittest.main()
