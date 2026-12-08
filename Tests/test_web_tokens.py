"""One set of tokens, eight palettes: the web's stylesheet against the Swift sources.

`docs/WEB_PARITY.md` says the two clients must not carry two palettes, and that drift should fail a
test rather than need a screenshot review. The mechanism is `Tools/release/web_tokens.py`: it reads
`Sources/DuneUI/Theme.swift` for the eight palettes and `Sources/DuneUI/Tokens.swift` /
`Components.swift` for every radius, type size and shell dimension, prints the blocks the web page
carries, and validates the pasted copy.

This file is the guard over that arrangement, and it re-derives the values itself rather than
importing the emitter's answers where it can:

* **no colour outside the eight palettes** — every hex and every `rgba()` in `app.css` is a value one
  of the eight palettes names, at worst a white veil at a dark palette's own hairline alpha. There is
  no ninth palette, and no brand colour left in the chrome;
* **every shell token matches its Swift counterpart by name** — radius, type size and geometry are
  read out of `Tokens.swift`/`Components.swift` here, against an explicit name→symbol table, so a
  token renumbered in Swift fails here even if `web_tokens.py` were changed to agree with it;
* **Midnight is the default** — `ThemeCatalog.defaultID` is Midnight, and the block that carries it
  is the one `html` matches, so a page with no `data-theme` attribute is Midnight before a line of
  script runs;
* **a theme is a different page** — the roles the surfaces read are declared once per palette, and the
  rules that paint the shell, the transcript, the composer, the cards, the wizard and the sign-in
  frame read those roles and nothing else;
* **the emitter runs** — `web_tokens.py --check` is executed as it would be in CI, and its exit code
  is the contract; it is also shown to fail, because a guard that cannot fail is a comment.

`Tests/test_web_themes.py` is the companion guard: it checks every value of every palette against an
independent re-derivation of `ThemePalette.make`, and pins the list, its order and its names.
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
BRAND_JSON = ROOT / "docs" / "brand" / "tokens.json"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
THEME_SWIFT = ROOT / "Sources" / "DuneUI" / "Theme.swift"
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

ROOT_TEXT: str = ROOT_BLOCK.group(1)

DECLARED: dict[str, str] = {
    name: value.strip()
    for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", ROOT_TEXT)
}

#: The palette blocks, in file order: (theme id, its property table).
BLOCKS: list[tuple[str, dict[str, str]]] = [
    (match.group(1),
     {name: value.strip() for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", match.group(2))})
    for match in re.finditer(r'^(?:html, )?\[data-theme="([\w-]+)"\]\s*\{(.*?)\}', CSS, re.M | re.S)
]

#: Every palette's property table, by id.
BY_THEME: dict[str, dict[str, str]] = dict(BLOCKS)

#: The stylesheet's rules: everything but the blocks, which is where a literal would hide.
RULES = re.sub(r'^(?:html, )?\[data-theme="[^"]+"\]\s*\{.*?\}', "", CSS, flags=re.M | re.S)


def swift_numbers(name: str) -> dict[str, float]:
    return {key: float(value) for key, value in
            re.findall(r"public static (?:let|var) (\w+): CGFloat = ([0-9.]+)", read(ROOT / "Sources" / "DuneUI" / name))}


def catalogue() -> list[tuple[str, str]]:
    """`ThemeCatalog.all` as (symbol, id) pairs, in its order."""
    source = read(THEME_SWIFT)
    listed = re.search(r"all: \[ThemePalette\] = \[(.*?)\]", source, re.S)
    assert listed is not None, "Theme.swift has no ThemeCatalog.all"
    symbols = [symbol.strip() for symbol in listed.group(1).split(",") if symbol.strip()]
    ids = []
    for symbol in symbols:
        match = re.search(rf'public static let {symbol} = ThemePalette\.make\(\s*id: "([\w-]+)"', source)
        assert match is not None, f"{symbol} has no palette"
        ids.append((symbol, match.group(1)))
    return ids


def default_id() -> str:
    match = re.search(r"defaultID = \"([\w-]+)\"", read(THEME_SWIFT))
    assert match is not None, "Theme.swift has no ThemeCatalog.defaultID"
    return match.group(1)


def palette_colours() -> set[str]:
    """Every colour the eight palettes name, upper case: the only colours the page may use."""
    values: set[str] = set()
    for _, properties in BLOCKS:
        for value in properties.values():
            if value.startswith("#"):
                values.add(value.upper())
    return values


def hexes_in(text: str) -> list[str]:
    return [value.upper() for value in re.findall(r"#[0-9A-Fa-f]{3,8}", text)]


def rgbas_in(text: str) -> list[str]:
    return [f"#{int(r):02X}{int(g):02X}{int(b):02X}"
            for r, g, b in re.findall(r"rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})", text)]


#: CSS custom property → the Swift symbol it must equal. Declared here, not imported from the
#: emitter: the emitter printing a number and this file checking the same number is the contract, and
#: a symbol renamed in Swift has to be fixed in both places.
RADIUS = {
    "--radius-card": "radiusCard",
    "--radius-control": "radiusControl",
    "--radius-small": "radiusSmall",
    "--radius-bubble": "radiusBubble",
}

TYPE = {
    "--text-md": "textMD",
    "--text-lg": "textLG",
    "--text-xl": "textXL",
    "--text-roster-name": "rosterName",
    "--text-roster-meta": "rosterMeta",
    "--text-header": "chatHeaderTitle",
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
    "--measure": "conversationMeasure",
}


def px(name: str) -> float:
    value = DECLARED[name]
    assert value.endswith("px"), f"{name} is {value!r}, not a length"
    return float(value[:-2])


class ThePaletteIsTheCatalogue(unittest.TestCase):
    def test_there_are_eight_palettes_and_they_are_the_apps(self) -> None:
        self.assertEqual([theme for theme, _ in BLOCKS], [theme for _, theme in catalogue()],
                         "app.css's blocks are not ThemeCatalog.all, in its order")

    def test_no_colour_in_the_stylesheet_is_outside_the_palettes(self) -> None:
        """Not just the shell: no literal colour survives anywhere in app.css."""
        allowed = palette_colours()
        for value in hexes_in(CSS):
            self.assertIn(value, allowed, f"{value} in app.css is not a palette colour")
        for value in rgbas_in(CSS):
            self.assertIn(value, allowed, f"rgb({value}) in app.css is not a palette colour")

    def test_the_only_veil_is_a_dark_palettes_hairline(self) -> None:
        """A white `rgba()` is the hairline a dark palette has to draw; nothing else may be white."""
        alphas = set()
        for _, properties in BLOCKS:
            for name in ("--db-border", "--db-border-strong"):
                match = re.fullmatch(r"rgba\(255, 255, 255, ([\d.]+)\)", properties[name])
                if match:
                    alphas.add(match.group(1))
        for value in re.findall(r"rgba\(255, 255, 255, ([\d.]+)\)", CSS):
            self.assertIn(value, alphas, f"a white veil at {value} is not a palette hairline")

    def test_every_block_declares_the_same_complete_table(self) -> None:
        """A theme missing a role would silently keep the previous theme's colour for that surface."""
        first = dict(BLOCKS[0][1])
        for theme, properties in BLOCKS[1:]:
            self.assertEqual(set(properties), set(first), f"{theme}'s block is not the whole table")

    def test_no_token_smuggles_in_a_third_palette(self) -> None:
        """:root may hold no colour either: it is type, radius, geometry and motion."""
        self.assertFalse(hexes_in(ROOT_TEXT), ":root carries a colour")
        self.assertFalse(rgbas_in(ROOT_TEXT), ":root carries a colour")


class TheDefaultIsMidnight(unittest.TestCase):
    def test_the_swift_default_is_midnight(self) -> None:
        self.assertEqual(default_id(), "midnight")

    def test_a_page_with_no_attribute_wears_it(self) -> None:
        """The `html` selector carries the default, so the first paint needs no script and no cookie."""
        self.assertIn(f'html, [data-theme="{default_id()}"]', CSS)
        for theme, _ in BLOCKS[1:]:
            self.assertNotIn(f'html, [data-theme="{theme}"]', CSS,
                             f"{theme} is painted on `html`; only the default may be")

    def test_midnight_is_the_house_palette_not_graphite(self) -> None:
        midnight = BY_THEME["midnight"]
        graphite = BY_THEME["graphite"]
        self.assertEqual(midnight["--db-canvas"], "#0A0A0A")
        self.assertEqual(midnight["--db-accent"], "#4D9BFF")
        self.assertNotEqual(midnight["--db-canvas"], graphite["--db-canvas"])


class EverySurfaceReadsARole(unittest.TestCase):
    """Switching `data-theme` has to change what the reader is looking at, on every page."""

    SURFACES = {
        "the shell's frame": r"\.shell \{[^}]*background: var\(--db-frame\)",
        "the rail": r"\.rail \{[^}]*background: var\(--db-sidebar\)",
        "the page": r"body \{[^}]*background: var\(--db-canvas\)",
        "the main pane": r"\.main \{[^}]*background: var\(--db-canvas\)",
        "the top bar": r"\.topbar \{[^}]*background: var\(--db-canvas\)",
        "a bot pill": r"\.bot-pill \{[^}]*background: var\(--db-surface\)",
        "the answer's text": r"\.msg \.body \{[^}]*color: var\(--db-text-primary\)",
        "the owner's bubble": r"\.msg\.user \.bubble \{[^}]*background: var\(--db-accent-soft\)",
        "the composer": r"\.composer \{[^}]*background: var\(--db-canvas\)",
        "the composer card": r"\.composer-row \{[^}]*background: var\(--db-surface\)",
        "the composer's field": r"\.composer-row textarea \{[^}]*color: var\(--db-text-primary\)",
        "a card": r"\.card \{[^}]*background: var\(--db-surface\)",
        "a filled button": r"button, \.button \{[^}]*background: var\(--db-accent\)",
        "a block card": r"\.blk-card \{[^}]*background: var\(--db-surface\)",
        "the sign-in frame": r"\.login \{[^}]*background: var\(--db-canvas\)",
        "a block's field": r"\.blk-field input\[type=\"text\"\][^}]*var\(--db-surface\)",
    }

    def test_every_surface_is_painted_with_a_theme_role(self) -> None:
        for surface, rule in self.SURFACES.items():
            self.assertRegex(CSS, rule, f"{surface} is not painted with a theme role")

    def test_a_role_changes_between_palettes(self) -> None:
        """The roles the surfaces read are exactly the ones that differ per palette."""
        for role in ("--db-canvas", "--db-surface", "--db-accent", "--db-text-primary",
                     "--db-sidebar"):
            values = {properties[role] for _, properties in BLOCKS}
            self.assertEqual(len(values), len(BLOCKS), f"{role} repeats across palettes")
        # A derived role may coincide between two palettes (a mix of near-identical inputs); a
        # hairline that were the same everywhere would mean the border role was never themed.
        self.assertGreater(len({properties["--db-border-grouped"] for _, properties in BLOCKS}), 4)

    def test_semantic_tertiary_text_meets_aa_on_chat_surfaces(self) -> None:
        """Small semantic labels keep readable contrast; text-dim remains decoration only."""
        def luminance(value: str) -> float:
            channels = [int(value[index:index + 2], 16) / 255 for index in (1, 3, 5)]
            linear = [channel / 12.92 if channel <= 0.04045
                      else ((channel + 0.055) / 1.055) ** 2.4 for channel in channels]
            return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]

        def contrast(foreground: str, background: str) -> float:
            first, second = luminance(foreground), luminance(background)
            return (max(first, second) + 0.05) / (min(first, second) + 0.05)

        for theme, roles in BLOCKS:
            for background in ("--db-canvas", "--db-surface", "--db-surface-raised"):
                ratio = contrast(roles["--db-text-tertiary"], roles[background])
                self.assertGreaterEqual(ratio, 4.5,
                                        f"{theme} tertiary text is {ratio:.2f}:1 on {background}")

    def test_no_rule_keeps_a_brand_colour(self) -> None:
        """The brand's sand and ember are the artwork's; the page's chrome is a palette's."""
        for brand in ("#E07A3F", "#E3B77F", "#F5EFE6", "#0B1020", "#8C7A63", "#C98B52"):
            self.assertNotIn(brand, CSS, f"{brand} is a brand colour, and the chrome is themed")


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

    def test_every_declared_property_is_read_and_every_read_is_declared(self) -> None:
        """A `var(--x)` with no declaration is dropped by the browser, silently and surface by surface."""
        declared = set(DECLARED)
        for _, properties in BLOCKS:
            declared.update(properties)
        read_ = set(re.findall(r"var\((--[\w-]+)", CSS))
        self.assertEqual(sorted(declared - read_), [], "declared and never read")
        self.assertEqual(sorted(read_ - declared), [], "read and never declared")


class TheEmitterAgrees(unittest.TestCase):
    def test_the_emitters_own_check_passes(self) -> None:
        problems = web_tokens_module().check()
        self.assertEqual(problems, [], "\n".join(problems))

    def test_the_cli_runs_and_is_quiet_when_clean(self) -> None:
        finished = subprocess.run([sys.executable, str(WEB_TOKENS), "--check"],
                                  capture_output=True, text=True, cwd=ROOT)
        self.assertEqual(finished.returncode, 0, finished.stderr)
        self.assertIn("agree with the Swift tokens", finished.stdout)

    def test_the_cli_prints_every_block(self) -> None:
        """`emit` is what a person pastes: all eight palettes and the root, nothing partial."""
        printed = subprocess.run([sys.executable, str(WEB_TOKENS)],
                                 capture_output=True, text=True, cwd=ROOT)
        self.assertEqual(printed.returncode, 0, printed.stderr)
        for theme, _ in BLOCKS:
            self.assertIn(f'[data-theme="{theme}"]', printed.stdout)
        self.assertIn(":root {", printed.stdout)

    def test_the_cli_fails_on_a_drifted_root_token(self) -> None:
        """The check has to be able to fail: a guard that cannot fail is a comment."""
        module = web_tokens_module()
        broken = re.sub(r"--radius-bubble:\s+20px;", "--radius-bubble: 22px;", CSS, count=1)
        self.assertNotEqual(broken, CSS, "the fixture did not change a token")
        problems = module.check(broken)
        self.assertTrue(any("--radius-bubble" in problem for problem in problems), problems)

    def test_the_cli_fails_on_a_drifted_palette(self) -> None:
        """A theme value is as checked as a radius: one changed hex is a red test."""
        module = web_tokens_module()
        broken = re.sub(r"--db-accent:\s+#4D9BFF;", "--db-accent:             #5AA6FF;",
                        CSS, count=1)
        self.assertNotEqual(broken, CSS, "the fixture did not change a palette")
        problems = module.check(broken)
        self.assertTrue(any("--db-accent" in problem for problem in problems), problems)

    def test_the_cli_fails_on_a_missing_palette(self) -> None:
        module = web_tokens_module()
        broken = re.sub(r'\[data-theme="nord"\] \{[^}]*\}', "", CSS, flags=re.S)
        self.assertNotEqual(broken, CSS, "the fixture did not remove a palette")
        problems = module.check(broken)
        self.assertTrue(any("nord" in problem for problem in problems), problems)

    def test_the_cli_fails_on_a_read_that_nothing_declares(self) -> None:
        """The bug this guard was extended for: `var(--db-line)` survived with no declaration."""
        module = web_tokens_module()
        broken = CSS.replace("background: var(--db-surface);", "background: var(--db-line);", 1)
        self.assertNotEqual(broken, CSS, "the fixture did not change a read")
        problems = module.check(broken)
        self.assertTrue(any("--db-line" in problem for problem in problems), problems)


class TheShellHasNoStrayNumbers(unittest.TestCase):
    """A shell dimension that is not a token is a dimension the two clients can disagree about."""

    def test_the_shell_measures_with_tokens(self) -> None:
        """No length over one line's worth of type may be a bare number.

        The small steps (2 for a hairline, 6 between a face and its text when the Mac's own stack
        says so) are allowed as they are; a 316, a 44 or a 56 in the shell must be a token, because
        those are the numbers the two clients visibly disagree about when they drift.
        """
        shell = RULES[RULES.index("/* ---- shell"):RULES.index("/* ---- pages")]
        tokens = {float(value[:-2]) for value in DECLARED.values() if value.endswith("px")}
        for px_value in re.findall(r"(?<![\w-])(\d+(?:\.\d+)?)px", shell):
            number = float(px_value)
            self.assertTrue(number <= 12 or number in tokens or number == 999,
                            f"{px_value}px in the shell is neither a token nor a small step")


if __name__ == "__main__":
    unittest.main()
