#!/usr/bin/env python3
"""One palette, eight faces: the web app's CSS custom properties, emitted from the Swift tokens.

`Sources/DuneUI/Tokens.swift` is the app's own declaration site for colour roles, radii and type, and
`Sources/DuneUI/Theme.swift` is the app's own catalogue of the eight palettes it can wear. The web
page draws the same shell, so it must draw it with the same numbers and the same palettes — otherwise
the two clients drift one screenshot at a time. This file is the bridge, and it is the **only** place
a web token is declared:

    python3 Tools/release/web_tokens.py            # print the blocks app.css should carry
    python3 Tools/release/web_tokens.py --check    # validate app.css against the sources; exit 1 on drift

Nothing is written into the tree at build time. `app.css` carries a copy of the blocks, and
`Tests/test_web_tokens.py` fails when the copy and the sources disagree, so the copy is checked
rather than generated: a stylesheet you cannot read in a diff is a stylesheet nobody reviews.

Where each value comes from:

* **The eight palettes** — `Sources/DuneUI/Theme.swift`, read as the app reads it: the order and the
  default come from `ThemeCatalog.all` and `ThemeCatalog.defaultID`, and each entry's dozen numbers
  come from its `ThemePalette.make(...)` call. Everything else a palette exposes is *derived* by the
  same arithmetic `ThemePalette.make` performs (a hover is the raised surface nudged toward the text,
  a sheet inset is the sheet pulled toward black, a placeholder is muted text one step toward the
  canvas on a light page and toward the text on a dark one, a dark palette's hairline is a white
  veil). Doing that arithmetic here rather than typing its answers is what makes this a port and not
  a second opinion: there is no hex in this file at all.
* **The soft washes** — `Tokens.swift`'s `accentSoft` / `successSoft` / `warningSoft` / `dangerSoft`,
  each a palette role at the alpha written beside it there.
* **Radius and type** — `Tokens.swift`'s `radius*` constants and type scale, and `TypeScale.caption`
  in `Components.swift` for the group heading the Mac draws at 10 pt.
* **Geometry** — `Tokens.swift`'s `Geometry` enum: the sidebar's width, the roster row, the chat
  header. A shell dimension that is not a token is a dimension the two clients can disagree about.
* **Motion** — `docs/brand/tokens.json`'s one ease and duration.

The brand's own twelve colours are **not** here any more, and that is the point of the change: the web
page is the app's chrome, and the app's chrome is a theme. The brand's night, sand and ember survive
where the apps keep them — in the mark, the boot artwork and the eyes — which are files, not tokens.
"""

from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass
from decimal import Decimal, ROUND_HALF_UP
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BRAND_JSON = ROOT / "docs" / "brand" / "tokens.json"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
THEME_SWIFT = ROOT / "Sources" / "DuneUI" / "Theme.swift"
COMPONENTS_SWIFT = ROOT / "Sources" / "DuneUI" / "Components.swift"
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"


# ---------------------------------------------------------------------------------------------
# Reading the sources
# ---------------------------------------------------------------------------------------------

def swift_numbers(path: Path) -> dict[str, Decimal]:
    """Every `public static let|var <name>: CGFloat = <number>` in a Swift file, by name."""
    text = path.read_text(encoding="utf-8")
    values: dict[str, Decimal] = {}
    for name, number in re.findall(
        r"public static (?:let|var) (\w+): CGFloat = ([0-9.]+)", text
    ):
        values[name] = Decimal(number)
    return values


def brand_motion() -> dict[str, str]:
    return json.loads(BRAND_JSON.read_text(encoding="utf-8"))["motion"]


def wash(hex_colour: str, alpha: str) -> str:
    """`#RRGGBB` + alpha as an `rgba()` — a palette colour, never a new one."""
    value = hex_colour.lstrip("#")
    r, g, b = (int(value[i:i + 2], 16) for i in (0, 2, 4))
    return f"rgba({r}, {g}, {b}, {alpha})"


# ---------------------------------------------------------------------------------------------
# The theme catalogue, read the way the app reads it
# ---------------------------------------------------------------------------------------------

def kebab(name: str) -> str:
    """`surfaceRaised` → `surface-raised`: a Swift property name as a CSS custom-property name."""
    return re.sub(r"(?<!^)(?=[A-Z])", "-", name).lower()


def _mix(a: int, b: int, t: Decimal) -> int:
    """`ThemePalette.mix` in `Theme.swift`, channel by channel, rounding half away from zero."""
    t = min(max(t, Decimal(0)), Decimal(1))

    def channel(shift: int) -> int:
        av = Decimal((a >> shift) & 0xFF)
        bv = Decimal((b >> shift) & 0xFF)
        return int((av + (bv - av) * t).quantize(Decimal(1), rounding=ROUND_HALF_UP)) << shift

    return channel(16) | channel(8) | channel(0)


def _hex(value: int) -> str:
    return f"#{value:06X}"


@dataclass(frozen=True)
class Theme:
    """One palette: its id, the name the picker prints, and its role table."""

    id: str
    name: str
    is_light: bool
    roles: dict[str, str]

    def swatch(self) -> list[str]:
        return [self.roles["canvas"], self.roles["surface-raised"], self.roles["accent"]]


#: The roles the web page paints, in the order they are emitted. Each is a property of
#: `ThemePalette` under the same name (`surface-raised` ← `surfaceRaised`). The palette carries four
#: more that the page has no surface for yet — `sheet`, `sheet-inset`, `grouped` and
#: `text-grouped-secondary` describe a modal sheet and a grouped form the web app does not draw — and
#: they are left out rather than emitted and never read.
ROLES: tuple[str, ...] = (
    "canvas",
    "frame",
    "sidebar",
    "surface",
    "surface-raised",
    "control",
    "control-hover",
    "control-active",
    "text-primary",
    "text-secondary",
    "text-muted",
    "text-dim",
    "text-tertiary",
    "text-placeholder",
    "accent",
    "accent-hover",
    "accent-text",
    "success",
    "warning",
    "danger",
    "border",
    "border-strong",
    "border-grouped",
)


def _make_arguments(source: str) -> dict[str, dict[str, str]]:
    """Every `public static let <symbol> = ThemePalette.make(...)` in `Theme.swift`, by symbol.

    The argument list holds no parentheses or commas inside a value, so a non-greedy match to the
    closing paren is exact — and a `make` call that grows an expression would fail loudly here rather
    than be read wrongly.
    """
    calls: dict[str, dict[str, str]] = {}
    for match in re.finditer(r"public static let (\w+) = ThemePalette\.make\((.*?)\)\n", source, re.S):
        arguments: dict[str, str] = {}
        for part in match.group(2).split(","):
            if ":" not in part:
                continue
            key, value = part.split(":", 1)
            arguments[key.strip()] = value.strip()
        calls[match.group(1)] = arguments
    if not calls:
        raise SystemExit(f"{THEME_SWIFT} declares no `ThemePalette.make` palettes")
    return calls


def _decimal(arguments: dict[str, str], key: str) -> Decimal:
    raw = arguments.get(key)
    if raw is None:
        raise SystemExit(f"a ThemePalette.make call has no `{key}`")
    return Decimal(raw)


def _colour(arguments: dict[str, str], key: str) -> int:
    raw = arguments.get(key)
    if raw is None:
        raise SystemExit(f"a ThemePalette.make call has no `{key}`")
    return int(raw, 0)


def _theme(arguments: dict[str, str]) -> Theme:
    """One `make(...)` call built into a role table, by `ThemePalette.make`'s own arithmetic."""
    canvas = _colour(arguments, "canvas")
    surface = _colour(arguments, "surface")
    surface_high = _colour(arguments, "surfaceHigh")
    text = _colour(arguments, "text")
    text_muted = _colour(arguments, "textMuted")
    accent_text = _colour(arguments, "accentText")
    is_light = arguments.get("isLight", "false") == "true"

    # `let active = mix(surfaceHigh, text, 0.06)`.
    control_active = _mix(surface_high, text, Decimal("0.06"))

    # A dark palette draws its hairline as a white veil, because there is nothing lighter than its own
    # text to mix from; a light palette passes its line colours outright and those are used unchanged.
    border_alpha = _decimal(arguments, "borderAlpha")
    border = (_hex(_colour(arguments, "border")) if "border" in arguments
              else wash("#FFFFFF", f"{(border_alpha * Decimal('0.75')).normalize():f}"))
    border_strong = (_hex(_colour(arguments, "borderStrong")) if "borderStrong" in arguments
                     else wash("#FFFFFF", f"{border_alpha.normalize():f}"))

    # A placeholder steps toward the canvas on a light page and toward the text on a dark one: it has
    # to read as *less* than muted in both directions.
    placeholder = (_mix(text_muted, canvas, Decimal("0.35")) if is_light
                   else _mix(text_muted, text, Decimal("0.35")))

    roles = {
        "canvas": _hex(canvas),
        "frame": _hex(_colour(arguments, "frame")),
        "sidebar": _hex(canvas),
        "surface": _hex(surface),
        "surface-raised": _hex(surface_high),
        "control": _hex(surface),
        "control-hover": _hex(surface_high),
        "control-active": _hex(control_active),
        "text-primary": _hex(text),
        "text-secondary": _hex(_mix(text, canvas, Decimal("0.22"))),
        "text-muted": _hex(text_muted),
        "text-dim": _hex(_colour(arguments, "textDim")),
        "text-tertiary": _hex(_colour(arguments, "textTertiary")),
        "text-placeholder": _hex(placeholder),
        "accent": _hex(_colour(arguments, "accent")),
        "accent-hover": _hex(_colour(arguments, "accentHover") if "accentHover" in arguments
                             else accent_text),
        "accent-text": _hex(accent_text),
        "success": _hex(_colour(arguments, "success")),
        "warning": _hex(_colour(arguments, "warning")),
        "danger": _hex(_colour(arguments, "danger")),
        "border": border,
        "border-strong": border_strong,
        "border-grouped": _hex(_mix(surface, text, Decimal("0.18"))),
    }
    return Theme(id=arguments["id"].strip('"'), name=arguments["name"].strip('"'),
                 is_light=is_light, roles=roles)


def soft_washes() -> list[tuple[str, str, str]]:
    """`Tokens.swift`'s `*Soft` washes as `(property, base role, alpha)`.

    Each is written there as `accent.opacity(0.16)` — the base role's name and the alpha — so both are
    read out of that file rather than typed here.
    """
    text = TOKENS_SWIFT.read_text(encoding="utf-8")
    washes = [
        (f"--db-{kebab(name)}-soft", kebab(base), alpha)
        for name, base, alpha in re.findall(
            r"public static var (\w+)Soft: Color \{ (\w+)\.opacity\(([0-9.]+)\) \}", text)
    ]
    if not washes:
        raise SystemExit(f"{TOKENS_SWIFT} declares no soft washes")
    return washes


def catalogue() -> list[Theme]:
    """The eight palettes, in `ThemeCatalog.all`'s order."""
    source = THEME_SWIFT.read_text(encoding="utf-8")
    calls = _make_arguments(source)
    listed = re.search(r"all: \[ThemePalette\] = \[(.*?)\]", source, re.S)
    if listed is None:
        raise SystemExit(f"{THEME_SWIFT} has no `ThemeCatalog.all`")
    symbols = [symbol.strip() for symbol in listed.group(1).split(",") if symbol.strip()]
    missing = [symbol for symbol in symbols if symbol not in calls]
    if missing:
        raise SystemExit(f"{THEME_SWIFT}: ThemeCatalog.all names {missing}, which have no palette")
    return [_theme(calls[symbol]) for symbol in symbols]


def default_id() -> str:
    """`ThemeCatalog.defaultID` — the palette a fresh install and a page with no choice wear."""
    match = re.search(r"defaultID = \"([\w-]+)\"", THEME_SWIFT.read_text(encoding="utf-8"))
    if match is None:
        raise SystemExit(f"{THEME_SWIFT} has no `ThemeCatalog.defaultID`")
    return match.group(1)


# ---------------------------------------------------------------------------------------------
# The declaration table
# ---------------------------------------------------------------------------------------------

@dataclass(frozen=True)
class Token:
    """One custom property: its name, its value and the sentence that says where the value is from."""

    name: str
    value: str
    source: str


def tokens() -> list[Token]:
    """Everything in `:root` that is not a palette colour: radius, type, geometry, motion."""
    tokens_swift = swift_numbers(TOKENS_SWIFT)
    components = swift_numbers(COMPONENTS_SWIFT)
    motion = brand_motion()

    def swift(name: str, var: str, note: str) -> Token:
        value = tokens_swift[name]
        return Token(var, f"{value.normalize():f}px", f"Tokens.swift {name} · {note}")

    rows: list[Token] = [
        # ---- type ---------------------------------------------------------------------
        Token("--text-caption", f"{components['caption'].normalize():f}px",
              "Components.swift TypeScale.caption · the group heading the Mac draws at 10 pt"),
        swift("textMD", "--text-md", "labels"),
        swift("textLG", "--text-lg", "body"),
        swift("textXL", "--text-xl", "page titles"),
        swift("rosterName", "--text-roster-name", "a roster row's name"),
        swift("rosterMeta", "--text-roster-meta", "its preview and timestamp"),
        swift("chatHeaderTitle", "--text-header", "the chat header's one title line"),
        swift("chatLineMacOS", "--line-body", "the transcript's line height"),

        # ---- radius -------------------------------------------------------------------
        swift("radiusCard", "--radius-card", "a card, a row"),
        swift("radiusControl", "--radius-control", "a control"),
        swift("radiusSmall", "--radius-small", "a chip"),
        swift("radiusBubble", "--radius-bubble", "a message bubble"),

        # ---- geometry -----------------------------------------------------------------
        swift("sidebarDefault", "--sidebar-w", "the bot panel's default width"),
        swift("sidebarCompact", "--sidebar-compact", "the rail folded to a strip of faces"),
        swift("sidebarMax", "--sidebar-max", "its widest, and a pill's ceiling"),
        swift("sidebarInset", "--sidebar-inset", "the panel's own inset"),
        swift("touchTarget", "--touch-target", "minimum hit frame for touch controls"),
        swift("rosterRow", "--roster-row", "a chat row's height"),
        swift("rosterAvatar", "--roster-avatar", "the face"),
        swift("rosterAvatarCompact", "--roster-avatar-compact", "a finding's face"),
        swift("rosterRowGap", "--roster-gap", "between the face and the text"),
        swift("rosterRowPadding", "--roster-pad", "the row's own padding"),
        swift("rosterRowSpacing", "--roster-spacing", "between rows"),
        swift("chatHeader", "--header-h", "the floating chat header"),
        swift("chatHeaderPill", "--header-pill", "the bot pill"),
        swift("chatHeaderAvatar", "--header-avatar", "the pill's face"),
        swift("readingInset", "--reading-inset", "the conversation's one gutter"),
        swift("bubblePaddingH", "--bubble-pad-h", "a bubble's own gutter"),
        swift("bubblePaddingV", "--bubble-pad-v", "and its own air"),
        swift("composerInset", "--composer-inset", "the composer's gutter"),
        swift("conversationMeasure", "--measure", "the reading column"),
        # The composer and the transcript's own metrics: the rebuilt row uses the numbers the Mac
        # draws it with (a 52 pt rest, 32 pt controls, a 100 pt field, a 26 pt radius).
        swift("composerHeight", "--composer-h", "the composer's resting height"),
        swift("composerButton", "--composer-button", "its attach and send controls"),
        swift("composerTextMaxHeight", "--composer-text-max", "the field's ceiling, then it scrolls"),
        swift("radiusComposer", "--radius-composer", "the composer's own card"),
        swift("radiusPicker", "--radius-picker", "the mention/slash picker above it"),
        swift("chatBodyMacOS", "--text-chat-body", "the Mac's chat body in the field"),

        # ---- motion -------------------------------------------------------------------
        Token("--ease", motion["ease"], "brand tokens.json motion.ease"),
        Token("--motion", f"{motion['duration']:g}s", "brand tokens.json motion.duration"),
    ]
    rows.extend(local_tokens())
    return rows


#: Vars the web needs that no Swift token names yet, and the reason each is allowed to be a literal.
#: An entry here is a debt with a payee: the sentence says what will retire it.
LOCAL: dict[str, tuple[str, str]] = {
    "--rail": ("var(--sidebar-w)", "the rail's column, kept as its own name for the media query"),
    "--composer-space": ("0px", "the room the composer takes from the transcript, measured by app.js"),
    "--chat-pad": ("20px", "the transcript's own bottom breath, under the last row"),
}


def local_tokens() -> list[Token]:
    return [Token(name, value, f"local · {reason}") for name, (value, reason) in LOCAL.items()]


def theme_values(theme: Theme) -> list[Token]:
    """One palette as properties: its roles, then the soft washes read off `Tokens.swift`."""
    rows = [Token(f"--db-{role}", theme.roles[role], f"Theme.swift {theme.id} · {role}")
            for role in ROLES]
    for name, base, alpha in soft_washes():
        rows.append(Token(name, wash(theme.roles[base], alpha),
                          f"Tokens.swift {base}Soft · {theme.id}'s {base} at {alpha}"))
    return rows


# ---------------------------------------------------------------------------------------------
# Emitting and checking
# ---------------------------------------------------------------------------------------------

def _block(selector: str, rows: list[Token], width: int) -> str:
    lines = [f"{selector} {{"]
    for row in rows:
        lines.append(f"  {row.name + ':':<{width + 1}} {row.value};   /* {row.source} */")
    lines.append("}")
    return "\n".join(lines)


def selector_for(theme: Theme) -> str:
    """The default palette is written on `html` too, so a page with no attribute wears it."""
    if theme.id == default_id():
        return f'html, [data-theme="{theme.id}"]'
    return f'[data-theme="{theme.id}"]'


def emit() -> str:
    """Every block `app.css` should carry: `:root`, then one per palette, in catalogue order."""
    rows = tokens()
    themes = catalogue()
    # One width for every block, so the values line up down the file.
    width = max([len(row.name) for row in rows]
                + [len(row.name) for theme in themes for row in theme_values(theme)])
    blocks = [_block(":root", rows, width)]
    blocks.extend(_block(selector_for(theme), theme_values(theme), width) for theme in themes)
    return "\n\n".join(blocks)


COLOR_LITERAL = re.compile(r"#[0-9A-Fa-f]{3,8}")
RGBA = re.compile(r"rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})")


def root_block(css: str) -> str:
    match = re.search(r":root\s*\{(.*?)\}", css, re.S)
    return match.group(1) if match else ""


def declared(css: str) -> dict[str, str]:
    """Every custom property the stylesheet's `:root` declares, by name, with its value."""
    return {
        name: value.strip()
        for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", root_block(css))
    }


def theme_block(css: str, theme_id: str) -> str | None:
    """The body of one palette's block, whichever way its selector is written."""
    match = re.search(
        rf'^(?:html, )?\[data-theme="{re.escape(theme_id)}"\]\s*\{{(.*?)\}}', css, re.M | re.S)
    return match.group(1) if match else None


def declared_in(block: str) -> dict[str, str]:
    return {name: value.strip() for name, value in re.findall(r"(--[\w-]+)\s*:\s*([^;]+);", block)}


def body_without_blocks(css: str) -> str:
    """The stylesheet's rules: everything but `:root` and the palette blocks."""
    text = re.sub(r":root\s*\{.*?\}", "", css, flags=re.S)
    return re.sub(r'^(?:html, )?\[data-theme="[^"]+"\]\s*\{.*?\}', "", text, flags=re.M | re.S)


def check(css: str | None = None) -> list[str]:
    """Every way the stylesheet and the sources can disagree, as sentences. Empty means they agree."""
    css = APP_CSS.read_text(encoding="utf-8") if css is None else css
    problems: list[str] = []

    if not root_block(css):
        return ["app.css has no :root block"]

    # ---- :root ---------------------------------------------------------------------------
    expected = {row.name: row.value for row in tokens()}
    have = declared(css)
    for name, value in expected.items():
        if name not in have:
            problems.append(f"app.css does not declare {name} ({value})")
        elif have[name] != value:
            problems.append(f"app.css declares {name}: {have[name]}; the tokens say {value}")
    for name in have:
        if name not in expected:
            problems.append(f"app.css declares {name} in :root, which no Swift token names")

    # ---- one block per palette, in the app's order ---------------------------------------
    themes = catalogue()
    order: list[str] = []
    for match in re.finditer(r'^(?:html, )?\[data-theme="([\w-]+)"\]\s*\{', css, re.M):
        order.append(match.group(1))
    if order != [theme.id for theme in themes]:
        problems.append(
            "app.css's palette blocks are "
            f"{order or 'absent'}; ThemeCatalog.all is {[theme.id for theme in themes]}")
    if not re.search(r'^html, \[data-theme="%s"\]' % re.escape(default_id()), css, re.M):
        problems.append(f'app.css does not give {default_id()} to `html`, so a page with no '
                        "attribute would wear nothing")

    for theme in themes:
        block = theme_block(css, theme.id)
        if block is None:
            problems.append(f'app.css has no [data-theme="{theme.id}"] block')
            continue
        wanted = {row.name: row.value for row in theme_values(theme)}
        found = declared_in(block)
        for name, value in wanted.items():
            if name not in found:
                problems.append(f'[data-theme="{theme.id}"] does not declare {name} ({value})')
            elif found[name] != value:
                problems.append(
                    f'[data-theme="{theme.id}"] declares {name}: {found[name]}; '
                    f"Theme.swift's {theme.id} says {value}")
        for name in found:
            if name not in wanted:
                problems.append(
                    f'[data-theme="{theme.id}"] declares {name}, which this palette does not name')

    # ---- no colour outside the palettes ---------------------------------------------------
    palette = set()
    for theme in themes:
        palette.update(value for value in theme.roles.values() if value.startswith("#"))
    palette = {value.upper() for value in palette}
    for number, line in enumerate(css.splitlines(), 1):
        for literal in COLOR_LITERAL.findall(line):
            if literal.upper() not in palette:
                problems.append(f"app.css:{number}: {literal} is not a palette colour")
        for r, g, b in RGBA.findall(line):
            literal = f"#{int(r):02X}{int(g):02X}{int(b):02X}"
            if literal not in palette:
                problems.append(f"app.css:{number}: rgb({r}, {g}, {b}) is not a palette colour")

    # ---- every property read, and every read declared -------------------------------------
    # A `var(--x)` with no declaration is not an error a browser reports: the whole declaration is
    # dropped and the surface silently falls back to something nobody chose.
    every = dict(expected)
    for theme in themes:
        every.update({row.name: row.value for row in theme_values(theme)})
    rules = body_without_blocks(css)
    for name in every:
        if f"var({name})" not in css:
            problems.append(f"app.css never uses {name}")
    for name in sorted(set(re.findall(r"var\((--[\w-]+)", rules))):
        if name not in every:
            problems.append(f"app.css reads var({name}), which nothing declares")

    return problems


def main(argv: list[str]) -> int:
    if "--check" in argv:
        problems = check()
        if problems:
            print(f"web tokens: {len(problems)} problem(s)\n", file=sys.stderr)
            for problem in problems:
                print(f"  {problem}", file=sys.stderr)
            return 1
        print(f"web tokens: {len(tokens())} properties and {len(catalogue())} palettes agree "
              "with the Swift tokens")
        return 0
    print(emit())
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
