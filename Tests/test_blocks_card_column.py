"""Every card in a transcript is a content column, pinned at the source.

A card used to fill whatever the message column was — 960 pt of prose width — so on a wide window a
chart, a table or three numbers stretched with it and read as a poster rather than as part of the
answer. The first fix capped the `::card` block card alone (0.1.738), which left every other kind at
the window's width: a tool call, an approval, a task, a draft email, a gen-UI board and an A2UI
surface all still stretched. The issue came back looking like a regression because it had never been
fixed for them.

So the rule is one number and one modifier:

* **one number** — `CardMeasure.column` (720 pt) in `DuneKit`, the module both card renderers and
  both app shells already depend on. It is not a literal in a renderer, because a renderer that owns
  its own width is a renderer that can drift;
* **one modifier** — `View.cardColumn()` in `DuneUI`: `maxWidth`, never a fixed `width`, so a narrow
  window still gets the whole width and the phone's full-bleed card is unchanged;
* **every call site** — the Mac and the iPhone each wrap every card they draw in it, and a new card
  kind that skips the modifier fails this file;
* **the page caps the same card** — `.blk-card` carries `max-width: 46rem` and `width: 100%`.

Swift does not build on every host that runs this suite, so this file is the guard: it reads the
sources and the stylesheet and fails when a card is given a width of its own again.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
THE_MEASURE = ROOT / "Sources" / "DuneKit" / "CardMeasure.swift"
COMPONENTS = ROOT / "Sources" / "DuneUI" / "Components.swift"
TARGET = ROOT / "Sources" / "DuneCards"
VIEW = (TARGET / "BlocksView.swift").read_text(encoding="utf-8")
CARD_VIEW = (TARGET / "CardView.swift").read_text(encoding="utf-8")

MEASURE = THE_MEASURE.read_text(encoding="utf-8")
UI = COMPONENTS.read_text(encoding="utf-8")
MAC = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptRowView.swift").read_text(encoding="utf-8")
IOS = (ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift").read_text(encoding="utf-8")

APP_CSS = (ROOT / "duned" / "assets" / "web" / "app.css").read_text(encoding="utf-8")
DOC = (ROOT / "docs" / "BLOCKS.md").read_text(encoding="utf-8")

#: The two numbers the owner asked for, as the code must spell them.
PT = 720
REM = "46rem"

PREVIEWS = "// MARK: - Previews"


def rule(css: str, selector: str) -> str:
    """The declarations of one top-level rule, by selector.

    The stylesheet is plain CSS with no nesting, so `selector { … }` is unambiguous; a selector that
    matches nothing is a failure the caller states, not an empty string that quietly passes.
    """
    match = re.search(re.escape(selector) + r"\s*\{([^}]*)\}", css)
    assert match is not None, f"app.css has no `{selector}` rule"
    return match.group(1)


def transcript(source: str) -> str:
    """The drawing code of a transcript, without its previews — a preview cannot answer for it."""
    marker = source.find(PREVIEWS)
    return source if marker == -1 else source[:marker]


def blocks_card_body() -> str:
    """`BlocksCard`'s body — from its declaration to the next type in the file."""
    start = VIEW.index("public struct BlocksCard")
    end = VIEW.index("/// One block, drawn as its own type.", start)
    return VIEW[start:end]


def card_column_modifier() -> str:
    """`cardColumn()`'s own lines, so another `frame` in the file cannot answer for it."""
    start = UI.index("func cardColumn()")
    end = UI.index("}", UI.index("frame(maxWidth: CardMeasure.column", start))
    return UI[start:end]


class OneNumberInTheModuleBothSidesShare(unittest.TestCase):
    def test_the_column_is_declared_once_as_a_number(self) -> None:
        self.assertIn(f"public static let column: CGFloat = {PT}", MEASURE,
                      "CardMeasure must name the 720 pt column, not a renderer's literal")
        owners = [path.name
                  for path in (ROOT / "Sources").rglob("*.swift")
                  if re.search(rf"static let \w*[Ww]idth\w*: CGFloat = {PT}\b", path.read_text())
                  or re.search(rf"static let column\w*: CGFloat = {PT}\b", path.read_text())]
        self.assertEqual(owners, ["CardMeasure.swift"], "the column is defined in one place")

    def test_the_modifier_is_a_maximum_never_a_fixed_width(self) -> None:
        body = card_column_modifier()
        self.assertIn("frame(maxWidth: CardMeasure.column, alignment: .leading)", body,
                      "the column proposes 720 and keeps the message's left edge")
        self.assertNotIn("frame(width:", body, "a narrow window must still get the whole width")

    def test_duneui_can_see_the_shared_number(self) -> None:
        self.assertRegex(UI, r"(?m)^import DuneKit$",
                         "DuneUI reads CardMeasure from DuneKit, so it must import it")


class NoRendererSetsItsOwnWidth(unittest.TestCase):
    def test_the_block_card_has_no_width_of_its_own(self) -> None:
        # The column belongs to the transcript, not to one card kind: that is what let every other
        # kind drift to 960 pt while this one was capped. The card's own chain is padding → surface,
        # with no size in between; the `maxWidth` inside it belongs to a line of text, not the card.
        body = blocks_card_body()
        outer = body[body.index(".padding(12)"):body.index(".background(", body.index(".padding(12)"))]
        self.assertNotIn("frame(", outer, "the block card takes the column it is given")
        self.assertNotIn("aspectRatio", body, "a card is not a poster: no aspect ratio")
        self.assertNotIn(".frame(height:", body, "a card's height is its content's")

    def test_the_old_per_card_constant_is_gone(self) -> None:
        for source in TARGET.glob("*.swift"):
            self.assertNotIn("maximumWidth", source.read_text(encoding="utf-8"),
                             f"{source.name} reintroduced a card width of its own")

    def test_the_card_container_dispatch_is_still_one(self) -> None:
        self.assertIn("case .blocks:", CARD_VIEW)
        self.assertIn("BlocksCard(card: card, theme: theme, onSend: blockSend)", CARD_VIEW)
        owners = [path.name for path in TARGET.glob("*.swift") if "public struct BlocksCard" in path.read_text()]
        self.assertEqual(owners, ["BlocksView.swift"], "one card container, in one file")


class EveryCardBothAppsDrawIsInTheColumn(unittest.TestCase):
    """Each call site a transcript uses to draw a card, and the modifier that keeps it in the column."""

    def assert_calls_are_columns(self, app: str, source: str, openers: tuple[str, ...]) -> None:
        text = transcript(source)
        lines = text.splitlines()
        for opener in openers:
            with self.subTest(app=app, card=opener):
                sites = [index for index, line in enumerate(lines) if opener in line]
                self.assertTrue(sites, f"{app} no longer draws `{opener}`; update this guard")
                for index in sites:
                    window = "\n".join(lines[index:index + 9])
                    self.assertIn(".cardColumn()", window,
                                  f"{app}'s `{opener}` at line {index + 1} draws outside the column")

    def test_the_mac_wraps_every_card_it_draws(self) -> None:
        self.assert_calls_are_columns("macOS", MAC, (
            "CardView(model:",          # approval, task, draft-email, infographic, blocks
            "A2UISurfaceView(",
            "GenUICard(",
            "ToolCard(",
        ))

    def test_the_phone_wraps_every_card_it_draws(self) -> None:
        self.assert_calls_are_columns("iOS", IOS, (
            "CardView(model:",
            "A2UISurfaceView(",
            "GenUICard(",
            "MobileToolRow(",
        ))

    def test_a_transcript_card_is_not_a_full_width_panel(self) -> None:
        # The one way a card could still stretch: a site that pins it to the prose measure itself.
        for app, source in (("macOS", MAC), ("iOS", IOS)):
            for line in transcript(source).splitlines():
                if any(opener in line for opener in ("CardView(model:", "GenUICard(", "A2UISurfaceView(")):
                    self.assertNotIn("frame(width:", line, f"{app} fixes a card's width on its own line")


class ThePageCapsTheSameCard(unittest.TestCase):
    def test_the_web_card_is_a_capped_column(self) -> None:
        card = rule(APP_CSS, ".blk-card")
        self.assertIn(f"max-width: {REM}", card,
                      "the page's block card must cap at 46 rem")
        self.assertIn("width: 100%", card,
                      "and still take the whole width when the window is narrower")

    def test_the_spec_states_the_rule_for_every_card(self) -> None:
        self.assertIn("720 pt", DOC, "docs/BLOCKS.md states the column")
        self.assertIn("CardMeasure.column", DOC, "and names where the number lives")


if __name__ == "__main__":
    unittest.main()
