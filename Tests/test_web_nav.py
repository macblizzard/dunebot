"""Navigation parity: the bot panel, search, a folded rail, and pinned chats.

`docs/WEB_PARITY.md` closed the shell and the conversation; these are the four controls that still
had no twin on the web. Each one is a contract with the Mac, so each is pinned against the Mac's own
source rather than against a sentence here:

* **the bot pill is a door.** The Mac's pill opens `MacBotPanel`; the web pill is a link to
  `/app/bots/{bot}/panel`, and every bot-scoped row the Mac draws is named on that page. A row the
  page cannot perform is drawn read-only with its reason, never omitted.
* **search is real.** The sidebar control is a link, not a disabled button, and the route it reaches
  searches the host's own message store (`Store::search_harness`), with empty and no-results states.
* **the rail folds and remembers.** The choice is a cookie, as device-local as the theme; the folded
  markup draws faces and drops every text node, and the toggle's `aria-expanded`/title follow it.
* **pinned chats come first.** One ordering function, pinned first, reading a device-local cookie —
  and the Swift constant it matches (`BotGrouping.pinnedName`).
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
MOD = WEB / "mod.rs"
ROSTER = WEB / "roster.rs"
PANEL = WEB / "panel.rs"
SEARCH = WEB / "search.rs"
PINS = WEB / "pins.rs"
RAIL = WEB / "rail.rs"
STORE = ROOT / "duned" / "src" / "store.rs"
MAC_PANEL = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotPanel.swift"
MAC_GROUPING = ROOT / "Sources" / "DuneAppKit" / "BotGrouping.swift"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with `//` comments stripped, so a guard never matches its own prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


MODULE = code(read(MOD))
ROSTER_CODE = code(read(ROSTER))
PANEL_CODE = code(read(PANEL))
SEARCH_CODE = code(read(SEARCH))
PINS_CODE = code(read(PINS))
RAIL_CODE = code(read(RAIL))
STORE_CODE = code(read(STORE))
NAV = MODULE[MODULE.index("fn nav("):MODULE.index("const GEAR")]


def web_panel_rows() -> list[str]:
    """The panel's row list, read from the one constant that draws it."""
    body = PANEL_CODE[PANEL_CODE.index("pub(crate) const ROWS"):]
    body = body[: body.index("];")]
    return re.findall(r'"([^"]+)"', body)


def mac_panel_rows() -> list[str]:
    """Every `row("…")` the Mac's bot panel draws, in order."""
    return re.findall(r'row\("([^"]+)"', read(MAC_PANEL))


class ThePillIsADoor(unittest.TestCase):
    def test_the_pill_links_to_a_panel_route(self) -> None:
        self.assertIn('href={ "/app/bots/" (bot) "/panel" }', MODULE,
                      "the bot pill is not a link to the panel")
        self.assertIn('.route("/app/bots/{bot}/panel", get(panel::page))', MODULE,
                      "the panel route is not wired")
        self.assertNotIn("The bot panel is not in the web app yet", MODULE,
                         "the pill still says the panel does not exist")

    def test_every_bot_scoped_row_the_mac_draws_is_present(self) -> None:
        # The panel's own verbs (name, archive, compress, reset, search-this-chat) belong to the
        # conversation and are drawn there; everything else acts on the bot and must be a web row.
        conversation_verbs = {
            "Search this conversation",
            "Rename conversation",
            "Archive conversation",
            "Previous conversations",
            "Compact conversation",
            "Mark all as read",
            "Reset chat",
        }
        drawn = [row for row in mac_panel_rows() if row not in conversation_verbs]
        self.assertGreaterEqual(len(drawn), 7, "the Mac's bot panel row list did not parse")
        web = set(web_panel_rows())
        for row in drawn:
            self.assertIn(row, web, f"the Mac draws `{row}`; the web panel has no such row")

    def test_the_settings_rows_the_panel_adds_are_named_too(self) -> None:
        # The Mac reaches the rest of a bot's settings through the panel's own sheet; the web panel
        # is the one page, so those rows are here by name.
        for row in ("Soul", "Memory", "Category", "Delete"):
            self.assertIn(row, web_panel_rows(), f"the panel has no `{row}` row")

    def test_a_write_row_goes_through_a_host_route(self) -> None:
        # Each writing row posts to a panel route, and the panel calls the host's own handler —
        # never a second writer of the same file.
        for needle in (
            'action={ "/app/bots/" (bot) "/panel/persona" }',
            'action={ "/app/bots/" (bot) "/panel/notes" }',
            'action={ "/app/bots/" (bot) "/panel/memory/" (file) }',
            'action={ "/app/bots/" (bot) "/panel/skills/" (name) }',
            'action={ "/app/bots/" (bot) "/panel/mcp/" (name) }',
            'action={ "/app/bots/" (bot) "/panel/category" }',
        ):
            self.assertIn(needle, PANEL_CODE, f"no form for {needle}")
        for call in (
            "crate::instructions::put_persona(",
            "crate::instructions::put_one(",
            "crate::bot_docs::notes_put(",
            "crate::bot_docs::memory_put(",
            "crate::bot_skills::set_enabled(",
            "crate::bot_mcp::set_enabled(",
            "crate::categories::legacy_put_bot_category(",
        ):
            self.assertIn(call, PANEL_CODE, f"the panel does not call the host's {call}")
        self.assertIn('name="_csrf"', PANEL_CODE, "the panel's forms carry no CSRF token")

    def test_a_row_with_no_browser_path_is_drawn_read_only_saying_so(self) -> None:
        self.assertIn("fn read_only(", PANEL_CODE)
        self.assertIn('class="settings-disabled"', PANEL_CODE)
        self.assertIn("Native only", PANEL_CODE)
        self.assertIn('"Computer"', PANEL_CODE)
        self.assertIn('"Library"', PANEL_CODE)


class SearchIsReal(unittest.TestCase):
    def test_the_sidebar_control_is_a_link_not_a_disabled_button(self) -> None:
        self.assertIn('href="/app/search"', NAV, "the floor's search is not a link")
        search_control = NAV[NAV.index('href="/app/search"'):]
        search_control = search_control[: search_control.index("(maud::PreEscaped(LUPA))")]
        self.assertNotIn("disabled", search_control, "search is still drawn dead")
        self.assertIn('title="Search bots and messages"', search_control)

    def test_its_route_exists_and_reads_the_hosts_message_store(self) -> None:
        self.assertIn('.route("/app/search", get(search::page))', MODULE)
        self.assertIn("search_harness(", SEARCH_CODE,
                      "the page does not read the host's transcript search")
        self.assertIn("pub fn search_harness", STORE_CODE,
                      "the store has no cross-bot transcript reader")
        self.assertIn("harness_messages", STORE_CODE)
        # The search never reads a second store.
        self.assertNotIn("web/conversations", SEARCH_CODE)

    def test_results_are_grouped_by_bot_with_a_link_into_the_conversation(self) -> None:
        self.assertIn('class="search-group" data-bot=(bot)', SEARCH_CODE)
        self.assertIn('href={ "/app/bots/" (bot) }', SEARCH_CODE)
        self.assertIn('mark { (hit) }', SEARCH_CODE, "the matched line is not drawn with its match")

    def test_the_empty_and_no_results_states_are_stated(self) -> None:
        self.assertIn('data-state="empty"', SEARCH_CODE)
        self.assertIn('data-state="no-results"', SEARCH_CODE)
        self.assertIn('data-state="short"', SEARCH_CODE)
        self.assertIn("No messages match", SEARCH_CODE)


class TheRailFolds(unittest.TestCase):
    def test_the_fold_is_a_device_local_cookie(self) -> None:
        self.assertIn('pub const COOKIE: &str = "dunebot.rail"', RAIL_CODE)
        self.assertIn(".route(\"/app/rail\", post(set_rail))", MODULE)
        self.assertIn("rail::chosen(req.headers())", MODULE,
                      "the header layer does not read the fold cookie")
        self.assertIn("cookie_header(folded)", MODULE, "the toggle does not write the cookie")

    def test_the_folded_markup_is_faces_only(self) -> None:
        self.assertIn('class=(if folded { "rail is-folded" } else { "rail" })', NAV)
        self.assertIn('data-rail=(if rail::current() { "folded" } else { "open" })', MODULE)
        # The row's text block is behind `@if !folded`; the face is outside it.
        face_at = NAV.index("(face::markup(")
        guard_at = NAV.index("@if !folded {", face_at)
        row_main_at = NAV.index('class="row-main"', face_at)
        self.assertLess(face_at, guard_at, "the face comes first")
        self.assertLess(guard_at, row_main_at, "the row's text is behind the fold guard")
        # The pin is a text-row affordance too; it is behind the same guard.
        self.assertLess(guard_at, NAV.index('class="row-pin"', face_at))

    def test_the_toggle_keeps_its_aria_expanded_and_title_honest(self) -> None:
        self.assertIn('aria-expanded=(if folded { "false" } else { "true" })', NAV)
        self.assertIn('title=(if folded { "Expand the bot list" } else { "Collapse the bot list" })', NAV)


class PinnedChatsComeFirst(unittest.TestCase):
    def test_there_is_one_ordering_function_and_it_is_pinned_first(self) -> None:
        sorters = [path.name for path in sorted(WEB.glob("*.rs"))
                   if re.search(r"^\s*(rows|bots)\.sort(_by|_unstable_by)?\(", code(read(path)), re.M)]
        self.assertEqual(sorters, ["roster.rs"], "roster ordering must live in one file")
        self.assertIn("pub fn order_rows(rows: &mut [BotRow], pinned: &super::pins::Pinned)",
                      ROSTER_CODE)
        body = ROSTER_CODE[ROSTER_CODE.index("pub fn order_rows("):]
        body = body[: body.index("\n}\n")]
        self.assertIn("pinned.contains(&left.id)", body)
        self.assertIn("pinned.contains(&right.id)", body)
        self.assertLess(body.index("pinned.contains"), body.index("partial_cmp"),
                        "the pin is compared before the timestamp")
        self.assertNotIn("sort_newest_first", ROSTER_CODE)

    def test_the_pinned_heading_is_the_macs(self) -> None:
        grouping = read(MAC_GROUPING)
        self.assertIn('pinnedName = "Pinned"', grouping)
        self.assertIn('pub const PINNED: &str = "Pinned"', ROSTER_CODE)
        self.assertIn("name: PINNED.to_string()", ROSTER_CODE)
        # The group is drawn before the categories and last only after Uncategorized.
        self.assertLess(ROSTER_CODE.index("name: PINNED.to_string()"),
                        ROSTER_CODE.index("groups.extend("))

    def test_the_pin_is_a_device_local_cookie_and_every_row_offers_it(self) -> None:
        self.assertIn('pub const COOKIE: &str = "dunebot.pins"', PINS_CODE)
        self.assertIn('pins::chosen(req.headers())', MODULE)
        self.assertIn('.route("/app/pins", post(set_pin))', MODULE)
        self.assertIn('method="post" action="/app/pins"', NAV, "the row has no pin affordance")
        self.assertIn('aria-pressed=', NAV)
        self.assertIn('name="pin"', NAV)

    def test_the_row_says_whether_it_is_pinned(self) -> None:
        self.assertIn('data-pinned=(if pinned.contains(&row.id) { "true" } else { "false" })', NAV)


if __name__ == "__main__":
    unittest.main()
