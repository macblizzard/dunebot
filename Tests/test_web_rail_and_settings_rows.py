"""The web rail's toggle, and a settings row that does not crush its own sentence.

Two bugs the browser showed and the suite could not:

* the toggle's form sent `folded` while the route compares against `rail::COLLAPSED` ("collapsed"), so
  every press wrote `open` and the sidebar never folded;
* `.settings-control` was `flex: none`, so the wide palette list squeezed the description beside it to
  one word per line — the row must wrap and the text keeps a floor.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MOD = ROOT / "duned" / "src" / "web" / "mod.rs"
RAIL = ROOT / "duned" / "src" / "web" / "rail.rs"
CSS = ROOT / "duned" / "assets" / "web" / "app.css"


class TheToggleSendsTheValueTheRouteReads(unittest.TestCase):
    def test_the_form_uses_the_cookie_value_not_a_second_spelling(self) -> None:
        markup = MOD.read_text()
        self.assertIn('name="fold" value=(if folded { "open" } else { rail::COLLAPSED })', markup,
                      "a literal here is how 'folded' and 'collapsed' drifted apart")
        self.assertNotIn('value=(if folded { "open" } else { "folded" })', markup)

    def test_the_route_compares_against_the_same_constant(self) -> None:
        rail = RAIL.read_text()
        self.assertIn('pub const COLLAPSED: &str = "collapsed";', rail)
        self.assertIn('form.get("fold").map(String::as_str) == Some(rail::COLLAPSED)', MOD.read_text())


class ASettingsRowWraps(unittest.TestCase):
    def setUp(self) -> None:
        self.css = CSS.read_text()

    def test_the_control_may_grow_so_the_text_keeps_a_floor(self) -> None:
        self.assertIn(".settings-text { flex: 1 1 260px;", self.css,
                      "a control wider than the text squeezes it to one word per line")
        self.assertNotIn(".settings-control { flex: none; }", self.css)

    def test_the_row_wraps(self) -> None:
        block = self.css[self.css.index(".settings-row {") : self.css.index(".settings-note {")]
        self.assertIn("flex-wrap: wrap", block)

    def test_the_palette_list_takes_its_own_row(self) -> None:
        self.assertIn(".settings-row:has(.theme-form) .settings-control", self.css)


if __name__ == "__main__":
    unittest.main()
