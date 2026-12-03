"""A phone gets a drawer, not a strip of bot chips above the conversation.

The narrow-screen block turned the rail into a horizontal strip along the top: the bot list sat above
the messages, the last chip was cut off at the edge, and the toggle that should have kept it out of the
way was inside the strip. And the composer laid the field, a mic, a model name and Send on one line,
which on a 390 pt screen is a centred placeholder over four cramped controls.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CSS = ROOT / "duned" / "assets" / "web" / "app.css"
MOD = ROOT / "duned" / "src" / "web" / "mod.rs"
ASSETS = ROOT / "duned" / "src" / "web" / "assets.rs"


def phone_block(css: str) -> str:
    """The last narrow-screen block — the one that wins."""
    at = css.rindex("@media (max-width: 720px)")
    return css[at : css.index("\n}\n", at)]


class TheRailIsADrawerOnAPhone(unittest.TestCase):
    def setUp(self) -> None:
        self.css = CSS.read_text()
        self.block = phone_block(self.css)

    def test_the_rail_is_off_canvas_until_asked_for(self) -> None:
        self.assertIn("position: fixed", self.block)
        self.assertIn("transform: translateX(-102%)", self.block)

    def test_opening_it_is_one_attribute(self) -> None:
        self.assertIn('.shell[data-drawer="open"] .rail { transform: none; }', self.block)
        self.assertIn('[data-drawer="open"] .main::before', self.block, "a backdrop makes the drawer dismissable")

    def test_the_bot_list_inside_it_is_vertical_again(self) -> None:
        self.assertIn(".rail .rows { flex-direction: column;", self.block)

    def test_the_way_back_to_the_bots_is_outside_the_drawer(self) -> None:
        self.assertIn('class="foot-btn drawer-btn"', MOD.read_text(),
                      "a drawer you cannot open from the page is a hidden bot list")
        # Both rules name the button the same way: `.foot-btn.drawer-btn` twice, or the desktop's
        # `display: none` outranks the phone's rule and the button never appears (it did not).
        self.assertIn(".drawer-btn { display: none; }", self.css,
                      "the button exists only where the drawer does")
        self.assertIn(".foot-btn.drawer-btn { display: inline-flex; }", self.block)

    def test_the_script_opens_and_closes_it(self) -> None:
        js = ASSETS.read_text()
        self.assertIn('shell.setAttribute("data-drawer"', js)
        self.assertIn('event.key === "Escape"', js, "a phone keyboard is not the only way out")
        self.assertIn("event.stopPropagation();", js,
                      "the button's own press reaches the outside-click listener and closes what it opened")


class TheComposerIsAColumnOnAPhone(unittest.TestCase):
    def setUp(self) -> None:
        self.block = phone_block(CSS.read_text())

    def test_the_field_takes_its_own_line(self) -> None:
        self.assertIn("flex: 1 1 100%", self.block)
        self.assertIn("text-align: left", self.block, "a centred placeholder over four controls is not a field")

    def test_the_model_pill_is_its_glyph_on_a_phone(self) -> None:
        # A `provider/model` path cannot be read at 390 pt; the name lives in the title and the menu.
        self.assertIn(".composer-row .model-pill .model-name,", self.block)
        self.assertIn("border-radius: 50%", self.block)

    def test_send_keeps_its_place(self) -> None:
        self.assertIn(".composer-row .send { order: 3; flex: none; margin-left: auto; }", self.block)


if __name__ == "__main__":
    unittest.main()


def test_the_folded_rail_stacks_its_floor():
    """Three controls across a 72 pt strip : the toggle was clipped by the rail's own edge."""
    css = (ROOT / "duned" / "assets" / "web" / "app.css").read_text(encoding="utf-8")
    start = css.index('.shell[data-rail="folded"] .railfoot {')
    block = css[start:css.index("}", start)]
    assert "flex-direction: column" in block, "the folded floor is still a row, so the third control clips"
    assert ".foot-btn.spacer { margin-left: 0; }" in css, "the spacer still pushes the toggle out of the strip"
