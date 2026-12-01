"""One window language: every sheet in both apps is drawn the same way.

Asked for 2026-11-15: "fix the windows for all menu items for macOS and iOS so that they all seem
harmonious to the apps design elements and themes". The rule is one modifier applied where a sheet is
presented — canvas, the app's own dark appearance, the card corner radius — so a new sheet cannot
forget it, and `docs/UI-WINDOWS.md` lists every site so the table cannot drift from the code.
"""

from __future__ import annotations

import re
import unittest

from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LANGUAGE = (ROOT / "Sources" / "DuneUI" / "SheetLanguage.swift").read_text(encoding="utf-8")
DOC = (ROOT / "docs" / "UI-WINDOWS.md").read_text(encoding="utf-8")

APPS = sorted((ROOT / "Apps").rglob("*.swift"))


def _sites(path: Path) -> list[int]:
    """Line numbers of every sheet/full-screen presentation in one file."""
    lines = path.read_text(encoding="utf-8").splitlines()
    # A line of prose that *mentions* `.sheet(` is not a presentation site.
    return [i for i, line in enumerate(lines)
            if not line.lstrip().startswith("//")
            and (".sheet(" in line or ".fullScreenCover(" in line)]


def _has_chrome(path: Path, line_index: int) -> bool:
    """Whether that presentation's builder applies the house chrome.

    The range runs from the site to the *next* presentation: a builder's modifier sits before the
    following `.sheet(` line, so this cannot borrow a neighbour's chrome — and it does not care how
    long the builder is (one of them switches over eight routes).
    """
    lines = path.read_text(encoding="utf-8").splitlines()
    end = len(lines)
    for k in range(line_index + 1, len(lines)):
        if ".sheet(" in lines[k] or ".fullScreenCover(" in lines[k]:
            end = k
            break
    return any(".duneSheetChrome()" in lines[k] for k in range(line_index, end))


class TheRuleIsWrittenOnce(unittest.TestCase):
    def test_it_is_one_modifier_in_the_shared_ui_package(self) -> None:
        self.assertIn("public struct DuneSheetChrome", LANGUAGE)
        self.assertIn("func duneSheetChrome() -> some View", LANGUAGE)

    def test_it_sets_the_three_things_it_promises(self) -> None:
        # Background, appearance, corner radius. These are the three the owner could see disagreeing.
        self.assertIn("Tokens.canvas.ignoresSafeArea()", LANGUAGE)
        self.assertIn("presentationCornerRadius(Tokens.radiusGrouped)", LANGUAGE)
        self.assertIn("presentationBackground(Tokens.canvas)", LANGUAGE)

    def test_the_appearance_follows_the_palette_not_a_hardcoded_dark(self) -> None:
        """A sheet wore dark chrome whatever the palette was.

        This assertion used to require `.preferredColorScheme(.dark)` right here, which pinned the
        bug: with the light Parchment palette selected, every sheet painted the system's dark
        chrome — white navigation title, white section headers, near-black grouped rows — over a
        cream background and ink text. Reported from a screenshot of iOS Settings, where both
        failure modes were visible in one screen.
        """
        self.assertIn(".duneThemeChrome()", LANGUAGE)
        self.assertNotIn(".preferredColorScheme(.dark)", LANGUAGE)

    def test_it_does_not_take_over_what_a_sheet_is(self) -> None:
        """Detents and sizes belong to the sheet; the rule is only how it looks."""
        self.assertNotIn("presentationDetents", LANGUAGE)


class EverySheetUsesIt(unittest.TestCase):
    def test_no_presentation_site_is_left_without_it(self) -> None:
        missing = []
        for path in APPS:
            for index in _sites(path):
                if not _has_chrome(path, index):
                    missing.append(f"{path.relative_to(ROOT)}:{index + 1}")
        self.assertEqual(missing, [], "these sheets are not using the house chrome")

    def test_there_are_sites_to_check(self) -> None:
        # A guard on the test itself: a rename that stopped matching would otherwise pass silently.
        total = sum(len(_sites(path)) for path in APPS)
        self.assertGreater(total, 30)


class TheAuditTableMatchesTheCode(unittest.TestCase):
    def test_the_doc_lists_every_app_that_presents_a_sheet(self) -> None:
        for app in ("DuneMac", "DuneMobile"):
            self.assertIn(f"| {app} |", DOC)

    def test_the_doc_claims_no_site_is_unfinished(self) -> None:
        self.assertNotIn("**no**", DOC)
        self.assertIn("with the house chrome", DOC)

    def test_the_doc_names_the_modifier_and_the_rule(self) -> None:
        self.assertIn("`.duneSheetChrome()`", DOC)
        self.assertIn("SheetLanguage.swift", DOC)


if __name__ == "__main__":
    unittest.main()


class TheScrollableSheetsCanBeSwipedAway(unittest.TestCase):
    """Skills, Library and MCP must close on a swipe down, like every other sheet.

    Asked for twice (2026-11-16, then 2026-11-17 naming these three): their bodies are long `List`s, so
    the system's sheet drag is spent scrolling and bouncing instead of dismissing. The strip from
    `duneSwipeToDismiss()` owns that gesture, and this pins that the two files that carry those three
    sheets still apply it.
    """

    SHEETS = [
        "Apps/DuneMobile/Views/WorkspaceSheet.swift",
        "Apps/DuneMobile/Views/BotToolsSheet.swift",
    ]

    def testTheSheetsWithLongListsCarryTheStrip(self) -> None:
        for name in self.SHEETS:
            with self.subTest(sheet=name):
                source = (ROOT / name).read_text(encoding="utf-8")
                self.assertIn(".duneSwipeToDismiss()", source,
                              f"{name} presents a scrollable sheet that cannot be swiped away")

    def testTheStripOnlyActsDownwards(self) -> None:
        # An upward drag belongs to the body: closing on it would fight the list's own scroll.
        self.assertIn("let travelled = value.translation.height", LANGUAGE)
        self.assertIn("travelled > 90", LANGUAGE)
        self.assertIn("travelled > 0 && fling > 160", LANGUAGE)

    def testTheSwipeNeverCoversTheNavigationBar(self) -> None:
        """The 0.1.715 bug: a transparent band over the top 44 pt took Done's tap with it.

        A sheet's top 44 pt *is* its navigation bar, so any view that takes the hit test there takes
        the Done button with it — and a gesture that fails on a tap never hands the touch back to a
        button that was never hit-tested. Skills, MCP and Library all carried the band, and Done was
        dead on exactly those three. The rule is now the modifier's own: a gesture on the content,
        and nothing laid over it.
        """
        strip = LANGUAGE.split("struct DuneSwipeToDismiss")[1]
        self.assertIn("simultaneousGesture(", strip)
        self.assertNotIn("overlay(alignment: .top)", strip)
        self.assertNotIn("contentShape(Rectangle())", strip)
        self.assertNotIn("highPriorityGesture", strip)
        self.assertNotIn("allowsHitTesting", strip)

    def testMacSheetsAreUntouched(self) -> None:
        # A Mac sheet is a window with a close control; the strip is iOS-only inside the modifier.
        self.assertIn("#if os(iOS)", LANGUAGE.split("struct DuneSwipeToDismiss")[1])
