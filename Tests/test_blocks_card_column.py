"""A block card is a content column, pinned at the source.

A card used to fill whatever the message column was — 960 pt of prose width — so on a wide window a
chart, a table or three numbers stretched with it and read as a poster rather than as part of the
answer. The fix is a maximum width, not an aspect ratio: the card stops growing at 720 pt on the Mac
and the iPhone and 46 rem on the page, and takes the whole width when the window is narrower.

This file is the guard on that, because Swift does not build on every host that runs this suite:

* **the cap is in the one container both apps draw.** `BlocksCard` is the block-card container for
  macOS and iOS alike (`CardView` reaches it for the `blocks` kind, and neither app may carry a
  renderer of its own), so the cap, the left alignment and the "no fixed height" rule are checked
  there, once, and shown to reach both apps.
* **the page caps the same card.** `.blk-card` carries `max-width: 46rem` and `width: 100%`, so a
  narrow window still gets the full width and the phone's full-bleed card is unchanged.
* **overflow stays inside the card.** A table scrolls sideways instead of widening the card; a
  picture is bounded by `max-width` and keeps its aspect; the small atoms wrap.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TARGET = ROOT / "Sources" / "DuneCards"

VIEW = (TARGET / "BlocksView.swift").read_text(encoding="utf-8")
DATA = (TARGET / "BlocksData.swift").read_text(encoding="utf-8")
ATOMS = (TARGET / "BlocksAtoms.swift").read_text(encoding="utf-8")
TALK = (TARGET / "BlocksTalk.swift").read_text(encoding="utf-8")
CARD_VIEW = (TARGET / "CardView.swift").read_text(encoding="utf-8")

MAC = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptRowView.swift").read_text(encoding="utf-8")
IOS = (ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift").read_text(encoding="utf-8")

APP_CSS = (ROOT / "duned" / "assets" / "web" / "app.css").read_text(encoding="utf-8")
DOC = (ROOT / "docs" / "BLOCKS.md").read_text(encoding="utf-8")

#: The two numbers the owner asked for, as the code must spell them.
PT = 720
REM = "46rem"


def rule(css: str, selector: str) -> str:
    """The declarations of one top-level rule, by selector.

    The stylesheet is plain CSS with no nesting, so `selector { … }` is unambiguous; a selector that
    matches nothing is a failure the caller states, not an empty string that quietly passes.
    """
    match = re.search(re.escape(selector) + r"\s*\{([^}]*)\}", css)
    assert match is not None, f"app.css has no `{selector}` rule"
    return match.group(1)


def blocks_card_body() -> str:
    """`BlocksCard`'s body — from its declaration to the next type in the file."""
    start = VIEW.index("public struct BlocksCard")
    end = VIEW.index("/// One block, drawn as its own type.", start)
    return VIEW[start:end]


def table_view() -> str:
    """`BlocksTableView` only, so a `ScrollView` elsewhere in the file cannot answer for it."""
    start = DATA.index("struct BlocksTableView")
    end = DATA.index("struct BlocksListView", start)
    return DATA[start:end]


def picture_view() -> str:
    start = ATOMS.index("struct BlocksPicture")
    return ATOMS[start:]


class TheCapIsInTheOneContainerBothAppsDraw(unittest.TestCase):
    def test_the_card_declares_the_cap_as_a_number(self) -> None:
        self.assertIn(f"public static let maximumWidth: CGFloat = {PT}", VIEW,
                      "BlocksCard must name the 720 pt column as a constant, not a literal in a frame")

    def test_the_card_container_uses_it_as_a_maximum_never_a_fixed_width(self) -> None:
        body = blocks_card_body()
        self.assertIn(".frame(maxWidth: Self.maximumWidth, alignment: .leading)", body,
                      "the card container must be capped *and* left-aligned on the message's edge")
        # A fixed width would set a card's size instead of bounding it: a narrow window must still
        # get the whole width, which is the phone's full-bleed card.
        self.assertNotIn(".frame(width:", body, "the card's width is proposed, never fixed")

    def test_both_apps_reach_that_one_container(self) -> None:
        # `BlocksCard` is the only block-card container, `CardView` dispatches `.blocks` to it, and
        # both apps draw cards through `CardView` — so one cap covers macOS and iOS and neither app
        # can drift with a container of its own.
        self.assertIn("case .blocks:", CARD_VIEW)
        self.assertIn("BlocksCard(card: card, theme: theme, onSend: blockSend)", CARD_VIEW)
        owners = [path.name for path in TARGET.glob("*.swift") if "public struct BlocksCard" in path.read_text()]
        self.assertEqual(owners, ["BlocksView.swift"], "one card container, in one file")
        for name, app in (("macOS", MAC), ("iOS", IOS)):
            with self.subTest(app=name):
                self.assertIn("CardView(model: model, theme: cardTheme)", app)
                self.assertNotIn("BlocksCard", app, f"{name} grew a container of its own")

    def test_a_card_has_no_fixed_height_and_no_aspect_ratio(self) -> None:
        body = blocks_card_body()
        self.assertNotIn(".frame(height:", body, "a card's height is its content's, never a number")
        self.assertNotIn("aspectRatio", body, "a card is not a poster: no aspect ratio")
        self.assertNotIn("fixedSize(horizontal: true", body)

    def test_no_renderer_sets_a_height_on_the_card_itself(self) -> None:
        # Blocks may set a height on an *element* (a bar's track, a chart's plot); nothing may set
        # one on `BlocksCard`, which is the container this column is about.
        for source in TARGET.glob("Blocks*.swift"):
            text = source.read_text(encoding="utf-8")
            for match in re.finditer(r"BlocksCard\([^)]*\)\s*\n\s*\.frame\(height:", text):
                self.fail(f"{source.name} fixes the card's height: {match.group(0)!r}")


class ThePageCapsTheSameCard(unittest.TestCase):
    def test_the_web_card_is_a_capped_column(self) -> None:
        card = rule(APP_CSS, ".blk-card")
        self.assertIn(f"max-width: {REM}", card,
                      "the page's block card must cap at 46 rem")
        self.assertIn("width: 100%", card,
                      "and still take the whole width when the window is narrower")
        self.assertNotIn("margin: 0 auto", card, "the card stays on the message's left edge")
        self.assertNotIn("height:", card, "no fixed height on the card")

    def test_the_reading_column_it_sits_in_is_wider(self) -> None:
        # The cap is only meaningful while the transcript itself is wider: `--measure` is the prose
        # column, and the card is narrower than it on purpose.
        measure = re.search(r"--measure:\s*(\d+)px", APP_CSS)
        self.assertIsNotNone(measure, "the page's reading column is a named token")
        assert measure is not None
        self.assertGreater(int(measure.group(1)), int(REM[:-3]) * 16,
                           "the card's cap must sit inside the page's own reading column")

    def test_the_two_numbers_are_written_down(self) -> None:
        # A reader who wonders why a card stops should find both values where the decision lives.
        decisions = DOC.split("## Decisions the implementation forced", 1)[1]
        self.assertIn(f"{PT} pt", decisions)
        self.assertIn("46 rem", decisions)


class OverflowStaysInsideTheCard(unittest.TestCase):
    def test_the_web_table_scrolls_inside_the_card(self) -> None:
        table = rule(APP_CSS, ".blk-table")
        self.assertIn("overflow-x: auto", table,
                      "a table wider than the card scrolls in its own box")
        cells = rule(APP_CSS, ".blk-table th, .blk-table td")
        self.assertIn("min-width:", cells, "cells keep a readable minimum, so the table overflows")

    def test_the_swift_table_scrolls_sideways_at_the_cards_width(self) -> None:
        body = table_view()
        self.assertIn("ScrollView(.horizontal", body,
                      "a wide table scrolls horizontally inside the card")
        self.assertIn("containerRelativeFrame(.horizontal)", body,
                      "and its minimum width is the card's own width, so a small table still fills it")
        self.assertNotIn(".frame(width:", body, "the table never asks for a width of its own")

    def test_a_web_picture_is_bounded_and_keeps_its_aspect(self) -> None:
        photo = rule(APP_CSS, ".blk-photo img")
        self.assertIn("max-width: 100%", photo,
                      "a picture is bounded by max-width, so it cannot widen the card")
        # A bare `width: 100%` is the opposite rule: it blows a small picture up to fill whatever
        # width the card got. Only `max-width` bounds it.
        self.assertIsNone(re.search(r"(?<!max-)\bwidth:\s*100%", photo),
                          "a picture is not stretched to fill a wider card")
        self.assertIn("height: auto", photo, "the aspect ratio the file had is kept")

    def test_a_swift_picture_keeps_its_aspect(self) -> None:
        body = picture_view()
        # A photo block shows the whole frame at its own aspect ratio…
        self.assertIn("var showsWholePicture: Bool", body)
        whole = body.split("if showsWholePicture {", 1)[1].split("} else {", 1)[0]
        self.assertIn(".scaledToFit()", whole, "the whole picture, at its own aspect ratio")
        # …and a thumbnail crops to fill its slot. Neither stretches the picture, and neither asks
        # for a width, so a picture can never widen the card.
        self.assertIn(".scaledToFill()", body, "a thumbnail fills its slot by cropping")
        self.assertNotIn("aspectRatio(", body, "no ratio is imposed on the picture itself")
        self.assertIn("showsWholePicture: true", ATOMS, "the photo block must opt into the whole frame")
        self.assertIn("showsWholePicture: true", TALK, "and so must the gallery strip")

    def test_the_small_atoms_wrap_inside_the_column(self) -> None:
        # A phone-width badge stretched across a 46 rem column is the same bug in miniature: the
        # kpi cells, the action buttons and a row's children wrap or adapt, they do not stretch one.
        self.assertIn("repeat(auto-fit, minmax(120px, 1fr))", rule(APP_CSS, ".blk-kpis"))
        self.assertIn("flex-wrap: wrap", rule(APP_CSS, ".blk-actions"))
        self.assertIn("flex-wrap: wrap", rule(APP_CSS, ".blk-children.row"))
        self.assertIn("align-self: flex-start", rule(APP_CSS, ".blk-badge"))
        # And the apps' kpi row is an adaptive grid, so cells divide the column instead of one
        # cell taking it.
        self.assertIn("GridItem(.adaptive(minimum: 104)", DATA)


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
