"""One set of tokens: the web's stylesheet against the Swift tokens and the brand files.

`docs/WEB_PARITY.md` Phase 1 says the two clients must not carry two palettes, and that drift should
fail a test rather than need a screenshot review. The mechanism is `Tools/release/web_tokens.py`: it
reads the brand's own colour files and `Sources/DuneUI/Tokens.swift`, prints the `:root` block the web
page carries, and validates the pasted copy.

This file is the guard over that arrangement, and it re-derives the values itself rather than
importing the emitter's answers where it can:

* **the palette is the brand's** — every colour in `app.css` is a hex from `docs/brand/tokens.css`, a
  stop of the ramps `docs/brand/icon.svg` paints with, or one of those at an alpha. The exact values
  the brand page names are asserted one by one, so a "nice" new orange fails here;
* **every shell token matches its Swift counterpart by name** — radius, type size and geometry are
  read out of `Tokens.swift`/`Components.swift` here, against an explicit name→symbol table, so a
  token renumbered in Swift fails here even if `web_tokens.py` were changed to agree with it;
* **the shell uses tokens and not literals** — between the shell section and the block cards there is
  no colour literal at all, only `var(--…)`;
* **the emitter runs** — `web_tokens.py --check` is executed as it would be in CI, and its exit code
  is the contract.
"""

from __future__ import annotations

import importlib.util
import pathlib
import re
import subprocess
import sys
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"
BRAND_CSS = ROOT / "docs" / "brand" / "tokens.css"
BRAND_JSON = ROOT / "docs" / "brand" / "tokens.json"
BRAND_ICON = ROOT / "docs" / "brand" / "icon.svg"
BRAND_MD = ROOT / "docs" / "BRAND.md"
BRAND_GUIDE = ROOT / "docs" / "brand" / "brand.md"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
COMPONENTS_SWIFT = ROOT / "Sources" / "DuneUI" / "Components.swift"
WEB_TOKENS = ROOT / "Tools" / "release" / "web_tokens.py"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def web_tokens_module():
    spec = importlib.util.spec_from_file_location("web_tokens", WEB_TOKENS)
    assert spec is not None and spec.loader is not None, "Tools/release/web_tokens.py cannot be loaded"
    module = importlib.util.module_from_spec(spec)
    # A dataclass looks itself up in `sys.modules` while it is being built, so the module has to be
    # registered before it runs — `module_from_spec` alone is enough only for plain modules.
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


CSS = read(APP_CSS)
ROOT_BLOCK = re.search(r":root\s*\{(.*?)\}", CSS, re.S)
assert ROOT_BLOCK is not None, "app.css has no :root block"

DECLARED: dict[str, str] = {
    name: value.strip()
    for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", ROOT_BLOCK.group(1))
}

#: Everything after the tokens: the rules themselves.
BODY = CSS[ROOT_BLOCK.end():]

#: The shell's own stretches of the stylesheet: the rail with its roster and its floor (Phase 2), and
#: the conversation's header pill. Everything between them — `.page`, `.card`, the composer, the
#: block cards — is a page's furniture and Phases 3–4's business, so it is not measured here.
SHELL = "".join((
    CSS[CSS.index("/* ---- shell"):CSS.index("/* ---- pages")],
    CSS[CSS.index("/* ---- conversation"):CSS.index(".chat-body {")],
))


def brand_tokens() -> dict[str, str]:
    return {name: value.upper() for name, value in
            re.findall(r"--db-([A-Za-z]+):\s*(#[0-9A-Fa-f]{6})", read(BRAND_CSS))}


def ramps() -> dict[str, list[str]]:
    svg = read(BRAND_ICON)
    found: dict[str, list[str]] = {}
    for match in re.finditer(r'<(?:linear|radial)Gradient id="([^"]+)"[^>]*>(.*?)</(?:linear|radial)Gradient>',
                             svg, re.S):
        stops = re.findall(r'stop-color="(#[0-9A-Fa-f]{6})"', match.group(2))
        if stops:
            found[match.group(1)] = [stop.upper() for stop in stops]
    return found


def palette() -> set[str]:
    """Every colour the brand owns: the token table's twelve, plus the icon's three ramps."""
    values = set(brand_tokens().values())
    for ramp in ramps().values():
        values.update(ramp)
    return values


def hexes_in(text: str) -> list[str]:
    return [value.upper() for value in re.findall(r"#[0-9A-Fa-f]{3,8}", text)]


def rgbas_in(text: str) -> list[str]:
    return [f"#{int(r):02X}{int(g):02X}{int(b):02X}"
            for r, g, b in re.findall(r"rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})", text)]


def swift_numbers(name: str) -> dict[str, float]:
    return {key: float(value) for key, value in
            re.findall(r"public static (?:let|var) (\w+): CGFloat = ([0-9.]+)", read(ROOT / "Sources" / "DuneUI" / name))}


#: CSS custom property → the Swift symbol it must equal. Declared here, not imported from the
#: emitter: the emitter printing a number and this file checking the same number is the contract, and
#: a symbol renamed in Swift has to be fixed in both places.
RADIUS = {
    "--radius-card": "radiusCard",
    "--radius-control": "radiusControl",
    "--radius-small": "radiusSmall",
    "--radius-bubble": "radiusBubble",
    "--radius-composer": "radiusComposer",
    "--radius-picker": "radiusPicker",
}

TYPE = {
    "--text-md": "textMD",
    "--text-lg": "textLG",
    "--text-xl": "textXL",
    "--text-roster-name": "rosterName",
    "--text-roster-meta": "rosterMeta",
    "--text-header": "chatHeaderTitle",
    "--text-chat-body": "chatBodyMacOS",
    "--line-body": "chatLineMacOS",
}

GEOMETRY = {
    "--sidebar-w": "sidebarDefault",
    "--sidebar-inset": "sidebarInset",
    "--roster-row": "rosterRow",
    "--roster-avatar": "rosterAvatar",
    "--roster-avatar-compact": "rosterAvatarCompact",
    "--roster-gap": "rosterRowGap",
    "--roster-pad": "rosterRowPadding",
    "--roster-spacing": "rosterRowSpacing",
    "--header-h": "chatHeader",
    "--header-pill": "chatHeaderPill",
    "--header-avatar": "chatHeaderAvatar",
    "--reading-inset": "readingInset",
    "--composer-inset": "composerInset",
    "--composer-h": "composerHeight",
    "--composer-button": "composerButton",
    "--composer-text-max": "composerTextMaxHeight",
    "--measure": "conversationMeasure",
}


def px(name: str) -> float:
    value = DECLARED[name]
    assert value.endswith("px"), f"{name} is {value!r}, not a length"
    return float(value[:-2])


class ThePaletteIsTheBrands(unittest.TestCase):
    def test_every_colour_in_the_stylesheet_is_a_brand_colour(self) -> None:
        allowed = palette()
        for value in hexes_in(CSS):
            self.assertIn(value, allowed, f"{value} in app.css is not a brand colour")
        for value in rgbas_in(CSS):
            self.assertIn(value, allowed, f"rgb({value}) in app.css is not a brand colour at an alpha")

    def test_the_brand_page_names_these_exact_values(self) -> None:
        """The palette the owner names, one value at a time — a new orange fails here."""
        text = read(BRAND_GUIDE)
        for value in ("#0B1020", "#101528", "#080B14",
                      "#F2D9AE", "#E3B77F", "#C98B52",
                      "#E07A3F", "#FFE3B8", "#F0B06A"):
            self.assertIn(value, CSS, f"{value} is not in the web stylesheet")
        self.assertIn("#0B1020", text.upper())
        self.assertIn("#E07A3F", text.upper())

    def test_the_two_brand_files_agree_with_the_stylesheet(self) -> None:
        brand = brand_tokens()
        for name, value in brand.items():
            self.assertIn(value, CSS, f"brand --db-{name} ({value}) never reaches the page")
        stops = ramps()
        for name in ("sky", "sand", "sun"):
            for stop in stops[name]:
                self.assertIn(stop, CSS, f"the icon's `{name}` ramp stop {stop} is not a web colour")

    def test_no_token_smuggles_in_a_third_palette(self) -> None:
        """:root itself may hold no colour that is not a palette colour at some alpha."""
        allowed = palette()
        for name, value in DECLARED.items():
            for found in hexes_in(value) + rgbas_in(value):
                self.assertIn(found, allowed, f"{name}: {value} is outside the palette")

    def test_nothing_in_the_shell_names_a_colour_directly(self) -> None:
        self.assertFalse(hexes_in(SHELL), "the shell must use var(--db-…), not a hex")
        self.assertFalse(rgbas_in(SHELL), "the shell must use var(--…), not an rgba literal")
        for value in re.findall(r"rgba?\([^)]*\)", SHELL):
            self.fail(f"the shell carries a literal colour: {value}")


class EveryTokenMatchesItsSwiftCounterpart(unittest.TestCase):
    def test_radius(self) -> None:
        swift = swift_numbers("Tokens.swift")
        for name, symbol in RADIUS.items():
            self.assertIn(symbol, swift, f"Tokens.swift no longer has {symbol}")
            self.assertEqual(px(name), swift[symbol], f"{name} is not Tokens.{symbol}")

    def test_type(self) -> None:
        swift = swift_numbers("Tokens.swift")
        for name, symbol in TYPE.items():
            self.assertIn(symbol, swift, f"Tokens.swift no longer has {symbol}")
            self.assertEqual(px(name), swift[symbol], f"{name} is not Tokens.{symbol}")

    def test_the_group_heading_is_the_macs_caption(self) -> None:
        caption = swift_numbers("Components.swift")["caption"]
        self.assertEqual(px("--text-caption"), caption, "--text-caption is not TypeScale.caption")
        self.assertEqual(caption, 10.0, "TypeScale.caption is the size the Mac draws headings at")

    def test_geometry(self) -> None:
        swift = swift_numbers("Tokens.swift")
        for name, symbol in GEOMETRY.items():
            self.assertIn(symbol, swift, f"Tokens.swift no longer has Geometry.{symbol}")
            self.assertEqual(px(name), swift[symbol], f"{name} is not Geometry.{symbol}")

    def test_motion_is_the_brands_one_ease(self) -> None:
        motion = __import__("json").loads(read(BRAND_JSON))["motion"]
        self.assertEqual(DECLARED["--ease"], motion["ease"])
        self.assertEqual(DECLARED["--motion"], f"{motion['duration']:g}s")

    def test_the_sidebar_is_the_width_the_mac_draws(self) -> None:
        self.assertEqual(DECLARED["--rail"], "var(--sidebar-w)")
        self.assertEqual(px("--sidebar-w"), 316.0, "BOTS_SIDEBAR_DEFAULT_WIDTH")


class TheEmitterAgrees(unittest.TestCase):
    def test_the_emitters_own_check_passes(self) -> None:
        problems = web_tokens_module().check()
        self.assertEqual(problems, [], "\n".join(problems))

    def test_the_cli_runs_and_is_quiet_when_clean(self) -> None:
        finished = subprocess.run([sys.executable, str(WEB_TOKENS), "--check"],
                                  capture_output=True, text=True, cwd=ROOT)
        self.assertEqual(finished.returncode, 0, finished.stderr)
        self.assertIn("agree with the Swift tokens", finished.stdout)

    def test_the_cli_fails_on_a_drifted_copy(self) -> None:
        """The check has to be able to fail: a guard that cannot fail is a comment."""
        module = web_tokens_module()
        broken = re.sub(r"--db-ember:\s+#E07A3F;", "--db-ember:              #F97316;", CSS, count=1)
        self.assertNotEqual(broken, CSS, "the fixture did not change a token")
        problems = module.check(broken)
        self.assertTrue(any("--db-ember" in problem for problem in problems), problems)


class TheShellHasNoStrayNumbers(unittest.TestCase):
    """A shell dimension that is not a token is a dimension the two clients can disagree about."""

    def test_the_shell_measures_with_tokens(self) -> None:
        """No length over one line's worth of type may be a bare number.

        The small steps (2 for a hairline, 6 between a face and its text when the Mac's own stack
        says so) are allowed as they are; a 316, a 44 or a 56 in the shell must be a token, because
        those are the numbers the two clients visibly disagree about when they drift.
        """
        tokens = {float(value[:-2]) for value in DECLARED.values() if value.endswith("px")}
        for px_value in re.findall(r"(?<![\w-])(\d+(?:\.\d+)?)px", SHELL):
            number = float(px_value)
            self.assertTrue(number <= 12 or number in tokens or number == 999,
                            f"{px_value}px in the shell is neither a token nor a small step")
