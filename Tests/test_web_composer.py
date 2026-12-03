"""Phase 3 and Phase 4: the composer the Mac draws, and the transcript it draws.

`docs/WEB_PARITY.md` says the composer is **one row** — attach, the model as a pill, the field, the
context counter inside the composer at the right, the send arrow — and that the transcript has no
assistant bubble, an action row on each message, the "Show full message · N more lines" fold, and
block tones on palette steps. The Rust tests in `duned/src/web/tests.rs` exercise the rendered
markup; this file pins the parts a reader can check without a daemon: the source of the markup, the
one client script, and the stylesheet.

What each guard is worth:

* **one row** — a second row for the model is the shape the owner rejected twice (a `MODEL` caption
  above the field, then a `Use` button beside it); the order of the five controls is the Mac's;
* **the pill carries the model** — `provider/model` from the catalogue, else the driver, never the
  word "Model";
* **Enter sends, Shift+Enter breaks the line** — the one keyboard contract both apps share, and the
  script is the only place it can live (a textarea does not submit on Enter);
* **the counter is `used/window`** — the host's newest-turn occupancy and the model's own window,
  `0/1M` before a turn, no `+N` tail and no lifetime total on the row;
* **no bubble around the answer** — the assistant is the page's text; only the owner's message is a
  bubble;
* **an action row that is real** — Copy and Reply are verbs a browser can perform; React posts the
  host's own reaction route, and Read is drawn `hidden` until the script finds `speechSynthesis`;
* **the long-message fold** — the Mac's three thresholds and its exact wording, in a `<details>` so
  it works with the script refused;
* **block tones** — every layer tone is a palette step, never a new colour.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
MOD = WEB / "mod.rs"
ASSETS = WEB / "assets.rs"
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"
BLOCKS_JS = ROOT / "duned" / "assets" / "web" / "blocks.js"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with `//` comments stripped: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


RAW = read(MOD)
MODULE = code(RAW)
JS = read(ASSETS)
CSS = read(APP_CSS)

#: `composer_markup` is its own function; a guard over the whole module would match the settings
#: page or the roster and call it the composer. The slices are taken from the raw source (the doc
#: comments are the boundaries) and then stripped of their own comments.
COMPOSER = code(RAW[RAW.index("fn composer_markup("):RAW.index("/// One message, as the Mac draws it.")])
#: …and the message row is `message_markup` plus its clamp.
MESSAGE = code(RAW[RAW.index("fn message_markup("):RAW.index("/// What a reply's block markers reduce to")])


def block(css: str, selector: str) -> str:
    """The body of the first rule whose selector is exactly `selector` (or starts it)."""
    at = css.find(selector + " {")
    assert at >= 0, f"app.css has no `{selector}` rule"
    end = css.index("}", at)
    return css[at:end]


def composer_row() -> str:
    """The `composer-row` markup, from its opening div to the shelf below it."""
    at = COMPOSER.index('div class="composer-row"')
    return COMPOSER[at:COMPOSER.index("@if !shelf.is_empty()", at)]


class TheComposerIsOneRow(unittest.TestCase):
    def test_the_five_controls_are_in_the_macs_order_on_one_row(self) -> None:
        row = composer_row()
        order = ['class="attach"', 'class="model-pill"', 'name="text"',
                 'id="session-tokens"', 'class="send"']
        positions = [row.find(needle) for needle in order]
        for needle, at in zip(order, positions):
            self.assertGreaterEqual(at, 0, f"{needle} is not on the composer row")
        self.assertEqual(positions, sorted(positions),
                         "attach, pill, field, counter, send — the Mac's order on one baseline")
        self.assertEqual(COMPOSER.count('class="composer-row"'), 1, "one row, not two")

    def test_the_session_line_is_gone(self) -> None:
        self.assertNotIn("session-line", COMPOSER)
        self.assertNotIn("session-line", CSS)
        self.assertNotIn("model-label", COMPOSER)
        self.assertNotIn("Set a model, then Use", COMPOSER)

    def test_the_counter_is_inside_the_composer_at_its_right(self) -> None:
        row = composer_row()
        send = row.index('class="send"')
        tokens = row.index('id="session-tokens"')
        self.assertLess(tokens, send, "the gauge sits before the send arrow, inside the card")
        rule = block(CSS, ".composer-row .tokens")
        self.assertIn("text-align: right", rule)
        self.assertIn("tabular-nums", rule)

    def test_the_composer_is_a_card_at_the_macs_measure(self) -> None:
        row = block(CSS, ".composer-row")
        self.assertIn("min-height: var(--composer-h)", row, "Geometry.composerHeight")
        self.assertIn("border-radius: var(--radius-composer)", row, "Tokens.radiusComposer")
        self.assertIn("padding: 6px 8px 8px", row, "the Mac's card padding: 6 top, 8 sides, 8 bottom")
        self.assertIn("var(--composer-button)", block(CSS, ".composer-row .send"),
                      "the send arrow is Geometry.composerButton")
        self.assertIn("var(--composer-text-max)", block(CSS, ".composer-row textarea"),
                      "the field stops at Geometry.composerTextMaxHeight")
        self.assertIn("var(--text-chat-body)", block(CSS, ".composer-row textarea"),
                      "the field is Tokens.chatBodyMacOS on TypeScale.chatLine")


class ThePillCarriesTheModel(unittest.TestCase):
    def test_the_pill_names_provider_and_model_else_the_driver(self) -> None:
        self.assertIn("let selected_label", COMPOSER)
        self.assertIn("options.iter().find(|(option, _)| option == id)", COMPOSER)
        self.assertIn("unwrap_or_else(|| catalogue.driver.clone())", COMPOSER)
        self.assertIn('class="model-name" { (selected_label) }', COMPOSER)
        self.assertIn("data-model=(selected_label.clone())", COMPOSER)

    def test_the_model_form_is_still_a_plain_post_and_the_rows_are_the_control(self) -> None:
        self.assertIn('form id="model-form" method="post" action={ "/app/bots/" (bot) "/model" }', COMPOSER)
        self.assertIn('type="radio" name="model" value=(id) form="model-form"', COMPOSER)
        self.assertIn('checked[*current]', COMPOSER)
        self.assertIn('button type="submit" form="model-form" class="button small"', COMPOSER)
        self.assertIn('"Use"', COMPOSER)
        # The two forms are siblings: HTML forbids one form inside another, so the controls name the
        # model form with `form=` and the message form owns its own field and arrow.
        self.assertIn('form id="model-form"', COMPOSER)
        self.assertIn('form id="composer"', COMPOSER)
        self.assertNotIn("<script", COMPOSER, "no inline script: the CSP is script-src 'self'")

    def test_the_pill_opens_the_choice_without_script(self) -> None:
        self.assertIn('details class="model-pill"', COMPOSER)
        self.assertIn("summary title=", COMPOSER)
        self.assertIn('form="model-form"', COMPOSER, "the radios and Use post the model form")


class EnterSendsAndShiftEnterIsANewline(unittest.TestCase):
    def test_the_script_holds_the_keyboard_contract(self) -> None:
        self.assertIn('event.key === "Enter" && !event.shiftKey && !event.isComposing', JS)
        self.assertIn("event.preventDefault()", JS)
        self.assertIn("composer.requestSubmit()", JS, "Enter submits the message form")
        # Shift+Enter is the browser's own newline: nothing here intercepts it.
        self.assertNotIn('event.key === "Enter" && event.shiftKey', JS)

    def test_the_field_grows_to_the_macs_ceiling_not_the_viewport(self) -> None:
        self.assertIn('getPropertyValue("--composer-text-max")', JS)
        self.assertNotIn("window.innerHeight * 0.4", JS)


class TheCounterIsUsedOfWindow(unittest.TestCase):
    def test_the_server_prints_the_pair_and_nothing_else(self) -> None:
        self.assertIn('format!("{}/{}", count_short(used), count_short(limit as i64))', MODULE)
        self.assertIn("data-window=(window.unwrap_or(0))", COMPOSER)
        self.assertIn("None => count_short(used)", COMPOSER, "no invented denominator")
        self.assertNotIn("+", COMPOSER.split("let gauge =")[1].split("let gauge_title")[0],
                         "no `+N` turn tail on the row")

    def test_the_stream_moves_the_gauge_with_the_hosts_numbers(self) -> None:
        self.assertIn("setContext(event.usage.context_used, event.usage.context_max)", JS)
        self.assertIn("shortCount(used) + \"/\" + shortCount(limit)", JS)


class TheTranscriptIsTheMacs(unittest.TestCase):
    def test_the_answer_has_no_bubble_and_the_owner_does(self) -> None:
        self.assertIn('let shape = if role == "user" { "bubble" } else { "body" };', MESSAGE)
        body_rule = block(CSS, ".msg .body")
        self.assertNotIn("background:", body_rule, "the answer is text on the page, not a card")
        self.assertIn("var(--text-chat-body)", body_rule)
        self.assertIn("var(--line-body)", body_rule)
        bubble = block(CSS, ".msg .bubble")
        self.assertIn("border-radius: var(--radius-bubble)", bubble)
        self.assertIn("background:", bubble)

    def test_every_message_carries_an_action_row_that_works(self) -> None:
        self.assertIn('class="actions" role="group" aria-label="Message actions"', MESSAGE)
        self.assertIn('data-action="copy"', MESSAGE)
        self.assertIn('data-action="reply"', MESSAGE)
        # React posts the host's own reaction route, and the picker opens with the script refused.
        self.assertIn('details class="react"', MESSAGE)
        self.assertIn('action={ "/app/bots/" (bot) "/react" }', MESSAGE)
        # Read aloud is drawn, but `hidden` until the script finds `speechSynthesis`.
        self.assertIn('data-action="speak"', MESSAGE)
        self.assertIn("hidden[true]", MESSAGE)
        # Both verbs are really run by the page's script.
        self.assertIn('button.getAttribute("data-action") === "copy"', JS)
        self.assertIn("navigator.clipboard.writeText", JS)
        self.assertIn("copyText(words)", JS)
        self.assertIn('button.getAttribute("data-action") === "reply"', JS)
        self.assertIn("document.querySelector('#composer textarea')", JS)

    def test_a_long_body_is_clamped_with_the_macs_numbers_and_words(self) -> None:
        self.assertIn("const CLAMP_LINES: usize = 50;", MODULE)
        self.assertIn("const CLAMP_CHARS: usize = 4_000;", MODULE)
        self.assertIn("const CLAMP_SPANS: usize = 40;", MODULE)
        self.assertIn('"Show full message · {n} more lines"', MESSAGE)
        self.assertIn('1 => "Show full message · 1 more line"', MESSAGE)
        self.assertIn('0 => "Show full message"', MESSAGE)
        self.assertIn('class="long"', MESSAGE)
        self.assertIn('span class="less" { "Show less" }', MESSAGE)
        # The fold is a `<details>`: it opens with the page's script refused.
        self.assertNotIn("expandLong", JS)
        # …and the preview steps aside once it is open.
        self.assertIn(".msg:has(> .long[open]) > .preview { display: none; }", CSS)
        self.assertIn(".long[open] > summary .show { display: none; }", CSS)


class BlockTonesArePaletteSteps(unittest.TestCase):
    TONES = ("blue", "green", "violet", "amber", "accent", "grey")

    def test_every_layer_tone_is_a_palette_step(self) -> None:
        for tone in self.TONES:
            rule = block(CSS, f".blk-layer.{tone}")
            self.assertIn("var(--db-", rule, f".blk-layer.{tone} is not a palette step")
            self.assertNotRegex(rule, r"#[0-9A-Fa-f]{3,8}", f".blk-layer.{tone} names a colour directly")
        self.assertIn('"blk-layer " + text(layer.tone || "grey")', read(BLOCKS_JS))

    def test_callout_badges_and_chips_are_palette_too(self) -> None:
        for selector in (".blk-callout.info", ".blk-callout.warn", ".blk-callout.tip",
                         ".blk-badge.good", ".blk-badge.warn", ".blk-chip.accent"):
            rule = block(CSS, selector)
            self.assertIn("var(--db-", rule, f"{selector} is not a palette step")
        self.assertNotIn("rgb(77, 155, 255)", CSS, "the web page carries no theme colour")


if __name__ == "__main__":
    unittest.main()
