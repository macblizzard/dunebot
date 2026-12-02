#!/usr/bin/env python3
"""One palette, two faces: the web app's CSS custom properties, emitted from the Swift tokens.

`Sources/DuneUI/Tokens.swift` is the app's own declaration site for colour roles, radii and type.
The web page draws the same shell, so it must draw it with the same numbers — otherwise the two
clients drift one screenshot at a time. This file is the bridge, and it is the **only** place a web
token is declared:

    python3 Tools/release/web_tokens.py            # print the :root block app.css should carry
    python3 Tools/release/web_tokens.py --check    # validate app.css against the sources; exit 1 on drift

Nothing is written into the tree at build time. `app.css` carries a copy of the block, and
`Tests/test_web_tokens.py` fails when the copy and the sources disagree, so the copy is checked
rather than generated: a stylesheet you cannot read in a diff is a stylesheet nobody reviews.

Where each value comes from:

* **Colour** — `docs/brand/tokens.css` (the brand's twelve named tokens, which `tokens.json` mirrors)
  plus the three ramps the brand's own icon artwork is painted with, read out of
  `docs/brand/icon.svg`'s gradients: `sky` (the field, darkest at its far corner), `sand` (the body)
  and `sun` (the crest highlight). No hex is typed in this file; a colour that is not in one of
  those two files does not exist.
* **Radius and type** — `Tokens.swift`'s `radius*` constants and type scale, and `TypeScale.caption`
  in `Components.swift` for the group heading the Mac draws at 10 pt.
* **Geometry** — `Tokens.swift`'s `Geometry` enum: the sidebar's width, the roster row, the chat
  header. A shell dimension that is not a token is a dimension the two clients can disagree about.
* **Motion** — `docs/brand/tokens.json`'s one ease and duration.

`--db-quiet` is deliberately the *deep* sand of the icon's ramp (`#C98B52`) rather than the brand
guide's `sandDeep` (`#B87A44`): 6.58:1 on night and 6.29:1 on the rail, where the guide's value
manages 5.32:1 and 5.09:1. Both are in the palette; the ramp's is the one that stays legible as a
12 px label.
"""

from __future__ import annotations

import json
import re
import sys
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BRAND_CSS = ROOT / "docs" / "brand" / "tokens.css"
BRAND_JSON = ROOT / "docs" / "brand" / "tokens.json"
BRAND_ICON = ROOT / "docs" / "brand" / "icon.svg"
TOKENS_SWIFT = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
COMPONENTS_SWIFT = ROOT / "Sources" / "DuneUI" / "Components.swift"
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"


# ---------------------------------------------------------------------------------------------
# Reading the sources
# ---------------------------------------------------------------------------------------------

def brand_colours() -> dict[str, str]:
    """`docs/brand/tokens.css` → `{name: "#RRGGBB"}`, keys as written after `--db-`."""
    text = BRAND_CSS.read_text(encoding="utf-8")
    found = dict(re.findall(r"--db-([A-Za-z]+):\s*(#[0-9A-Fa-f]{6})", text))
    if not found:
        raise SystemExit(f"{BRAND_CSS} declares no colours")
    return {name: value.upper() for name, value in found.items()}


def icon_ramps() -> dict[str, list[str]]:
    """The three gradients `docs/brand/icon.svg` paints with, stops in order.

    The artwork is the palette's other declaration site — it is where the ramps live — so the ramp
    values are read from it rather than retyped here. Stops with zero opacity (the sun's fade into
    ember) are kept: they are still a step of the ramp.
    """
    svg = BRAND_ICON.read_text(encoding="utf-8")
    ramps: dict[str, list[str]] = {}
    for match in re.finditer(
        r'<(?:linear|radial)Gradient id="([^"]+)"[^>]*>(.*?)</(?:linear|radial)Gradient>', svg, re.S
    ):
        stops = re.findall(r'stop-color="(#[0-9A-Fa-f]{6})"', match.group(2))
        if stops:
            ramps[match.group(1)] = [stop.upper() for stop in stops]
    for needed in ("sky", "sand", "sun"):
        if needed not in ramps:
            raise SystemExit(f"{BRAND_ICON} has no `{needed}` gradient")
    return ramps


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


def wash(hex_colour: str, alpha: float) -> str:
    """`#RRGGBB` + alpha as an `rgba()` — a palette colour, never a new one."""
    value = hex_colour.lstrip("#")
    r, g, b = (int(value[i:i + 2], 16) for i in (0, 2, 4))
    return f"rgba({r}, {g}, {b}, {alpha:g})"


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
    brand = brand_colours()
    ramps = icon_ramps()
    tokens_swift = swift_numbers(TOKENS_SWIFT)
    components = swift_numbers(COMPONENTS_SWIFT)
    motion = brand_motion()

    def brand_token(name: str, var: str, note: str) -> Token:
        return Token(var, brand[name], f"brand tokens.css --db-{name} · {note}")

    def swift(name: str, var: str, note: str) -> Token:
        value = tokens_swift[name]
        return Token(var, f"{value.normalize():f}px", f"Tokens.swift {name} · {note}")

    rows: list[Token] = [
        # ---- the field ----------------------------------------------------------------
        Token("--db-sky", ramps["sky"][0], "brand icon.svg `sky` stop 0 · the raised surface"),
        brand_token("night", "--db-night", "the page field and the boot surface"),
        Token("--db-well", ramps["sky"][2], "brand icon.svg `sky` stop 2 · a well or inset field"),
        brand_token("dusk", "--db-dusk", "hairlines and rails"),
        brand_token("surface", "--db-surface", "cards and pills"),

        # ---- the body -----------------------------------------------------------------
        Token("--db-sand-hi", ramps["sand"][0], "brand icon.svg `sand` stop 0 · the windward highlight"),
        brand_token("sand", "--db-sand", "the body"),
        Token("--db-sand-lo", ramps["sand"][2], "brand icon.svg `sand` stop 2 · the shadow side"),
        brand_token("sandLight", "--db-sand-light", "highlight on the slope"),
        brand_token("sandDeep", "--db-sand-deep", "base and shadow"),

        # ---- ink ----------------------------------------------------------------------
        brand_token("ember", "--db-ember", "the eyes, accents and the full stop"),
        brand_token("emberHot", "--db-ember-hot", "the thinking state"),
        brand_token("emberDeep", "--db-ember-deep", "ember's shadow"),
        brand_token("cream", "--db-cream", "primary text"),
        brand_token("mute", "--db-mute", "the absence of state"),
        brand_token("blocked", "--db-blocked", "errors, and only errors"),

        # ---- the crest -----------------------------------------------------------------
        Token("--db-sun", ramps["sun"][0], "brand icon.svg `sun` stop 0 · the crest's light"),
        Token("--db-sun-deep", ramps["sun"][1], "brand icon.svg `sun` stop 1 · the crest's body"),

        # ---- derived ink and washes, every one a palette colour at an alpha ------------
        Token("--db-quiet", ramps["sand"][2], "the sand ramp's deep stop · 6.6:1 on night, 6.3:1 on the rail"),
        Token("--db-soft", wash(brand["cream"], 0.72), "cream 72 % · the scan-in-passing tier"),
        Token("--db-wash-hover", wash(ramps["sand"][0], 0.06), "sand 6 % · a hovered row"),
        Token("--db-wash-selected", wash(ramps["sand"][0], 0.14), "sand 14 % · the selected row"),
        Token("--db-wash-line", wash(ramps["sand"][0], 0.30), "sand 30 % · the selected row's hairline"),
        Token("--db-ember-wash", wash(brand["ember"], 0.07), "ember 7 % · a failure or notice field"),
        Token("--db-blocked-wash", wash(brand["blocked"], 0.10), "blocked 10 % · a refusal field"),
        Token("--db-focus", wash(brand["ember"], 0.55), "ember 55 % · the focus ring"),

        # ---- type ---------------------------------------------------------------------
        Token("--text-caption", f"{components['caption'].normalize():f}px",
              "Components.swift TypeScale.caption · the group heading the Mac draws at 10 pt"),
        swift("textMD", "--text-md", "labels"),
        swift("textLG", "--text-lg", "body"),
        swift("textXL", "--text-xl", "page titles"),
        swift("rosterName", "--text-roster-name", "a roster row's name"),
        swift("rosterMeta", "--text-roster-meta", "its preview and timestamp"),
        swift("chatHeaderTitle", "--text-header", "the chat header's one title line"),
        swift("chatBodyMacOS", "--text-chat-body", "the transcript's and composer's body"),
        swift("chatLineMacOS", "--line-body", "the transcript's line height"),

        # ---- radius -------------------------------------------------------------------
        swift("radiusCard", "--radius-card", "a card, a row"),
        swift("radiusControl", "--radius-control", "a control"),
        swift("radiusSmall", "--radius-small", "a chip"),
        swift("radiusBubble", "--radius-bubble", "a message bubble"),
        swift("radiusComposer", "--radius-composer", "the composer bar's own pill"),
        swift("radiusPicker", "--radius-picker", "the model picker above the composer"),

        # ---- geometry -----------------------------------------------------------------
        swift("sidebarDefault", "--sidebar-w", "the bot panel's default width"),
        swift("sidebarMax", "--sidebar-max", "its widest, and a pill's ceiling"),
        swift("sidebarInset", "--sidebar-inset", "the panel's own inset"),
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
        swift("composerHeight", "--composer-h", "the composer card's height"),
        swift("composerButton", "--composer-button", "a composer control's circle"),
        swift("composerTextMaxHeight", "--composer-text-max", "past this the field scrolls inside itself"),
        swift("conversationMeasure", "--measure", "the reading column"),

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
}


def local_tokens() -> list[Token]:
    return [Token(name, value, f"local · {reason}") for name, (value, reason) in LOCAL.items()]


# ---------------------------------------------------------------------------------------------
# Emitting and checking
# ---------------------------------------------------------------------------------------------

def emit() -> str:
    rows = tokens()
    width = max(len(row.name) for row in rows)
    lines = [":root {"]
    for row in rows:
        lines.append(f"  {row.name + ':':<{width + 1}} {row.value};   /* {row.source} */")
    lines.append("}")
    return "\n".join(lines)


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


def body_without_root(css: str) -> str:
    return css.replace(root_block(css), "", 1)


def check(css: str | None = None) -> list[str]:
    """Every way the stylesheet and the tokens can disagree, as sentences. Empty means they agree."""
    css = APP_CSS.read_text(encoding="utf-8") if css is None else css
    problems: list[str] = []
    rows = tokens()
    expected = {row.name: row.value for row in rows}
    have = declared(css)

    if not root_block(css):
        return ["app.css has no :root block"]

    for name, value in expected.items():
        if name not in have:
            problems.append(f"app.css does not declare {name} ({value})")
        elif have[name] != value:
            problems.append(f"app.css declares {name}: {have[name]}; the tokens say {value}")

    for name in have:
        if name not in expected:
            problems.append(f"app.css declares {name}, which no Swift token or brand file names")

    # No colour outside the palette, anywhere in the file — including a wash, whose RGB triple is
    # still a palette colour even though its alpha is not.
    palette = set(brand_colours().values())
    for ramp in icon_ramps().values():
        palette.update(ramp)
    palette.update({row.value for row in rows if row.value.startswith("#")})
    for number, line in enumerate(css.splitlines(), 1):
        for literal in COLOR_LITERAL.findall(line):
            if literal.upper() not in {value.upper() for value in palette}:
                problems.append(f"app.css:{number}: {literal} is not a palette colour")
        for r, g, b in RGBA.findall(line):
            literal = f"#{int(r):02X}{int(g):02X}{int(b):02X}"
            if literal not in palette:
                problems.append(f"app.css:{number}: rgb({r}, {g}, {b}) is not a palette colour")

    # Every token declared is used: a token nothing reads is a token that can drift unnoticed.
    # `:root` itself counts as a use, because `--rail: var(--sidebar-w)` is a real composition.
    for name in expected:
        if f"var({name})" not in css:
            problems.append(f"app.css never uses {name}")

    return problems


def main(argv: list[str]) -> int:
    if "--check" in argv:
        problems = check()
        if problems:
            print(f"web tokens: {len(problems)} problem(s)\n", file=sys.stderr)
            for problem in problems:
                print(f"  {problem}", file=sys.stderr)
            return 1
        print(f"web tokens: {len(tokens())} properties agree with the Swift tokens and the brand files")
        return 0
    print(emit())
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
