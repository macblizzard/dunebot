"""The panes say things in a line, not in paragraphs.

The owner, reading Settings: *"we have a lot of comments like that throughout the apps, which really
doesn't help much — can we remove all the unhelpful comments inside the apps and make the apps all
clean."* He meant the sentences on screen. `docs/PANE-TEXT-SWEEP.md` is the inventory of what went
and what stayed; this file is the guard that keeps the paragraphs from creeping back.

One rule, measured: no `Sources/DuneUI` view has a user-visible string longer than **140
characters**. Comments, doc comments and accessibility strings are exempt — a comment is not on
screen, and an accessibility label is read aloud, not decoration.

Why 140: it is a little over one line of a settings pane at the caption size. Anything longer is a
paragraph, and a paragraph under a row is the ambient explanation this sweep removed. Errors are not
exempted here by content — an error long enough to need a paragraph is a host's sentence printed
verbatim, and those live in `AppModel`/`BotEventsError`, not in a pane's own literal.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SHARED = ROOT / "Sources" / "DuneUI"

# # The most a pane may print as one string, counting words and punctuation only: an interpolated
# value (`\(count)`) is a number or a name, not prose, and its length is not the app's to decide.
LIMIT = 140

# Lines whose literal is read by a screen reader, not drawn: kept exactly as written, never counted.
ACCESSIBILITY = (".accessibilityLabel(", ".accessibilityHint(", ".accessibilityValue(", ".help(")

# The call shapes whose first argument is drawn in a pane.
DRAWN = ("Text(", "message:", "caption:", "empty:", "title:")


def without_comments(source: str) -> str:
    """The file with its comments blanked, leaving line numbers in place."""
    out: list[str] = []
    in_block = False
    for line in source.splitlines():
        if in_block:
            if "*/" in line:
                in_block = False
            out.append("")
            continue
        stripped = line.strip()
        if stripped.startswith("/*"):
            if "*/" not in stripped:
                in_block = True
            out.append("")
            continue
        if stripped.startswith("//"):
            out.append("")
            continue
        # A trailing comment after code: keep the code, drop the rest. Safe here because a `//`
        # inside a literal is possible only in a URL, and a URL is never the tail of a `Text(`.
        code, marker, _rest = line.partition("//")
        if marker and not _has_open_literal(code):
            line = code
        out.append(line)
    return "\n".join(out)


def _has_open_literal(text: str) -> bool:
    """True when the line ends inside a string literal (an odd number of unescaped quotes)."""
    quotes = 0
    escaped = False
    for character in text:
        if escaped:
            escaped = False
        elif character == "\\":
            escaped = True
        elif character == '"':
            quotes += 1
    return quotes % 2 == 1


def printed_length(text: str) -> int:
    """The literal part of a drawn string: interpolations are values, not words."""
    return len(re.sub(r"\\\([^)]*\)", "", text))


def drawn_strings(source: str) -> list[tuple[int, str]]:
    """Every literal a pane draws, as (line number, text), concatenations joined.

    Comments and accessibility strings are skipped by the caller's `without_comments` pass and by
    the `ACCESSIBILITY` check here. Only literals that reach a drawing call are counted: a
    definition's SVG path or a cache key is a value, not something a person reads.
    """
    found: list[tuple[int, str]] = []
    lines = source.splitlines()
    literal = re.compile(r'"((?:[^"\\]|\\.)*)"')
    for index, line in enumerate(lines):
        if any(marker in line for marker in ACCESSIBILITY):
            continue
        if not any(marker in line for marker in DRAWN):
            continue
        # `Text("a " + "b")` and a literal continued on the next line with `+ "…"`.
        parts = literal.findall(line)
        if not parts:
            continue
        joined = "".join(parts)
        cursor = index + 1
        while cursor < len(lines) and lines[cursor].strip().startswith('+ "'):
            tail = literal.findall(lines[cursor])
            if not tail:
                break
            joined += "".join(tail)
            cursor += 1
        found.append((index + 1, joined))
    return found


def pane_sources() -> list[Path]:
    return sorted(SHARED.rglob("*.swift"))


class NoPanePrintsAParagraph(unittest.TestCase):
    def test_no_drawn_string_is_longer_than_the_limit(self) -> None:
        offenders: list[str] = []
        for path in pane_sources():
            source = without_comments(path.read_text(encoding="utf-8"))
            for line, text in drawn_strings(source):
                if printed_length(text) > LIMIT:
                    offenders.append(f"{path.relative_to(ROOT)}:{line} "
                                     f"({printed_length(text)}) {text[:80]}…")
        self.assertEqual(offenders, [],
                         "a pane is printing a paragraph; a row's note is one short line or none")

    def test_the_scan_sees_the_panes_it_pretends_to(self) -> None:
        # A guard over an empty set proves nothing. The files below draw text today, and each must
        # be found and read by the scan.
        scanned = {path.name for path in pane_sources()}
        for name in ("BotSettingsPanes.swift", "DesktopSettingsSection.swift", "BotComputerPane.swift",
                     "BotNotesSheet.swift", "BotMemorySheet.swift", "BotRoutinesSheet.swift",
                     "ClientLogView.swift", "GroupChatViews.swift"):
            self.assertIn(name, scanned)

    def test_the_scan_reads_what_is_drawn_and_ignores_what_is_not(self) -> None:
        # The guard's own sanity: a drawn long string is caught, an accessibility one is not, and a
        # comment is not.
        drawn = without_comments(
            'Text("' + "x" * (LIMIT + 10) + '")\n'
            '.accessibilityLabel("' + "x" * (LIMIT + 10) + '")\n'
            "// " + "x" * (LIMIT + 10) + "\n")
        caught = [text for _line, text in drawn_strings(drawn) if printed_length(text) > LIMIT]
        self.assertEqual(len(caught), 1)
        self.assertEqual(caught[0], "x" * (LIMIT + 10))
        # An `\(interpolated)` value does not make a line a paragraph.
        self.assertLessEqual(printed_length('"' + "w " * 60 + '\\(row.value)"'), LIMIT)


if __name__ == "__main__":
    unittest.main()
