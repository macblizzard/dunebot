"""The web app's own guards, checked without a browser.

`duned/src/web/tests.rs` drives the routes; this file reads the sources. The two overlap by design:
a value that only one of them knows about is a value nobody moved on purpose.

What is asserted here, and why each one has a specific failure behind it:

* **The token table.** The web app's whole claim to being the same product is that the numbers in
  `duned/assets/web/app.css` are the desktop's. Each is checked against the number the Swift side
  declares, so a change on one side fails until the other moves.
* **The contrast bar.** Secondary text at 5.3:1 on both surfaces it is drawn on. Computed from the
  hexes the stylesheet ships, not from a comment.
* **The shape of the shell.** Two panes, a roster row with the four facts, a composer with four
  affordances, six transcript row kinds. A markup change that quietly drops one fails here.
* **One stylesheet, one script, no inline script, no other origin.** The CSP allows exactly this.
* **The parity table's completeness.** Every row of `docs/WEB-APP.md` carries yes / substitute /
  impossible, so a capability cannot be left unstated.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CSS = ROOT / "duned" / "assets" / "web" / "app.css"
WEB = ROOT / "duned" / "src" / "web" / "mod.rs"
ASSETS = ROOT / "duned" / "src" / "web" / "assets.rs"
DOC = ROOT / "docs" / "WEB-APP.md"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
BRAND_CSS = ROOT / "docs" / "brand" / "tokens.css"


def read(path: Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def css() -> str:
    return read(CSS)


def web() -> str:
    return read(WEB)


def script() -> str:
    """The client script, out of the Rust string it is embedded in."""
    text = read(ASSETS)
    start = text.find('pub const JS: &str = r#"')
    assert start != -1, "assets.rs no longer embeds the script as a raw string"
    body = text[start + len('pub const JS: &str = r#"') :]
    end = body.find('"#;')
    assert end != -1, "the script's raw string is not closed"
    return body[:end]


def declared(token: str, text: str | None = None) -> str:
    """A custom property's value, following a `var(--other)` alias."""
    text = text if text is not None else css()
    match = re.search(rf"--{re.escape(token)}\s*:\s*([^;]+);", text)
    assert match, f"`--{token}` is not declared"
    value = match.group(1).strip()
    alias = re.fullmatch(r"var\(--([\w-]+)\)", value)
    if alias:
        return declared(alias.group(1), text)
    return value


def luminance(hex_value: str) -> float:
    value = hex_value.lstrip("#")
    assert len(value) == 6, f"{hex_value!r} is not a six-digit hex"
    channels = []
    for i in (0, 2, 4):
        c = int(value[i : i + 2], 16) / 255
        channels.append(c / 12.92 if c <= 0.03928 else ((c + 0.055) / 1.055) ** 2.4)
    r, g, b = channels
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def contrast(a: str, b: str) -> float:
    la, lb = luminance(a), luminance(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)


class TheTokensAreTheDesktopsOwn(unittest.TestCase):
    def test_the_palette_is_the_brand_table(self) -> None:
        brand = read(BRAND_CSS)
        for token in ("night", "dusk", "surface", "sand", "sandLight", "sandDeep",
                      "ember", "emberHot", "emberDeep", "cream", "mute", "blocked"):
            name = f"db-{token}"
            self.assertEqual(
                declared(name, brand),
                declared(name),
                f"--{name} has drifted from docs/brand/tokens.css",
            )

    def test_the_radii_are_tokens_swift(self) -> None:
        swift = read(TOKENS_SWIFT)
        pairs = {
            "r-grouped": "radiusGrouped",
            "r-card": "radiusCard",
            "r-control": "radiusControl",
            "r-small": "radiusSmall",
            "r-bubble": "radiusBubble",
            "r-composer": "radiusComposer",
            "r-picker": "radiusPicker",
        }
        for web_token, swift_name in pairs.items():
            match = re.search(rf"static let {swift_name}: CGFloat = (\d+)", swift)
            assert match, f"Tokens.swift no longer declares {swift_name}"
            self.assertEqual(
                declared(web_token),
                f"{match.group(1)}px",
                f"--{web_token} must be Tokens.{swift_name}",
            )

    def test_the_type_scale_is_tokens_swift(self) -> None:
        swift = read(TOKENS_SWIFT)
        pairs = {
            "t-sm": "textSM",
            "t-md": "textMD",
            "t-lg": "textLG",
            "t-xl": "textXL",
            "t-chat": "chatBodyMacOS",
            "t-chatline": "chatLineMacOS",
            "t-roster": "rosterName",
            "t-meta": "rosterMeta",
            "t-header": "chatHeaderTitle",
        }
        for web_token, swift_name in pairs.items():
            match = re.search(rf"static let {swift_name}: CGFloat = (\d+)", swift)
            assert match, f"Tokens.swift no longer declares {swift_name}"
            self.assertEqual(
                declared(web_token),
                f"{match.group(1)}px",
                f"--{web_token} must be Tokens.{swift_name}",
            )

    def test_the_geometry_is_tokens_swift(self) -> None:
        swift = read(TOKENS_SWIFT)
        pairs = {
            "sidebar": "sidebarDefault",
            "sidebar-min": "sidebarMin",
            "roster-row": "rosterRow",
            "roster-avatar": "rosterAvatar",
            "search-h": "sidebarSearchHeight",
            "head": "chatHeader",
            "head-pill": "chatHeaderPill",
            "measure": "conversationMeasure",
            "inset": "readingInset",
            "composer-h": "composerHeight",
            "ctl": "composerButton",
            "bubble-max": "bubbleMaxWidth",
        }
        for web_token, swift_name in pairs.items():
            match = re.search(rf"static let {swift_name}: CGFloat = (\d+)", swift)
            assert match, f"Tokens.swift no longer declares {swift_name}"
            self.assertEqual(
                declared(web_token),
                f"{match.group(1)}px",
                f"--{web_token} must be Tokens.{swift_name}",
            )

    def test_the_motion_is_the_brands_one_ease(self) -> None:
        brand = read(ROOT / "docs" / "brand" / "brand.md")
        assert "cubic-bezier(0.22, 0.61, 0.36, 1)" in brand, "the brand guide lost its ease"
        assert declared("ease") == "cubic-bezier(0.22, 0.61, 0.36, 1)"
        # 0.18 s in the guide; the header's hover is the Mac's 0.14 s.
        self.assertEqual(declared("dur"), "180ms")
        self.assertEqual(declared("quick"), "140ms")


class SecondaryTextStaysLegible(unittest.TestCase):
    def test_the_scan_in_passing_tier_clears_the_bar(self) -> None:
        soft = declared("db-soft")
        for background in ("db-night", "db-surface"):
            ratio = contrast(soft, declared(background))
            self.assertGreaterEqual(
                round(ratio, 2), 5.3, f"--db-soft on --{background} is {ratio:.2f}:1"
            )

    def test_the_caption_tier_clears_the_bar(self) -> None:
        muted = declared("text-muted")
        for background in ("db-night", "db-surface"):
            ratio = contrast(muted, declared(background))
            self.assertGreaterEqual(
                round(ratio, 2), 5.3, f"--text-muted on --{background} is {ratio:.2f}:1"
            )

    def test_the_body_and_the_accent_keep_their_ratios(self) -> None:
        night = declared("db-night")
        self.assertGreaterEqual(contrast(declared("text-primary"), night), 16.0)
        self.assertGreaterEqual(contrast(declared("db-sand"), night), 9.8)
        self.assertGreaterEqual(contrast(declared("db-ember"), night), 6.3)
        # sandDeep is the canvas-only quiet mark; 5.32:1 on night is the number the repo pins.
        self.assertGreaterEqual(contrast(declared("db-quiet"), night), 5.3)

    def test_no_rule_puts_the_brand_mute_on_text(self) -> None:
        # `mute` measures 4.58:1 on night, under the bar. It may be a palette value; it may not be
        # a text colour.
        for rule in re.finditer(r"\{([^{}]*)\}", css()):
            body = rule.group(1)
            if re.search(r"(^|;)\s*color\s*:", body):
                self.assertNotIn("var(--db-mute)", body, "mute is not a text colour")
                self.assertNotIn("--db-mute", body)


class TheShellIsTwoPanes(unittest.TestCase):
    def test_both_panes_and_the_narrow_collapse_exist(self) -> None:
        text = web()
        for needle in (
            'class="shell"',
            'class="sidebar"',
            'class="main"',
            'class="roster"',
            'class="sidefoot"',
            'class="chathead"',
            'class="chatback"',
            'class="transcript"',
            'class="composer-row"',
        ):
            self.assertIn(needle, text, f"the shell lost {needle}")
        self.assertIn('data-pane=(if active.is_some() { "chat" } else { "roster" })', text)

    def test_the_roster_row_carries_four_facts(self) -> None:
        text = web()
        for needle in (
            'class="facewrap"',
            'class="rowname"',
            'class="rowpreview"',
            'class="rowtime"',
            'class="dot unread"',
            'class="sect"',
        ):
            self.assertIn(needle, text, f"the roster row lost {needle}")
        # The face is a shape and two eyes, drawn on the server.
        self.assertIn("DUNE_SHAPES", text)
        self.assertIn("DUNE_TINTS", text)

    def test_the_composer_has_the_four_affordances(self) -> None:
        text = web()
        for needle in (
            'class="composerbtn attach"',
            'name="text"',
            'class="composerbtn voice"',
            'class="send"',
        ):
            self.assertIn(needle, text, f"the composer lost {needle}")
        # Attach is a link, so it works with no script; the audio control is drawn and disabled.
        self.assertIn('href={ "/app/bots/" (bot) "/attachments" }', text)
        self.assertIn("Dictation needs a paired device", text)

    def test_the_transcript_has_the_six_row_kinds(self) -> None:
        text = web()
        # The five that are named outright; an assistant reply is the fall-through branch, so it
        # carries no literal and is proved by the route tests instead.
        for role in ('"user"', '"reasoning"', '"tool"', '"system"', '"error"'):
            self.assertTrue(role in text, f"the transcript no longer names {role}")
        for needle in ('class="reasoning"', '"tool "', 'class="sysline"', 'class="failure"'):
            self.assertTrue(needle in text, f"the transcript lost {needle}")

    def test_the_transcript_is_the_only_scroller(self) -> None:
        styles = css()
        self.assertIn("overflow: hidden", styles.split("body {")[1].split("}")[0])
        transcript = styles.split(".transcript {")[1].split("}")[0]
        self.assertIn("overflow-y: auto", transcript)


class NothingLoadsFromAnotherHost(unittest.TestCase):
    def test_one_stylesheet_one_script_and_no_inline_script(self) -> None:
        text = web()
        self.assertEqual(
            text.count('link rel="stylesheet"'),
            2,  # the shell and the plain page; both the one file
            "every page must link exactly one stylesheet",
        )
        self.assertIn("/app/assets/app.css?v=", text)
        self.assertNotIn("<script>", text, "no page may carry an inline script")
        self.assertEqual(
            len(re.findall(r"script src=\{ \"/app/assets/app\.js", text)),
            2,
            "the one script is the served file",
        )

    def test_no_asset_reaches_another_origin(self) -> None:
        for name, body in (("app.css", css()), ("app.js", script())):
            for needle in ("http://", "https://", "@import", "url(http", "//fonts."):
                self.assertNotIn(needle, body, f"{name} names another host via {needle!r}")
            self.assertNotIn("fonts.googleapis", body)

    def test_the_csp_is_the_same_promise(self) -> None:
        text = web()
        self.assertIn("script-src 'self'", text)
        self.assertIn("frame-ancestors 'none'", text)


class TheScriptOnlyAddsToThePage(unittest.TestCase):
    def test_the_keyboard_pairs_are_the_desktops(self) -> None:
        js = script()
        self.assertIn('event.key === "Enter" && !event.shiftKey', js, "Enter sends")
        self.assertIn("event.isComposing", js, "an IME composition is not a send")
        self.assertIn('event.key === "Escape"', js, "Escape stops the turn")
        self.assertIn('event.key === "/"', js, "slash focuses search")
        self.assertIn("requestSubmit", js, "the script submits the real form, not its own request")
        self.assertIn("metaKey || event.ctrlKey", js, "the Mac's ⌘↩ chord")

    def test_the_stream_draws_tools_and_reasoning(self) -> None:
        js = script()
        self.assertIn("agent_message_chunk", js)
        self.assertIn("agent_thought_chunk", js)
        self.assertIn("tool_call", js)
        self.assertIn("toolCard", js)
        self.assertIn("reasoningRow", js)
        self.assertIn("EventSource", js)

    def test_the_unread_refresh_is_a_focus_not_a_push(self) -> None:
        js = script()
        self.assertIn("visibilitychange", js)
        self.assertIn("/app/unread", js)
        self.assertNotIn("serviceWorker", js, "there is no worker and no push subscription")


class TheParityTableHasNoBlankRows(unittest.TestCase):
    """`docs/WEB-APP.md` states, per capability, yes / substitute / impossible."""

    STATUSES = ("yes", "substitute", "impossible")

    def table(self) -> list[list[str]]:
        text = read(DOC)
        start = text.find("| capability | status | what the web app does |")
        assert start != -1, "the capability parity table is gone"
        rows: list[list[str]] = []
        for line in text[start:].splitlines()[1:]:
            if not line.startswith("|"):
                break
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if all(set(c) <= {"-", ":"} and c for c in cells):
                continue
            rows.append(cells)
        return rows

    def test_every_row_has_a_status(self) -> None:
        rows = self.table()
        self.assertGreaterEqual(len(rows), 25, "the parity table lost rows")
        for cells in rows:
            self.assertEqual(len(cells), 3, f"a row is not three cells: {cells}")
            self.assertIn(cells[1], self.STATUSES, f"{cells[0]!r} has no status: {cells[1]!r}")
            self.assertTrue(cells[2], f"{cells[0]!r} says nothing about what shipped")

    def test_the_named_capabilities_have_rows(self) -> None:
        names = " ".join(cells[0] for cells in self.table())
        for capability in (
            "bot rows",
            "tool cards",
            "reasoning",
            "approvals",
            "attachments",
            "create / edit / delete",
            "providers",
            "title",
            "reset",
            "archive",
            "compress context",
            "cancel",
            "steering",
            "settings",
            "unread",
            "search",
            "keyboard",
            "push",
            "voice",
            "local computer",
            "Live Activities",
        ):
            self.assertIn(capability, names, f"the parity table has no row for {capability}")

    def test_the_impossible_rows_name_a_substitute(self) -> None:
        for cells in self.table():
            if cells[1] == "impossible":
                self.assertGreater(
                    len(cells[2].split()), 6, f"{cells[0]!r} must say what a person sees instead"
                )


class TheRuleIsStated(unittest.TestCase):
    def test_a_desktop_component_ships_with_its_web_equivalent(self) -> None:
        text = read(DOC)
        self.assertIn("## The web app mirrors the desktop layout by construction", text)
        self.assertIn(
            "a new desktop component ships with its web equivalent, in the same change",
            text.lower(),
        )
        for pointer in ("Tokens.swift", "docs/brand/tokens.css", "app.css"):
            self.assertIn(pointer, text, f"the doc must say where the shared values live ({pointer})")


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
