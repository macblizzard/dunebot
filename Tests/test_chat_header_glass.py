"""The chat header is faded glass: the transcript scrolls under it and dissolves at the top.

The owner's reference was a phone chat whose top section is a translucent, blurred gradient
fading into the messages beneath it, with the controls floating as glass pills — no hard-edged
bar. The web chat already had the floating pill; what it lacked was the glass. These guards pin
the mechanism, because each piece is one a tidy-up could remove while the page still "looks
fine" in a still screenshot:

* **the header floats over the port** — pulled back by its own height, and the scroll port pays
  that height back as top padding, so the first row starts below the pill and only passes under
  the glass once the reader scrolls it there;
* **the glass fades, it does not end** — a translucent canvas tint over a backdrop blur, masked
  by a gradient so the blur dissolves below the header instead of cutting a message in half;
* **the glass is not a lid** — the layer and the header around the pill take no pointer events,
  only the controls do, so text under the fade stays selectable and clickable;
* **no blur, no competition** — where `backdrop-filter` is unsupported the tint stays
  near-opaque behind the pill, so a message can never fight the bot's name for the same pixels;
* **the palette still owns the colour** — the tint is the canvas role through `color-mix`, not a
  new hex, so every theme gets its own glass (`test_web_tokens.py` holds the wider rule).
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CSS = ROOT / "duned" / "assets" / "web" / "app.css"


def read(path: Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def block(css: str, selector: str) -> str:
    """The body of the first rule whose selector is exactly `selector`."""
    at = css.find(selector + " {")
    assert at >= 0, f"app.css has no `{selector}` rule"
    return css[at : css.index("}", at)]


CSS_TEXT = read(CSS)


class TheHeaderFloatsOverTheTranscript(unittest.TestCase):
    def test_the_header_is_pulled_back_over_the_port(self) -> None:
        head = block(CSS_TEXT, ".chat-head")
        self.assertIn("margin-bottom: calc(-1 * var(--header-h));", head,
                      "the header no longer floats over the transcript")
        self.assertIn("pointer-events: none;", head,
                      "the glass header would lid the transcript it floats over")

    def test_the_port_pays_the_headers_height_back(self) -> None:
        port = block(CSS_TEXT, ".chat-body")
        self.assertIn("padding-top: var(--header-h);", port,
                      "the first row would start under the pill")
        self.assertIn("scroll-padding-top: calc(var(--header-h) + 10px);", port,
                      "a jump to a row would land beneath the header")

    def test_only_the_controls_are_clickable(self) -> None:
        controls = block(CSS_TEXT, ".chat-head > *")
        self.assertIn("pointer-events: auto;", controls,
                      "the pill and the room menu must stay clickable over the glass")


class TheGlassFadesInsteadOfEnding(unittest.TestCase):
    def test_the_layer_blurs_and_masks_to_nothing(self) -> None:
        glass = block(CSS_TEXT, ".chat-head::before")
        self.assertIn("backdrop-filter: blur(16px) saturate(1.5);", glass)
        self.assertIn("-webkit-backdrop-filter: blur(16px) saturate(1.5);", glass,
                      "Safari still wants the prefixed spelling")
        self.assertIn(
            "mask-image: linear-gradient(to bottom, black calc(100% - 36px), transparent);",
            glass, "the blur would end in a hard edge below the header")
        self.assertIn("pointer-events: none;", glass,
                      "the fade strip would swallow clicks meant for the transcript")

    def test_the_tint_is_the_canvas_role_not_a_new_colour(self) -> None:
        glass = block(CSS_TEXT, ".chat-head::before")
        self.assertIn("color-mix(in srgb, var(--db-canvas) 78%, transparent)", glass,
                      "every theme must get its own glass from its own canvas")

    def test_the_pill_is_glass_too(self) -> None:
        pill = block(CSS_TEXT, ".bot-pill")
        self.assertIn("background: color-mix(in srgb, var(--db-surface) 72%, transparent);",
                      pill, "the pill went back to a solid chip in a bar")
        self.assertIn("backdrop-filter: blur(16px) saturate(1.5);", pill)


class WithoutBlurTheTintCarriesIt(unittest.TestCase):
    def test_the_fallback_stays_near_opaque_behind_the_pill(self) -> None:
        self.assertIn(
            "@supports not ((backdrop-filter: blur(1px)) or "
            "(-webkit-backdrop-filter: blur(1px)))",
            CSS_TEXT, "a browser without backdrop-filter gets no fallback")
        fallback = CSS_TEXT[CSS_TEXT.index("@supports not ((backdrop-filter"):]
        self.assertIn("color-mix(in srgb, var(--db-canvas) 96%, transparent)", fallback,
                      "an unblurred message would compete with the bot's name")
        self.assertIn(".bot-pill { background: var(--db-surface); }", fallback,
                      "the pill stays solid where there is no blur to read it through")
