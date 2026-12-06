"""The documentation says Dunebot, and says nothing else.

The product copy a reader meets — the README, the flat index, and every page under `docs/` — carries
one name and one name only. This guard exists because a rename rots from the edges: one page keeps
the old word in a heading, a link keeps pointing at a file that was renamed, a brand page describes
artwork nobody can find.

Three things it deliberately does not police:

* **History.** `CHANGELOG.md` records what shipped under the names it shipped under, and
  `docs/FEATURE_AUDIT.md`, `docs/SECURITY_TASKS.md` and `docs/requests/` are dated records of work
  already done. Rewriting those would be a worse lie than leaving them: they are evidence, not copy.
* **The agent engine.** A line that names the separate program this repository supervises, while
  describing that program's own installation, is not this product naming itself; the allowance is
  the narrow one `test_no_legacy_name` makes in code.
* **Code.** Module, target, scheme and on-disk names are the build's business; this file only reads
  prose, and only the prose a person is meant to read.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

from _legacy import LEGACY_NAMES

# The old product name, built from the needles so this file spells neither.
OLD_NAME = re.compile("(?i)" + "|".join(LEGACY_NAMES))

#: The agent engine is a separate program this repository supervises, not this product: a line may
#: name it when it describes that program's own installation (an `.env` an old install left behind),
#: the same allowance `test_no_legacy_name.ENGINE` makes for code. Deliberately narrow, so a product
#: name that comes back in prose still fails. Built from the needles so this file spells neither.
_ENGINE = LEGACY_NAMES[0]
ENGINE_REFERENCE = re.compile(
    _ENGINE.capitalize()
    + r" (?:Agent|home|engine|install|gateway|CLI|Desktop|itself|profile|host|backend)"
    + r"|`" + _ENGINE + r"`|\b" + _ENGINE.upper() + r"_HOME\b|/var/lib/" + _ENGINE
    + r"|" + _ENGINE + r"-agent"
)

ROOT = Path(__file__).resolve().parents[1]
README = ROOT / "README.md"
BRAND = ROOT / "docs" / "BRAND.md"
BRAND_GUIDE = ROOT / "docs" / "brand" / "brand.md"
CHANGELOG = ROOT / "CHANGELOG.md"

# Records of past work, and audit tables generated from the tree. Both describe the code as it is,
# not the product as a reader meets it, so they are kept verbatim — a sweep that renamed their rows
# would make them disagree with the files they index.
HISTORY = {
    "FEATURE_AUDIT.md",
    "SECURITY_TASKS.md",
    "UI-WINDOWS.md",
}

# The product copy: everything a reader is handed to understand and install Dunebot.
def product_docs() -> list[Path]:
    pages = [README, ROOT / "llms.txt"]
    for path in sorted((ROOT / "docs").rglob("*.md")):
        if path.name in HISTORY or "requests" in path.parts:
            continue
        pages.append(path)
    return pages


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def offending_lines(path: Path, pattern: re.Pattern[str]) -> list[str]:
    return [f"{path.relative_to(ROOT)}:{number}: {line.strip()}"
            for number, line in enumerate(read(path).splitlines(), 1)
            if pattern.search(line) and not ENGINE_REFERENCE.search(line)]


class TheReadmeIsDunebots(unittest.TestCase):
    def test_it_names_the_product(self) -> None:
        self.assertTrue(read(README).startswith("# DuneBot\n"))

    def test_it_describes_the_product(self) -> None:
        text = read(README)
        for phrase in ("free, open-source, self-hosted", "macOS", "iOS", "browser"):
            self.assertIn(phrase, text)

    def test_it_links_the_brand_guide_and_the_brand_page(self) -> None:
        text = read(README)
        self.assertIn("docs/brand/brand.md", text, "the README does not point at the brand guide")
        self.assertIn("docs/BRAND.md", text, "the README does not point at docs/BRAND.md")
        self.assertTrue(BRAND_GUIDE.is_file(), "docs/brand/brand.md is missing")
        self.assertTrue(BRAND.is_file(), "docs/BRAND.md is missing")


class TheBrandPageIsImplementationFacing(unittest.TestCase):
    def setUp(self) -> None:
        self.assertTrue(BRAND.is_file(), "docs/BRAND.md does not exist")
        self.text = read(BRAND)

    def test_it_names_the_four_eye_states(self) -> None:
        for state in ("idle", "thinking", "blocked", "done"):
            self.assertIn(f"**{state}**", self.text, f"the {state} state is not named in a table row")
            self.assertIn(f"dunebot-state-{state}.svg", self.text, f"{state} names no asset")

    def test_every_eye_state_asset_exists(self) -> None:
        for state in ("idle", "thinking", "blocked", "done"):
            asset = ROOT / "docs" / "brand" / f"dunebot-state-{state}.svg"
            self.assertTrue(asset.is_file(), f"{asset.relative_to(ROOT)} is missing")

    def test_it_states_the_do_nots(self) -> None:
        lowered = self.text.lower()
        for rule in ("no mouth", "no antenna", "no seventh colour", "never invert the eyes"):
            self.assertIn(rule, lowered, f"docs/BRAND.md does not state: {rule}")

    def test_the_mark_rules_are_there(self) -> None:
        lowered = self.text.lower()
        for rule in ("clear space", "minimum size", "icon grid"):
            self.assertIn(rule, lowered, f"docs/BRAND.md does not cover: {rule}")

    def test_every_asset_it_points_at_exists(self) -> None:
        referenced = set(re.findall(r"`(brand/[A-Za-z0-9._/{},*-]+)`", self.text))
        self.assertGreaterEqual(len(referenced), 8, "the asset table looks truncated")
        for entry in sorted(referenced):
            for name in _expand(entry):
                if "*" in name:
                    self.assertTrue(list((ROOT / "docs").glob(name)),
                                    f"docs/BRAND.md points at {name}, which matches nothing")
                    continue
                path = ROOT / "docs" / name
                self.assertTrue(path.exists(), f"docs/BRAND.md points at {name}, which is not there")


def _expand(entry: str) -> list[str]:
    """`brand/dunebot-state-{idle,thinking}.svg` -> each real filename."""
    match = re.search(r"\{([^}]*)\}", entry)
    if not match:
        return [entry]
    out = []
    for option in match.group(1).split(","):
        out.extend(_expand(entry[:match.start()] + option + entry[match.end():]))
    return out


class NoProductCopyNamesTheOldBrand(unittest.TestCase):
    """One name, everywhere a reader looks. Case matters not: either spelling counts."""

    NAME = OLD_NAME

    def test_no_page_mentions_another_product_name(self) -> None:
        offenders = [hit for path in product_docs() for hit in offending_lines(path, self.NAME)]
        self.assertEqual(offenders, [],
                         "product copy still names a different product:\n" + "\n".join(offenders))

    def test_the_brand_page_mentions_nothing_else(self) -> None:
        self.assertEqual(offending_lines(BRAND, self.NAME), [])

    def test_history_is_exempt_but_still_there(self) -> None:
        # The exemption is a deliberate choice, so it should be visible: if a future sweep deletes the
        # old entries outright, this fails and the reader of that change has to say why.
        self.assertTrue(self.NAME.search(read(CHANGELOG)),
                        "CHANGELOG.md lost its history — past releases are recorded as they shipped")


class NoPagePromisesARenameThatDidNotHappen(unittest.TestCase):
    """The failure mode this guards: a cheerful sentence about modules "being renamed next".

    Said once in a README, it outlives the work, and every reader after it believes the tree is
    mid-migration. Nothing in the product copy may promise a rename in the future tense.
    """

    PROMISE = re.compile(
        r"(?i)\b(?:will|is going to|are going to|soon to)\s+be\s+renamed\b"
        r"|\brename\s+(?:the\s+)?(?:modules?|targets?|schemes?|packages?|binar(?:y|ies))\b"
        r"|\bmodules?\s+(?:are|were)\s+renamed\b"
    )

    def test_no_doc_promises_a_rename(self) -> None:
        offenders = [hit for path in product_docs() for hit in offending_lines(path, self.PROMISE)]
        self.assertEqual(offenders, [],
                         "a doc promises a rename; either the work happened or the sentence goes:\n"
                         + "\n".join(offenders))


class TheChangelogRecordsTheBrand(unittest.TestCase):
    def setUp(self) -> None:
        self.text = read(CHANGELOG)

    def test_the_top_entry_follows_the_file_convention(self) -> None:
        heading = re.search(r"^## \[(\d+\.\d+\.\d+)\] — (\d{4}-\d{2}-\d{2})$", self.text, re.M)
        self.assertIsNotNone(heading, "no versioned entry with an em-dashed date at the top")

    def test_the_brand_entry_is_present_and_clean(self) -> None:
        # The brand entry shipped as 0.1.703; later releases sit above it, so find it by its heading
        # rather than assuming it is the newest section.
        sections = self.text.split("\n## [")[1:]
        brand = [s for s in sections if s.startswith("0.1.703]")]
        self.assertEqual(len(brand), 1, "the 0.1.703 brand entry is missing")
        body = brand[0]
        self.assertIn("Dunebot", body)
        self.assertIn("docs/BRAND.md", body)
        self.assertEqual(OLD_NAME.findall(body), [],
                         "the brand entry names another product")

    def test_past_entries_were_not_rewritten(self) -> None:
        # The brand entry is the first section; everything older is untouched history, and this pins
        # that the older entries still carry the word they shipped under.
        older = self.text.split("\n## [", 2)[2]
        self.assertRegex(older, OLD_NAME,
                         "the entries below the brand entry were rewritten; they are history")


if __name__ == "__main__":
    unittest.main()
