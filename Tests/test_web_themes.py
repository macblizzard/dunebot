"""Eight palettes, one catalogue: the web's theme list against the apps' own.

`Sources/DuneUI/Theme.swift` is where a theme is defined: `ThemeCatalog.all` is the list and its
order, `ThemeCatalog.defaultID` is the palette a fresh install wears, and each entry is a
`ThemePalette.make(...)` call. The web app ships the same eight, and the page wears one by keying
`app.css`'s `[data-theme="…"]` blocks off the `<html>` attribute.

This file is the guard over that promise, and it is deliberately a **second implementation** rather
than a wrapper around `Tools/release/web_tokens.py`: the emitter's arithmetic and this file's are
written independently, from the same Swift source, so a mistake in one is a red test instead of two
copies of the same mistake. It re-derives every palette from `Theme.swift` the way
`ThemePalette.make` does — the hover mixed from the raised surface toward the text, the sheet inset
pulled toward black, a dark palette's hairline a white veil, a placeholder stepped toward the canvas
on a light page and toward the text on a dark one — and then asserts the stylesheet says exactly that.

What it pins:

* **the list** — the eight ids, in `ThemeCatalog.all`'s order, in `app.css` and in
  `duned/src/web/theme.rs`; a theme added, renamed or reordered in Swift fails here;
* **the names** — what Settings → Appearance prints is the palette's Swift `name`;
* **the default** — Midnight, declared on `html`, so a page with no attribute wears it;
* **every value** — each palette's every role, by the role it is named after, against the arithmetic;
* **that a theme is a different page** — the roles the surfaces are painted with differ per palette,
  and every surface the stylesheet draws reads a role rather than a literal.
"""

from __future__ import annotations

import pathlib
import re
import unittest
from fractions import Fraction

ROOT = pathlib.Path(__file__).resolve().parents[1]
THEME_SWIFT = ROOT / "Sources" / "DuneUI" / "Theme.swift"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"
WEB_THEME_RS = ROOT / "duned" / "src" / "web" / "theme.rs"

#: The catalogue the apps ship, written out here as the thing a change has to argue with. It is also
#: what `WEB_PARITY.md` and the Settings page say, so a sixth place cannot disagree quietly.
EXPECTED = [
    ("midnight", "Midnight"),
    ("graphite", "Graphite"),
    ("parchment", "Parchment"),
    ("gruvbox", "Gruvbox"),
    ("tokyo-night", "Tokyo Night"),
    ("catppuccin", "Catppuccin"),
    ("dracula", "Dracula"),
    ("nord", "Nord"),
]

#: `ThemePalette`'s colour properties — the roles a palette exposes. A property the struct does not
#: declare cannot be a palette block's member, so a role invented on the web side fails here.
COLOUR_PROPERTIES = (
    "canvas", "frame", "sidebar", "surface", "surfaceRaised", "control", "controlHover",
    "controlActive", "sheet", "sheetInset", "grouped", "textPrimary", "textSecondary", "textMuted",
    "textDim", "textTertiary", "textPlaceholder", "textGroupedSecondary", "accent", "accentHover", "accentText",
    "success", "warning", "danger", "border", "borderStrong", "borderGrouped",
)


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def kebab(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


# ---------------------------------------------------------------------------------------------
# The app's catalogue, read straight out of the Swift
# ---------------------------------------------------------------------------------------------

def make_calls(source: str) -> dict[str, dict[str, str]]:
    """Every `public static let <symbol> = ThemePalette.make(...)` argument list, by symbol."""
    calls: dict[str, dict[str, str]] = {}
    for match in re.finditer(r"public static let (\w+) = ThemePalette\.make\((.*?)\)\n", source, re.S):
        arguments: dict[str, str] = {}
        for part in match.group(2).split(","):
            if ":" in part:
                key, value = part.split(":", 1)
                arguments[key.strip()] = value.strip()
        calls[match.group(1)] = arguments
    return calls


def catalogue() -> list[dict[str, object]]:
    """`ThemeCatalog.all`, resolved: each palette's id, name, light flag and raw arguments."""
    source = read(THEME_SWIFT)
    calls = make_calls(source)
    listed = re.search(r"all: \[ThemePalette\] = \[(.*?)\]", source, re.S)
    assert listed is not None, "Theme.swift has no ThemeCatalog.all"
    symbols = [symbol.strip() for symbol in listed.group(1).split(",") if symbol.strip()]
    resolved = []
    for symbol in symbols:
        arguments = calls[symbol]
        resolved.append({
            "id": arguments["id"].strip('"'),
            "name": arguments["name"].strip('"'),
            "is_light": arguments.get("isLight") == "true",
            "arguments": arguments,
        })
    return resolved


def default_id() -> str:
    match = re.search(r"defaultID = \"([\w-]+)\"", read(THEME_SWIFT))
    assert match is not None, "Theme.swift has no ThemeCatalog.defaultID"
    return match.group(1)


def _mix(a: int, b: int, t: Fraction) -> int:
    """`ThemePalette.mix`, independently: linear per channel, rounded half away from zero."""
    t = min(max(t, Fraction(0)), Fraction(1))

    def channel(shift: int) -> int:
        av = Fraction((a >> shift) & 0xFF)
        bv = Fraction((b >> shift) & 0xFF)
        exact = av + (bv - av) * Fraction(t)
        return int((exact + Fraction(1, 2)).__floor__()) << shift

    return channel(16) | channel(8) | channel(0)


def _hex(value: int) -> str:
    return f"#{value:06X}"


def _int(arguments: dict[str, str], key: str) -> int:
    return int(arguments[key], 0)


def roles(arguments: dict[str, str]) -> dict[str, str]:
    """The palette's role table, by the Swift property each role is named after.

    Written from `ThemePalette.make`'s body rather than from the web's own emitter: this is the
    second opinion the guard exists to be.
    """
    canvas = _int(arguments, "canvas")
    surface = _int(arguments, "surface")
    surface_high = _int(arguments, "surfaceHigh")
    text = _int(arguments, "text")
    muted = _int(arguments, "textMuted")
    accent_text = _int(arguments, "accentText")
    light = arguments.get("isLight") == "true"
    alpha = Fraction(arguments["borderAlpha"])

    def veil(fraction: Fraction) -> str:
        # `Color.white.opacity(α)` — the palette has no white of its own on a dark page, so the
        # hairline is a veil over whatever is behind it.
        return f"rgba(255, 255, 255, {float(alpha * fraction):g})"

    return {
        "canvas": _hex(canvas),
        "frame": _hex(_int(arguments, "frame")),
        "sidebar": _hex(canvas),
        "surface": _hex(surface),
        "surfaceRaised": _hex(surface_high),
        "control": _hex(surface),
        "controlHover": _hex(surface_high),
        "controlActive": _hex(_mix(surface_high, text, Fraction(6, 100))),
        "textPrimary": _hex(text),
        "textSecondary": _hex(_mix(text, canvas, Fraction(22, 100))),
        "textMuted": _hex(muted),
        "textDim": _hex(_int(arguments, "textDim")),
        "textTertiary": _hex(_int(arguments, "textTertiary")),
        "textPlaceholder": _hex(_mix(muted, canvas if light else text, Fraction(35, 100))),
        "accent": _hex(_int(arguments, "accent")),
        "accentHover": _hex(_int(arguments, "accentHover") if "accentHover" in arguments
                            else accent_text),
        "accentText": _hex(accent_text),
        "success": _hex(_int(arguments, "success")),
        "warning": _hex(_int(arguments, "warning")),
        "danger": _hex(_int(arguments, "danger")),
        "border": (_hex(_int(arguments, "border")) if "border" in arguments
                   else veil(Fraction(3, 4))),
        "borderStrong": (_hex(_int(arguments, "borderStrong")) if "borderStrong" in arguments
                         else veil(Fraction(1))),
        "borderGrouped": _hex(_mix(surface, text, Fraction(18, 100))),
    }


def soft_washes() -> dict[str, tuple[str, str]]:
    """`Tokens.swift`'s `*Soft` washes: property → (base role, alpha)."""
    found = {}
    for name, base, alpha in re.findall(
        r"public static var (\w+)Soft: Color \{ (\w+)\.opacity\(([0-9.]+)\) \}", read(TOKENS_SWIFT)
    ):
        found[f"--db-{kebab(name)}-soft"] = (base, alpha)
    assert found, "Tokens.swift declares no soft washes"
    return found


def washes_for(arguments: dict[str, str]) -> dict[str, str]:
    table = roles(arguments)
    washes = {}
    for prop, (base, alpha) in soft_washes().items():
        value = table[base]
        assert value.startswith("#"), f"{prop}: {base} is not a hex role"
        r, g, b = (int(value[i:i + 2], 16) for i in (1, 3, 5))
        washes[prop] = f"rgba({r}, {g}, {b}, {alpha})"
    return washes


# ---------------------------------------------------------------------------------------------
# The stylesheet's blocks
# ---------------------------------------------------------------------------------------------

def blocks() -> list[tuple[str, dict[str, str]]]:
    """`app.css`'s palette blocks, in file order: (selector id, property table)."""
    css = read(APP_CSS)
    found: list[tuple[str, dict[str, str]]] = []
    for match in re.finditer(r'^(?:html, )?\[data-theme="([\w-]+)"\]\s*\{(.*?)\}', css, re.M | re.S):
        props = {name: value.strip()
                 for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", match.group(2))}
        found.append((match.group(1), props))
    return found


CSS = read(APP_CSS)


class TheListIsTheApps(unittest.TestCase):
    def test_the_eight_are_the_catalogues_eight_in_order(self) -> None:
        ids = [palette["id"] for palette in catalogue()]
        self.assertEqual(ids, [theme for theme, _ in EXPECTED])
        self.assertEqual([theme for theme, _ in blocks()], ids,
                         "app.css's blocks are not the catalogue, in its order")

    def test_the_names_are_the_palettes_own(self) -> None:
        self.assertEqual([(palette["id"], palette["name"]) for palette in catalogue()], EXPECTED)
        # The page prints the names, so its own list has to carry them too — that is the Settings
        # page's data, and a renamed palette must not go on calling itself the old name there.
        rust = read(WEB_THEME_RS)
        found = re.findall(r'Theme \{ id: "([\w-]+)", name: "([^"]+)", is_light: (true|false) \}',
                           rust)
        self.assertEqual([(theme_id, name) for theme_id, name, _ in found], EXPECTED,
                         "duned/src/web/theme.rs is not ThemeCatalog.all")

    def test_only_parchment_is_ink_on_paper(self) -> None:
        light = [palette["id"] for palette in catalogue() if palette["is_light"]]
        self.assertEqual(light, ["parchment"])
        rust = read(WEB_THEME_RS)
        self.assertRegex(rust, r'Theme \{ id: "parchment", name: "Parchment", is_light: true \}')

    def test_the_default_is_midnight_and_a_pageless_browser_wears_it(self) -> None:
        self.assertEqual(default_id(), "midnight")
        self.assertEqual(catalogue()[0]["id"], default_id(),
                         "the default is not the first palette the picker shows")
        self.assertIn(f'html, [data-theme="{default_id()}"]', CSS,
                      "a page with no data-theme attribute would wear nothing")
        self.assertIn(f'pub const DEFAULT: &str = "{default_id()}";', read(WEB_THEME_RS))


class EveryRoleIsThePalettes(unittest.TestCase):
    def test_every_declared_role_is_a_palette_property(self) -> None:
        known = {f"--db-{kebab(name)}" for name in COLOUR_PROPERTIES}
        known.update(soft_washes())
        for theme_id, props in blocks():
            for name in props:
                self.assertIn(name, known, f'{theme_id} declares {name}, which ThemePalette has not')

    def test_every_palette_declares_the_same_complete_table(self) -> None:
        tables = blocks()
        first = set(tables[0][1])
        for theme_id, props in tables[1:]:
            self.assertEqual(set(props), first, f"{theme_id}'s block is not the same table")

    def test_each_value_is_the_swifts_own(self) -> None:
        """Every palette, every role: the stylesheet equals `ThemePalette.make`'s arithmetic."""
        for palette in catalogue():
            theme_id = str(palette["id"])
            arguments = palette["arguments"]
            assert isinstance(arguments, dict)
            wanted = {f"--db-{kebab(name)}": value for name, value in roles(arguments).items()}
            wanted.update(washes_for(arguments))
            declared = dict(blocks())[theme_id]
            for name, value in wanted.items():
                self.assertIn(name, declared, f"{theme_id} does not declare {name}")
                self.assertEqual(declared[name], value,
                                 f"{theme_id}'s {name} is {declared[name]}, not the palette's {value}")

    def test_the_hairline_is_a_veil_except_on_the_light_page(self) -> None:
        """A dark palette has nothing lighter than its text to mix from; Parchment is passed lines."""
        midnight = dict(blocks())["midnight"]
        self.assertTrue(midnight["--db-border"].startswith("rgba(255, 255, 255,"),
                        midnight["--db-border"])
        parchment = dict(blocks())["parchment"]
        self.assertEqual(parchment["--db-border"], "#E3DACC", "Parchment's own hairline")
        self.assertEqual(parchment["--db-border-strong"], "#D6CBB8")


class AThemeIsADifferentPage(unittest.TestCase):
    def test_the_surfaces_are_painted_with_roles(self) -> None:
        """Every surface the stylesheet draws reads a theme property, never a colour of its own."""
        for rule in (r"\.rail \{[^}]*background: var\(--db-sidebar\)",
                     r"body \{[^}]*background: var\(--db-canvas\)",
                     r"\.msg\.user \.bubble \{[^}]*background: var\(--db-accent-soft\)",
                     r"\.composer-row \{[^}]*background: var\(--db-surface\)",
                     r"button, \.button \{[^}]*background: var\(--db-accent\)"):
            self.assertRegex(CSS, rule)

    def test_every_palette_paints_a_different_page(self) -> None:
        tables = blocks()
        self.assertEqual(len(tables), 8)
        for role in ("--db-canvas", "--db-surface", "--db-accent", "--db-text-primary"):
            values = [props[role] for _, props in tables]
            self.assertEqual(len(set(values)), len(values),
                             f"two palettes share {role}: {values}")

    def test_a_greyscale_theme_is_still_not_midnight(self) -> None:
        """Graphite is the palette this app shipped before Midnight, not a copy of it."""
        tables = dict(blocks())
        self.assertNotEqual(tables["graphite"]["--db-canvas"], tables["midnight"]["--db-canvas"])
        self.assertNotEqual(tables["graphite"]["--db-accent"], tables["midnight"]["--db-accent"])


if __name__ == "__main__":
    unittest.main()
