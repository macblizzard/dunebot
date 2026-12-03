"""Three web controls that took more room than their job: the pill, its picker, and the editors.

The owner's screenshots, 2026-12-04:

* **the desktop model pill** measured like a banner beside the field — the strongest thing on the
  row. It is a compact chip now: a small cpu glyph, the short model name, a tiny chevron, capped at
  180 px on wide screens and never taller than the send arrow; no outline, muted until hover/focus;
* **the picker** was a big modal with a full-width `Use`. It is a popover anchored to the pill:
  one dense row per model (radio + name + one-line note), the current row checked, a search field
  only past eight models, and an ordinary primary button in the footer. It is bounded by the
  viewport in both axes and scrolls inside itself, and the phone pins it to the viewport;
* **the settings editors** put a ~320 px textarea in a right-hand column while the page sat empty.
  Every Settings row that draws an editor now stacks its label over a textarea that fills the
  content column to 46 rem, with a nine-line floor that grows.

Source guards, because the Rust/Swift halves do not build on every host: the rendered markup is
pinned in `duned/src/web/tests.rs`, the CSS and the one client script are pinned here.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CSS = (ROOT / "duned" / "assets" / "web" / "app.css").read_text(encoding="utf-8")
MOD = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
PANEL = (ROOT / "duned" / "src" / "web" / "panel.rs").read_text(encoding="utf-8")
DEFAULTS = (ROOT / "duned" / "src" / "web" / "defaults.rs").read_text(encoding="utf-8")
JS = (ROOT / "duned" / "src" / "web" / "assets.rs").read_text(encoding="utf-8")
COMPOSER = MOD[MOD.index("fn composer_markup("):MOD.index("/// One message, as the Mac draws it.")]


def rule(selector: str) -> str:
    """One top-level rule's declarations; a missing selector is a failure, not an empty pass."""
    match = re.search(re.escape(selector) + r"\s*\{([^}]*)\}", CSS)
    assert match is not None, f"app.css has no `{selector}` rule"
    return match.group(1)


def phone_block() -> str:
    at = CSS.rindex("@media (max-width: 720px)")
    return CSS[at:CSS.index("\n}\n", at)]


class ThePillIsACompactChip(unittest.TestCase):
    def test_it_is_capped_on_wide_screens(self) -> None:
        pill = rule(".model-pill")
        self.assertIn("max-width: 180px", pill,
                      "the pill keeps a chip's ceiling instead of taking the row")
        width = int(re.search(r"max-width:\s*(\d+)px", pill).group(1))
        self.assertGreaterEqual(width, 150, "a pill narrower than its name is a mystery")
        self.assertLessEqual(width, 200, "a pill wider than 200 px is the banner again")

    def test_it_is_no_taller_than_the_send_arrow_and_has_no_outline(self) -> None:
        summary = rule(".model-pill > summary")
        self.assertIn("height: var(--composer-button)", summary)
        self.assertIn("border: 0", summary)
        self.assertNotIn("outline:", summary)

    def test_it_is_muted_until_hovered_or_focused(self) -> None:
        summary = rule(".model-pill > summary")
        self.assertIn("background: transparent", summary)
        self.assertIn("color: var(--db-text-muted)", summary)
        hover = CSS[CSS.index(".model-pill > summary:hover"):]
        hover = hover[:hover.index("}")]
        self.assertIn("var(--db-text-primary)", hover)
        self.assertIn("var(--db-surface-raised)", hover)

    def test_the_name_truncates_inside_the_chip(self) -> None:
        name = rule(".model-pill .model-name")
        for part in ("min-width: 0", "overflow: hidden", "text-overflow: ellipsis",
                     "white-space: nowrap"):
            self.assertIn(part, name)
        self.assertIn("--composer-button)", rule(".model-pill > summary"),
                      "the pill is the send button's height so the row cannot jump")

    def test_the_accessibility_label_survives(self) -> None:
        self.assertIn("aria-label=(format!(\"Model: {selected_label}. Opens this bot's model picker.\"))",
                      COMPOSER)
        self.assertIn("title=(format!(\"Model: {selected_label}\"))", COMPOSER)


class ThePickerIsAPopoverOfDenseRows(unittest.TestCase):
    def test_one_dense_row_per_model_with_a_note(self) -> None:
        self.assertIn('@for (id, label, note, current) in &rows', COMPOSER)
        self.assertIn('label class="model-option" data-model-option', COMPOSER)
        self.assertIn('input type="radio" name="model" value=(id) form="model-form"', COMPOSER)
        self.assertIn('checked[*current]', COMPOSER)
        self.assertIn('span class="model-option-name" { (label) }', COMPOSER)
        self.assertIn('span class="model-option-note"', COMPOSER)
        self.assertIn('span class="model-option-current" { "Current" }', COMPOSER,
                      "the current one is marked, not merely pre-checked")
        self.assertNotIn('select id="model-select"', COMPOSER,
                         "the listbox that made a modal is gone")

    def test_the_search_field_only_appears_past_eight_models(self) -> None:
        self.assertIn("let searchable = rows.len() > 8;", COMPOSER)
        self.assertIn("@if searchable", COMPOSER)
        self.assertIn('input type="search" class="model-search"', COMPOSER)
        self.assertIn("data-model-search", COMPOSER)
        # …and the field really filters, by the row's name and its note.
        self.assertIn('field.hasAttribute("data-model-search")', JS)
        self.assertIn('[data-model-option]', JS)
        self.assertIn("data-search", COMPOSER)

    def test_the_action_is_an_ordinary_button_in_the_footer(self) -> None:
        self.assertIn('div class="model-menu-foot"', COMPOSER)
        self.assertIn('button type="submit" form="model-form" class="button small"', COMPOSER)
        footer = rule(".model-menu-foot .button")
        self.assertIn("width: auto", footer, "not the full-width slab")
        self.assertIn("padding: 6px 12px", footer)

    def test_it_cannot_overflow_the_viewport(self) -> None:
        menu = rule(".model-menu")
        self.assertIn("width: min(360px, calc(100vw - 24px))", menu)
        self.assertIn("max-width: calc(100vw - 24px)", menu)
        self.assertIn("max-height: min(60vh, 420px)", menu)
        self.assertIn("overflow-y: auto", rule(".model-list"),
                      "a long list scrolls inside the popover, not off the screen")
        phone = phone_block()
        self.assertIn("position: fixed", phone[phone.index(".model-menu {"):],
                      "on a phone the popover is pinned to the viewport")
        fixed = phone[phone.index(".model-menu {"):]
        fixed = fixed[:fixed.index("}")]
        self.assertIn("left: 12px", fixed)
        self.assertIn("right: 12px", fixed)
        self.assertIn("max-height", fixed)

    def test_it_closes_on_escape_and_an_outside_press(self) -> None:
        self.assertIn('event.key !== "Escape"', JS)
        self.assertIn('open[i].removeAttribute("open")', JS)
        self.assertIn("!open[i].contains(event.target)", JS)


class TheSettingsEditorsUseThePage(unittest.TestCase):
    def test_the_label_sits_above_a_content_column_textarea(self) -> None:
        row = rule(".settings-row:has(textarea)")
        self.assertIn("flex-direction: column", row)
        self.assertIn("align-items: stretch", row)
        control = rule(".settings-row:has(textarea) .settings-control.wide")
        self.assertIn("max-width: 46rem", control,
                      "the same measure the block cards use")
        self.assertIn("width: 100%", control)

    def test_the_textarea_has_a_nine_line_floor_and_grows(self) -> None:
        area = rule(".panel-form textarea")
        self.assertIn("min-height: 180px", area, "about nine lines at 13 px / 1.4")
        self.assertIn("max-height: none", area, "the old 200 px cap is gone")
        self.assertIn("resize: vertical", rule(".panel-form textarea, .panel-form select"))

    def test_the_save_button_is_right_sized_beneath_it(self) -> None:
        self.assertIn("align-self: flex-start", rule(".panel-form .button.small"))
        self.assertIn("align-self: flex-start", rule(".settings-row:has(textarea) .panel-form .button"))

    def test_every_settings_editor_has_that_one_shape(self) -> None:
        # The shape is selector-driven, so a textarea added to any Settings row inherits it; the
        # four the owner named (Notes, Soul, and the two instruction documents) are all rows.
        self.assertGreaterEqual(PANEL.count('class="settings-row"'), 4,
                                "the bot panel's editor rows are gone")
        self.assertEqual(PANEL.count('textarea name="text"'), 4,
                         "Notes, Soul, the instruction documents and Memory share one editor")
        self.assertGreaterEqual(PANEL.count('class="panel-form"'), 4,
                                "each editor is the same little form")
        # The default soul on Settings draws the same editor through the same row shape.
        self.assertIn('div class="settings-row"', DEFAULTS)
        self.assertIn('textarea name="text" rows="8"', DEFAULTS)
        self.assertIn("panel-form", DEFAULTS)
        # No editor sets its own width: the column is the column's job.
        self.assertNotIn('style="width', PANEL)

    def test_the_script_grows_an_editor_as_it_is_typed(self) -> None:
        self.assertIn('document.querySelectorAll(".settings-row textarea")', JS)
        self.assertIn("Math.max(area.scrollHeight + 2, 180)", JS)


if __name__ == "__main__":
    unittest.main()
