"""The state row's face and its phrase read as one line, not as a superscript.

The owner's screenshot showed the phone's in-progress line — a small face, then
`٩(๑❛◡❛๑)۶ thinking it through…` — with the face's centre level with the *top* of the kaomoji and
its bottom floating above the text's baseline. Three separate things made that, and each is pinned
here so none can come back alone:

  * **alignment** — the row was `HStack(alignment: .firstTextBaseline)`. A face is not text, so
    SwiftUI falls back to the view's *bottom edge* as its first baseline; that hung the avatar off
    the words instead of sitting it on the line. Centred, with the phrase held to one line, is the
    first line's centre.
  * **size** — a bare `16 * 1.15` point value that happened to look small beside a kaomoji's
    ascenders and descenders. The face now derives from the phrase font's own line height.
  * **gap** — `spacing: 8`, written at the `HStack`, which at 13 pt is nearly a character wide.

Both shells draw this row and neither had its own copy: the Mac's `StreamingAssistantBubble` and
the phone's `MobileStreamingBubble` both call `WorkingStatus`. That is why one named constant
serves both, and why there is one file here to guard rather than two.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
UI = ROOT / "Sources" / "DuneUI"
WORKING = (UI / "WorkingStatus.swift").read_text(encoding="utf-8")
MAC_SCROLL = (ROOT / "Apps/DuneMac/Conversation/TranscriptScroll.swift").read_text(encoding="utf-8")
PHONE_MARKDOWN = (ROOT / "Apps/DuneMobile/Views/MobileMarkdown.swift").read_text(encoding="utf-8")


def code_only(source: str) -> str:
    """The file with its comments removed.

    These guards are about what the view *does*, and the file explains in prose which rules it
    replaced — `.firstTextBaseline` is named in a comment precisely because it is gone. Scanning
    the comments as well would make the documentation un-writable.
    """
    source = re.sub(r"/\*.*?\*/", "", source, flags=re.DOTALL)
    kept = []
    for line in source.splitlines():
        # A `//` that starts a line or follows whitespace is a comment; one inside a URL is not,
        # and no phrase in this file carries a URL.
        stripped = re.split(r"(?:^|\s)//", line, maxsplit=1)[0]
        kept.append(stripped)
    return "\n".join(kept)


def number(source: str, name: str) -> float:
    """The literal a `CGFloat` constant is assigned."""
    match = re.search(rf"{name}\s*:\s*CGFloat\s*=\s*([\d.]+)", source)
    if match is None:
        raise AssertionError(f"{name} is no longer a CGFloat literal")
    return float(match.group(1))


def body(source: str, marker: str = "public var body: some View {") -> str:
    """The braced body of `body`, braces matched."""
    start = source.index(marker)
    opened = source.index("{", start)
    depth = 0
    for offset, char in enumerate(source[opened:], start=opened):
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return source[opened + 1:offset]
    raise AssertionError("unbalanced braces in the state row's body")


class TheStateRowIsOneLine(unittest.TestCase):
    def setUp(self) -> None:
        self.code = code_only(WORKING)
        self.body = code_only(body(self.code))

    # -- alignment -------------------------------------------------------------------------------

    def test_the_face_and_the_phrase_are_a_centred_stack(self) -> None:
        """Centred, not baseline and not top.

        `firstTextBaseline` is the old rule and it is what the owner saw: a view with no text
        baseline is aligned by its bottom edge, so the face ended up hanging off the words.
        """
        self.assertNotIn(".firstTextBaseline", self.body,
                         "a face is not text: baseline alignment pins its bottom edge to the "
                         "baseline and reads as a superscript")
        self.assertNotIn("alignment: .top", self.body,
                         "top alignment puts the face's centre above the line's centre")
        self.assertIn("HStack(alignment: .center, spacing: Self.avatarGap)", self.body)

    def test_the_stack_is_the_rows_only_stack(self) -> None:
        """One `HStack` decides this row's geometry, so there is one place the rule lives."""
        self.assertEqual(self.body.count("HStack("), 1,
                         "the working row should be one horizontal row")

    def test_the_phrase_is_one_line_so_centre_is_the_first_lines_centre(self) -> None:
        """The multi-line answer is honest rather than assumed.

        A centred stack centres on the *text view*, which is the first line's centre only while
        there is one line. The phrase is held to one line, so the two are the same; a row that ever
        wraps must revisit this guard instead of silently floating the face to the block's middle.
        """
        # The text is drawn by `statusText` / `styledLine` (the reel that turns one step into the
        # next lives there), so the contract is read on the file's code, where the one `Text` the
        # row draws holds its line to one line.
        self.assertIn("statusText", self.body,
                      "the row draws one line, plain under Reduce Motion and reeling otherwise")
        self.assertEqual(self.code.count("styledLine(text)"), 2,
                         "one styled line, handed to both branches of the reel")
        self.assertIn(".lineLimit(1)", self.code,
                      "the one-line contract is what makes .center the first line's centre")

    # -- size ------------------------------------------------------------------------------------

    def test_the_face_is_sized_from_the_lines_height_not_a_literal(self) -> None:
        self.assertIn("public static var avatarSide: CGFloat { lineHeight * avatarToLineRatio }",
                      self.code,
                      "the face's side must be derived, not chosen in points")
        self.assertNotRegex(self.code, r"avatarSide\s*:\s*CGFloat\s*=\s*[\d.]+",
                            "a bare point size is the bug: it only looks right at one text step")

    def test_the_line_height_is_the_phrase_fonts_own(self) -> None:
        self.assertIn("public static var lineHeight: CGFloat { TypeScale.pointSize(Tokens.textMD)",
                      self.code,
                      "the line must be measured from the font the phrase is drawn in")
        self.assertIn(".font(TypeScale.font(Tokens.textMD))", self.body)

    def test_the_face_is_a_stated_ratio_of_the_line(self) -> None:
        ratio = number(self.code, "avatarToLineRatio")
        self.assertGreaterEqual(ratio, 1.15,
                                "below 1.15 × the line the face reads smaller than the kaomoji")
        self.assertLessEqual(ratio, 1.3,
                             "above 1.3 × the line the face starts to grow the row")

    def test_the_row_draws_the_derived_side(self) -> None:
        self.assertIn("size: Self.avatarSide,", self.body)
        # A caller with no bot still gets the wheel, at its own size — that is not this row's face.
        self.assertIn("SpinningRing(color: Tokens.accent, size: 11, lineWidth: 1.5)", self.body)

    # -- spacing ---------------------------------------------------------------------------------

    def test_the_gap_is_one_named_constant_and_is_used(self) -> None:
        gap = number(self.code, "avatarGap")
        self.assertGreaterEqual(gap, 6, "a 4 pt gap fuses the face to the kaomoji's bracket")
        self.assertLessEqual(gap, 8, "more than 8 pt reads as two objects again")
        self.assertIn("spacing: Self.avatarGap", self.body,
                      "the row must use the constant, not a number beside it")
        self.assertNotRegex(self.body, r"spacing:\s*[\d.]+",
                            "a bare spacing literal is a second gap")

    # -- one row, two shells ---------------------------------------------------------------------

    def test_both_shells_draw_this_one_row(self) -> None:
        self.assertIn("WorkingStatus(bot: bot, activity: activity, color: color, clock: clock, step: step)",
                      MAC_SCROLL)
        self.assertIn("step: step, stepToken: stepToken)", PHONE_MARKDOWN,
                      "the phone shell draws the state row plus the active call's token")


if __name__ == "__main__":
    unittest.main()
