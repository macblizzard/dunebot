"""The shell: the same sidebar, the same floor, the same header as the Mac — and the host's groups.

`docs/WEB_PARITY.md` Phase 2 asks for the Mac's shell on the web page: bots grouped by category with
the counts, each row a bot with its face, its name, one line of what it last said and a stamp, the
selected row drawn the way the Mac draws it, the floor's three controls, and the bot pill for a
header. Phase 5 asks that a new Mac control cannot ship without its web twin being at least named;
this file is the part of that which can run today.

What it pins, and why each one is worth a test:

* **the categories are the host's** — the page reads `crate::categories` (or the engine's
  `bots.categories` on an engine-owned host) *per request*, in one function, and no other grouping
  exists in the web app. A cached or client-side grouping would let a bot moved in an app stay put
  here, which is the bug the owner reported in advance;
* **a host with no categories says so** — one group, and a sentence in the markup, so "one group"
  cannot be mistaken for "one category";
* **the row carries face + name + preview + time**, under the classes `app.css` draws;
* **the floor is three controls** — settings reaches `/app/settings`, and the two with no web
  destination are drawn `disabled` with a title that says why. Signing out moved to Settings, and
  Requests/Providers stay reachable, so nothing the page could do before became unreachable;
* **the header is the bot pill** — face and name in a capsule, not a bare title plus a harness chip;
* **the face is the Mac's face** — the same eleven-entry palette in the same order, and the same
  identity hash, both recomputed here from the reference algorithm rather than trusted.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
MOD = WEB / "mod.rs"
ROSTER = WEB / "roster.rs"
FACE = WEB / "face.rs"
ASSETS = WEB / "assets.rs"
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"
AUTH_ASSETS = ROOT / "duned" / "src" / "web" / "assets.rs"
MAC_SIDEBAR = ROOT / "Apps" / "DuneMac" / "Sidebar" / "SidebarBotList.swift"
MAC_HEADER = ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift"
MAC_GROUPING = ROOT / "Sources" / "DuneAppKit" / "BotGrouping.swift"
SWIFT_PALETTE = ROOT / "Sources" / "DuneUI" / "BotAvatarPalette.swift"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with its `//` comments stripped: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


MODULE = code(read(MOD))
ROSTER_CODE = code(read(ROSTER))
FACE_CODE = code(read(FACE))
CSS = read(APP_CSS)

#: The rail's markup is the `nav()` function; a guard that read the whole module would match the
#: composer or a settings card and call it a sidebar.
NAV = MODULE[MODULE.index("fn nav("):MODULE.index("const GEAR")]


def nav_markup() -> str:
    return NAV


class TheCategoriesAreTheHostsOwn(unittest.TestCase):
    def test_there_is_one_grouping_and_it_lives_in_roster(self) -> None:
        found = [path.name for path in sorted(WEB.glob("*.rs"))
                 if re.search(r"^pub fn group\(", code(read(path)), re.M)]
        self.assertEqual(found, ["roster.rs"], "the grouping must exist once, in web/roster.rs")
        self.assertIn("pub fn group(mut rows: Vec<BotRow>, document: &Categories)", ROSTER_CODE)
        # …and the rail draws what it is given instead of folding rows itself.
        self.assertNotIn("Vec<BotRow>", NAV)
        self.assertNotIn(".category_of(", NAV)
        self.assertIn("@for group in &roster.groups", NAV)

    def test_the_page_reads_the_hosts_categories_on_every_request(self) -> None:
        self.assertIn("crate::categories::read(&web.home)", ROSTER_CODE)
        self.assertIn("pub async fn read(web: &super::Web) -> Roster", ROSTER_CODE)
        # A page render reads; it never caches. A `static`/`OnceLock` here is exactly the drift the
        # owner described ("moving a bot in an app must show up moved on the web without a rebuild").
        for forbidden in ("static ", "OnceLock", "OnceCell", "lazy_static", "thread_local"):
            self.assertNotIn(forbidden, ROSTER_CODE, f"web/roster.rs caches with {forbidden.strip()}")
        self.assertIn("let roster = roster::read(&web).await;", MODULE)

    def test_an_engine_owned_host_asks_the_engine_as_the_apps_do(self) -> None:
        self.assertIn("crate::categories::engine_owns(&web.app.engine_home)", ROSTER_CODE)
        self.assertIn('"bots.categories"', ROSTER_CODE)
        self.assertIn("engine_document(", ROSTER_CODE)
        # The apps' fallback order — host first, engine on `engine_only` — is this module's too.
        self.assertIn("ENGINE_PATIENCE", ROSTER_CODE)

    def test_the_order_and_the_counts_are_the_apps(self) -> None:
        grouping = read(MAC_GROUPING)
        self.assertIn('uncategorizedName = "Uncategorized"', grouping)
        self.assertIn('pub const UNCATEGORISED: &str = "Uncategorized"', read(ROSTER))
        # The owner's arrangement first, then Uncategorized last — the Mac's documented order.
        self.assertIn("document.arranged()", ROSTER_CODE)
        self.assertLess(ROSTER_CODE.index("let arranged = document.arranged();"),
                        ROSTER_CODE.index("groups.push(Group"))
        # The count on the heading is the heading's own rows.
        self.assertIn('span class="group-count"', NAV)
        self.assertIn("group.bots.len()", NAV)

    def test_a_host_with_no_categories_is_one_group_that_admits_it(self) -> None:
        self.assertIn('pub const ALL_BOTS: &str = "All bots"', read(ROSTER))
        self.assertIn("no categories yet", read(ROSTER))
        self.assertIn('data-note="no-categories"', NAV)
        self.assertIn("(roster::NO_CATEGORIES)", NAV)
        self.assertIn("pub fn fallback(&self) -> bool", ROSTER_CODE)


class ARowIsAFaceANameAPreviewAndATime(unittest.TestCase):
    def test_the_row_carries_all_four(self) -> None:
        row = NAV[NAV.index('class=(if active == Some(row.id.as_str()) { "row is-selected" }'):]
        for part in ("face::markup(", 'class="row-name"', 'class="row-preview"', "row_stamp(row.at)"):
            self.assertIn(part, row, f"the sidebar row has no {part}")
        # The stamp is a machine-readable element with the stored epoch, localised by the script.
        self.assertIn('time class="row-time"', MODULE)
        self.assertIn('data-rel="1"', MODULE)
        self.assertIn("data-at=", MODULE)

    def test_the_row_says_which_bot_and_which_group_it_is(self) -> None:
        self.assertIn("data-bot=(row.id)", NAV)
        self.assertIn("data-category=(group.name)", NAV)
        self.assertIn('section class="group" data-category=(group.name)', NAV)

    def test_the_selected_row_is_drawn_as_drawn_on_the_mac(self) -> None:
        self.assertIn('"row is-selected"', NAV)
        self.assertIn('aria-current=', NAV)
        for rule in (".row.is-selected", ".row[aria-current=\"page\"]"):
            self.assertIn(rule, CSS, f"app.css does not draw {rule}")

    def test_the_preview_comes_from_the_same_transcript_the_page_draws(self) -> None:
        self.assertIn("store.harness_page(bot, None, 8)", MODULE,
                      "a preview must be read from the conversation, not from a second store")
        self.assertIn("fn latest(", MODULE)
        self.assertIn("fn one_line(", MODULE)

    def test_the_css_draws_every_part_of_the_row(self) -> None:
        for rule in (".roster", ".group-head", ".group-count", ".group-note", ".rows", ".row",
                     ".row .face", ".row-main", ".row-top", ".row-name", ".row-time",
                     ".row-preview"):
            self.assertIn(rule, CSS, f"app.css has no rule for {rule}")

    def test_the_face_is_the_macs_palette_in_the_macs_order(self) -> None:
        palette_source = read(SWIFT_PALETTE)
        # The `colors` array only: the same initialiser is used once more for the fallback entry, and
        # that one is a copy, not a twelfth colour.
        array = palette_source[palette_source.index("public static let colors"):]
        array = array[array.index("= ["):]
        array = array[:array.index("\n    ]")]
        swift = re.findall(
            r'BotAvatarColorDef\(id: "([^"]+)", name: "([^"]+)", hex: "([^"]+)"'
            r'(?:, previousHex: "([^"]+)")?\)',
            array)

        def rust_entry(match: re.Match[str]) -> tuple[str, str, str, str | None]:
            return (match.group(1), match.group(2), match.group(3), match.group(4) or None)

        rust = [rust_entry(m) for m in re.finditer(
            r'\("([^"]+)", "([^"]+)", "(#[0-9A-Fa-f]{6})", (?:Some\("([^"]+)"\)|None)\)', FACE_CODE)]
        swift = [(name, display, hexa, previous or None) for name, display, hexa, previous in swift]
        self.assertEqual(len(swift), 11, "the Swift palette changed size")
        self.assertEqual(rust, swift, "the web face palette is not the Mac's, in the Mac's order")

    def test_the_face_colour_is_the_same_hash_the_apps_use(self) -> None:
        """Recomputed from the reference algorithm — not read back from the Rust test's own pins."""
        palette = ["#FFFFFF", "#A97EFE", "#00C972", "#FF781C", "#1CC3B0", "#2A92FE",
                   "#FFAF38", "#A27952", "#FF3E51", "#FF5EB1", "#94A3B8"]

        def u32(value: int) -> int:
            return value & 0xFFFFFFFF

        def i32(value: int) -> int:
            value &= 0xFFFFFFFF
            return value - 2**32 if value >= 2**31 else value

        def imul(a: int, b: int) -> int:
            return i32((a * b) & 0xFFFFFFFF)

        def logical_shift(value: int, bits: int) -> int:
            return i32(u32(value) >> bits)

        def fnv1a_utf16(text: str) -> int:
            data = text.encode("utf-16-le")
            hash_ = 2166136261
            for index in range(0, len(data), 2):
                unit = data[index] | (data[index + 1] << 8)
                hash_ = u32((hash_ ^ unit) * 16777619)
            return hash_

        constant = 2654435769

        def colour(identity: str) -> str:
            seed = u32(fnv1a_utf16(identity) ^ constant)
            value = i32(u32(seed ^ constant))
            value = i32(value + 1831565813)
            next_ = imul(value ^ logical_shift(value, 15), 1 | value)
            next_ = i32(i32(next_ + imul(next_ ^ logical_shift(next_, 7), 61 | next_)) ^ next_)
            draw = u32(next_ ^ logical_shift(next_, 14)) / 4294967296
            return palette[int(draw * len(palette)) % len(palette)]

        for identity in ("cody", "aria", "dune🌵"):
            self.assertIn(f'assert_eq!(hashed_colour("{identity}"), "{colour(identity)}");', FACE_CODE,
                          f"the web face for {identity!r} is not the reference hash's colour")

    def test_the_face_is_svg_and_carries_no_style_attribute(self) -> None:
        self.assertIn('fill="#E07A3F"', read(FACE), "the eyes stay ember, on every body")
        self.assertIn("PreEscaped", read(FACE))
        markup_source = FACE_CODE[:FACE_CODE.index("#[cfg(test)]")]
        self.assertNotIn('style="', markup_source, "the page's CSP is `style-src 'self'`")
        self.assertNotIn("base64", FACE_CODE.replace('Some("data:image/png;base64,AAA")', ""),
                         "no base64 image is drawn from a face value")


class TheFloorIsTheMacsThreeControls(unittest.TestCase):
    def foot(self) -> str:
        return NAV[NAV.index('div class="railfoot"'):]

    def test_it_is_settings_search_and_the_toggle(self) -> None:
        foot = self.foot()
        self.assertEqual(foot.count('class="foot-btn'), 3, foot)
        self.assertIn('href="/app/settings"', foot, "settings is the one control with a destination")
        self.assertEqual(foot.count("disabled"), 2, "the other two have no web destination yet")

    def test_a_control_with_no_destination_says_so_and_is_not_a_link(self) -> None:
        foot = self.foot()
        for sentence in ("search is not built in the web app yet",
                         "the web app keeps it open for now"):
            self.assertIn(sentence, foot, f"no title explains {sentence!r}")
        # The two are `button`s, not `a href`: a link that goes nowhere is the thing forbidden here.
        buttons = [chunk for chunk in foot.split("button class=\"foot-btn")[1:]]
        self.assertEqual(len(buttons), 2, foot)
        for chunk in buttons:
            self.assertIn("disabled", chunk.split("}")[0], chunk)

    def test_the_old_tabs_row_is_gone_but_nothing_it_reached_is(self) -> None:
        self.assertNotIn('class="tabs"', NAV)
        self.assertNotIn('class="tab ', NAV)
        # Requests and Providers are still one click away — under the host's own heading, because
        # they are host-level and are not one of the owner's categories.
        self.assertIn('href="/app/cards"', NAV)
        self.assertIn('href="/app/providers"', NAV)
        self.assertIn('class="group group-host"', NAV)
        # Signing out moved to Settings, where the session belongs; the form still exists.
        self.assertNotIn('action="/app/logout"', NAV)
        self.assertIn('action="/app/logout"', read(WEB / "setup.rs"))
        self.assertIn('class="ghost signout"', read(WEB / "setup.rs"))

    def test_all_bots_is_reachable_from_the_rail(self) -> None:
        self.assertIn('class="foot-btn add" href="/app/bots"', NAV,
                      "the bots page is where a bot is created; it needs a door")


class TheHeaderIsTheBotPill(unittest.TestCase):
    def test_the_conversation_header_is_a_pill_with_a_face_and_a_name(self) -> None:
        self.assertIn('header class="chat-head"', MODULE)
        self.assertIn('div class="bot-pill"', MODULE)
        pill = MODULE[MODULE.index('div class="bot-pill"'):]
        pill = pill[:pill.index("header")] if "header" in pill else pill
        self.assertIn("face::markup(", pill, "the pill has no face")
        self.assertIn('span class="name"', pill)
        self.assertNotIn('span class="pill" title="harness"', MODULE,
                         "the harness is not a chip beside the title any more")

    def test_the_css_draws_the_pill(self) -> None:
        for rule in (".chat-head", ".bot-pill", ".bot-pill .face", ".bot-pill .name"):
            self.assertIn(rule, CSS, f"app.css has no rule for {rule}")

    def test_the_pill_is_the_size_the_mac_draws(self) -> None:
        tokens = {key: float(value) for key, value in
                  re.findall(r"public static (?:let|var) (\w+): CGFloat = ([0-9.]+)",
                             read(TOKENS_SWIFT))}
        self.assertRegex(CSS, r"--header-pill:\s+40px")
        self.assertRegex(CSS, r"--header-avatar:\s+28px")
        self.assertEqual(tokens["chatHeaderPill"], 40.0)
        self.assertEqual(tokens["chatHeaderAvatar"], 28.0)


class EveryShellElementTheMacHasIsNamedHere(unittest.TestCase):
    """The parity checklist `docs/WEB_PARITY.md` Phase 5 asks for, over the two phases shipped so far.

    Each row is a control or a row-part the Mac draws and the string that proves the web page names
    it. A Mac control added tomorrow fails to appear here, which is the point.
    """

    MAC_SIDEBAR_PANEL = "Apps/DuneMac/Sidebar/BotSidebarView.swift"

    ROWS = {
        "the rail": ('aside class="rail"', MAC_SIDEBAR, "SidebarBotList"),
        "a group heading": ('class="group-head"', MAC_SIDEBAR, "func groupCaption"),
        "the group's count": ('class="group-count"', MAC_SIDEBAR, "group.bots.count"),
        "a bot's face": ("face::markup(", "Sources/DuneUI/BotAvatarView.swift", "struct BotAvatarView"),
        "a bot's name": ('class="row-name"', MAC_SIDEBAR, "bot.displayName"),
        "its preview": ('class="row-preview"', MAC_SIDEBAR, "botPreviews"),
        "its stamp": ('class="row-time"', MAC_SIDEBAR, "RelativeTime.stamp"),
        "the selected row": ('"row is-selected"', MAC_SIDEBAR, "isSelected"),
        "the floor": ('class="railfoot"', MAC_SIDEBAR_PANEL, "private var bottomBar"),
        "settings on the floor": ('href="/app/settings"', MAC_SIDEBAR_PANEL, "SettingsLink"),
        "search on the floor": ('aria-label="Search (not built in the web app yet)"',
                                MAC_SIDEBAR_PANEL, '"magnifyingglass"'),
        "the panel toggle": ('aria-label="Collapse the bot list (not built in the web app yet)"',
                             MAC_SIDEBAR_PANEL, '"sidebar.left"'),
        "the header pill": ('div class="bot-pill"', "Apps/DuneMac/Conversation/ConversationHeader.swift",
                            "Geometry.chatHeaderPill"),
    }

    def test_every_element_the_mac_has_is_named_in_the_web_markup(self) -> None:
        for element, (needle, mac_file, mac_hint) in self.ROWS.items():
            self.assertTrue((ROOT / mac_file).is_file(), f"{mac_file} is missing")
            mac = read(ROOT / mac_file) if (ROOT / mac_file).is_file() else ""
            self.assertIn(mac_hint, mac, f"the Mac no longer draws {element} where this guard looks")
            self.assertIn(needle, MODULE, f"{element} is not named in the web markup")

    def test_the_sidebar_group_heading_spells_its_name_as_the_mac_does(self) -> None:
        self.assertIn('class="group-name"', NAV)
        self.assertIn("group.name.to_uppercase()", NAV, "the Mac upper-cases a category heading")
        self.assertIn(".group-head", CSS)
        self.assertIn("text-transform: uppercase", CSS)


class TheScriptKeepsUpWithTheMarkup(unittest.TestCase):
    def test_the_script_leaves_the_long_stamps_alone_and_draws_row_stamps(self) -> None:
        script = read(AUTH_ASSETS)
        self.assertIn('time[data-at]:not([data-rel])', script,
                      "the long-form rewriter must skip a roster row's clock reading")
        self.assertIn('querySelectorAll("time[data-rel]")', script)
        self.assertIn("Yesterday", script, "the row's stamp follows RelativeTime.stamp")
        self.assertIn("weekday:", script)

    def test_no_inline_script_or_style_is_added_to_the_page(self) -> None:
        for forbidden in ("<style", "style=", "onclick="):
            self.assertNotIn(forbidden, MODULE, f"the page's CSP refuses {forbidden}")
