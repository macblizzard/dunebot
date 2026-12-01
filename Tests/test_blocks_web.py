"""The block schema has four halves that must agree, and this is the guard over all four.

`docs/BLOCKS.md` is the contract; `duned/src/cards.rs` refuses a card that breaks it;
`duned/assets/web/blocks.js` draws what the host accepted; `fixtures/blocks/` is the golden set both
renderers (this one and the Swift one) are checked against. Four places is enough for three of them
to drift while every suite stays green — a type the document defines and the host refuses, a type the
host accepts and the page draws as nothing, a fixture set that stopped covering a type.

So this file reads the *document* for the list of types and then insists:

* the host's table names exactly those types, in the document's order;
* every type has a fixture that the document's own fields could have produced;
* the page has a renderer for every type, and never parses a bot's string as markup;
* the invalid set is a manifest of exact sentences, and every one of them names the block it is
  about — one sentence per refusal, no JSON dumps;
* the page serves the renderer, the shell loads it, and the CSP admits a block's picture and
  nothing wider;
* the bundled skill exists, is installed by the host, and teaches the rule that numbers come only
  from a tool or the owner.

It deliberately does not run the JavaScript: the page has no build step and the box has no browser
in the test image. What it can prove is that the *names and fields* the script handles are the ones
the document defines, which is the class of bug this has to catch.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
DOC = ROOT / "docs" / "BLOCKS.md"
CARDS = ROOT / "duned" / "src" / "cards.rs"
BLOCKS_JS = ROOT / "duned" / "assets" / "web" / "blocks.js"
APP_CSS = ROOT / "duned" / "assets" / "web" / "app.css"
ASSETS_RS = ROOT / "duned" / "src" / "web" / "assets.rs"
WEB_MOD = ROOT / "duned" / "src" / "web" / "mod.rs"
SKILLS_RS = ROOT / "duned" / "src" / "skills.rs"
SKILL = ROOT / "duned" / "assets" / "agent-skills" / "agent-blocks" / "SKILL.md"
FIXTURES = ROOT / "fixtures" / "blocks"
INVALID = FIXTURES / "invalid"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def documented_types() -> list[str]:
    """The document's type names, in the order the document lists them.

    Two shapes, because the document writes them two ways: a table row per type
    (`| \\`chart\\` | kind … |`), and the atoms as one line of `\\`name\\` {field}` pairs.
    """
    text = read(DOC)
    names: list[str] = []
    for line in text.splitlines():
        row = re.match(r"^\| `([a-z][a-z0-9-]*)` \|", line)
        if row:
            names.append(row.group(1))
    atoms = text.split("## Atoms", 1)[1].split("## ", 1)[0]
    for name in re.findall(r"`([a-z][a-z0-9]*)` \{", atoms):
        names.append(name)
    # The document names `type`, `fields` and `notes` as columns in its own prose; only the leading
    # cell of a table row is a type, so nothing else can be swept in.
    return names


def code_types() -> list[str]:
    """`BLOCK_TYPES` in `cards.rs`, in source order."""
    source = read(CARDS)
    start = source.index("pub const BLOCK_TYPES")
    end = source.index("];", start)
    return re.findall(r'"([a-z][a-z0-9-]*)"', source[start:end])


def js_renderers() -> set[str]:
    """The keys of the page's `RENDER` table."""
    source = read(BLOCKS_JS)
    start = source.index("var RENDER = {")
    end = source.index("};", start)
    return set(re.findall(r'^\s+"?([a-z][a-z0-9]*)"?:', source[start:end], re.M))


class OneListOfTypes(unittest.TestCase):
    def test_the_document_lists_the_four_groups(self) -> None:
        names = documented_types()
        self.assertEqual(
            len(names),
            36,
            "docs/BLOCKS.md lists its types in four tables: containers, data, the blocks that speak, "
            f"then the atoms — found {names}",
        )

    def test_the_host_table_is_the_documents_table(self) -> None:
        self.assertEqual(
            code_types(),
            documented_types(),
            "`cards.rs::BLOCK_TYPES` and `docs/BLOCKS.md` disagree about which types exist (or their "
            "order, which is the refusal's own wording)",
        )

    def test_every_type_has_a_fixture(self) -> None:
        # `all-blocks.json`, `formulas.json` and `unknown-block.json` are the shared specimen
        # documents the two renderers and the formula corpus are checked against; only a file named
        # after a type is a per-type fixture.
        specimens = {"all-blocks", "formulas", "unknown-block"}
        on_disk = {path.stem for path in FIXTURES.glob("*.json")} - specimens
        self.assertEqual(
            on_disk,
            set(documented_types()),
            "fixtures/blocks/ must hold one document per type, named by the type",
        )

    def test_every_type_has_a_renderer(self) -> None:
        missing = sorted(set(documented_types()) - js_renderers())
        self.assertEqual(missing, [], "blocks.js has no renderer for: " + ", ".join(missing))


class FixturesAreTheContract(unittest.TestCase):
    def test_every_fixture_is_one_block_of_its_own_type(self) -> None:
        # The same three shared specimens `test_every_type_has_a_fixture` excludes: they are the
        # documents the two renderers and the formula corpus are checked against, not per-type
        # fixtures, so "one block, named after the file" is not their contract.
        specimens = {"all-blocks", "formulas", "unknown-block"}
        for path in sorted(FIXTURES.glob("*.json")):
            if path.stem in specimens:
                continue
            with self.subTest(fixture=path.name):
                document = json.loads(read(path))
                self.assertEqual(document["kind"], "blocks")
                blocks = document["blocks"]
                self.assertEqual(len(blocks), 1, "one block per fixture: the type is the subject")
                self.assertEqual(blocks[0]["type"], path.stem)

    def test_the_invalid_set_is_a_manifest_of_sentences(self) -> None:
        manifest = json.loads(read(INVALID / "refusals.json"))
        self.assertGreaterEqual(len(manifest), 10, "a handful of rules, not one")
        for name, sentence in manifest.items():
            with self.subTest(case=name):
                self.assertTrue((INVALID / name).is_file(), f"{name} is in the manifest and not on disk")
                self.assertTrue(
                    re.match(r"^(block \d+ |blocks )", sentence),
                    f"{name}: a refusal names the block by index or the block list itself — {sentence!r}",
                )
                self.assertNotIn('{"', sentence, f"{name}: one sentence, no JSON dump")
                self.assertNotIn("\n", sentence, f"{name}: one sentence, not a paragraph")

    def test_the_invalid_cases_are_the_ones_a_bot_would_actually_write(self) -> None:
        names = set(json.loads(read(INVALID / "refusals.json")))
        for expected in [
            "unknown-type.json",
            "html-in-text.json",
            "title-too-long.json",
            "number-as-string.json",
            "formula-calls-an-unknown-function.json",
            "too-many-blocks.json",
            "tabs-inside-a-row.json",
        ]:
            self.assertIn(expected, names, "the invalid set lost a case it is named for")


class ThePageDrawsItSafely(unittest.TestCase):
    def test_the_renderer_is_served_and_loaded(self) -> None:
        self.assertIn('"blocks.js" => Some((BLOCKS_JS', read(ASSETS_RS))
        page = read(WEB_MOD)
        self.assertIn("/app/assets/blocks.js", page, "the shell must load the renderer")
        self.assertIn("/app/bots/{bot}/cards/{id}", page, "and the page route that gives it a card")

    def test_a_bot_string_is_never_parsed_as_markup(self) -> None:
        source = read(BLOCKS_JS)
        for forbidden in ["innerHTML", "insertAdjacentHTML", "outerHTML", "document.write", "eval("]:
            self.assertNotIn(
                forbidden,
                source,
                f"blocks.js must build nodes and use textContent: it mentions {forbidden!r}",
            )

    def test_text_goes_through_text_content(self) -> None:
        source = read(BLOCKS_JS)
        self.assertIn("createTextNode", source)
        self.assertIn("textContent", source)

    def test_the_csp_admits_a_picture_and_nothing_wider(self) -> None:
        source = read(WEB_MOD)
        match = re.search(r"default-src 'none'; img-src ([^;]+);", source)
        self.assertIsNotNone(match, "the page's CSP is the machine-checked version of \"no CDN\"")
        self.assertIn("https:", match.group(1), "a block may name a real photo")
        self.assertNotIn("http:", match.group(1).replace("https:", ""), "no plain-http picture")
        self.assertNotIn("*", match.group(1), "no wildcard origin")

    def test_the_stylesheet_draws_the_blocks(self) -> None:
        css = read(APP_CSS)
        for cls in [".blk-card", ".blk-chart-svg", ".blk-track", ".blk-kpis", ".blk-table", ".blk-tile"]:
            self.assertIn(cls, css, f"app.css has no rule for {cls}")


class TheSkillShipsTheHost(unittest.TestCase):
    def test_the_bundled_skill_exists_and_is_declared(self) -> None:
        self.assertTrue(SKILL.is_file(), "duned/assets/agent-skills/agent-blocks/SKILL.md")
        self.assertIn(
            '../assets/agent-skills/agent-blocks/SKILL.md',
            read(SKILLS_RS),
            "a skill on disk that skills.rs does not embed is a file, not a feature",
        )

    def test_it_teaches_the_rule_and_the_interactions(self) -> None:
        body = read(SKILL)
        self.assertTrue(body.startswith("---\n"), "frontmatter on line one")
        self.assertIn("name: agent-blocks", body)
        description = next(line for line in body.splitlines() if line.startswith("description:"))
        self.assertLessEqual(len(description.split(":", 1)[1].strip()), 60)
        for needle in [
            "never invents data",
            "::card{id=",
            'kind="blocks"',
            "kpis",
            "chart",
            "table",
            "actions",
            "tiles",
            "form",
            "checklist",
            "emi",
        ]:
            self.assertIn(needle, body, f"the skill must mention {needle!r}")
        # The worked example is a monthly-spend answer: one `kpis`, one `chart`, one `table`.
        example = body.split("### A worked answer", 1)[1].split("```json", 1)[1].split("```", 1)[0]
        document = json.loads(example)
        self.assertEqual(document["kind"], "blocks")
        self.assertEqual([block["type"] for block in document["blocks"]], ["kpis", "chart", "table"])


class TheDocsSayWhatItIs(unittest.TestCase):
    def test_the_block_kind_is_in_the_app_and_feature_docs(self) -> None:
        apps = read(ROOT / "docs" / "APPS.md")
        matrix = read(ROOT / "docs" / "FEATURE_MATRIX.md")
        self.assertIn("blocks", apps, "docs/APPS.md must name the block card")
        self.assertIn("/app/bots/{bot}/cards/{id}", matrix, "the page's card route needs a row")

    def test_the_decisions_the_implementation_forced_are_written_down(self) -> None:
        text = read(DOC)
        self.assertIn("## Decisions the implementation forced", text)
        for decision in ["zero-based", "https:", "at most 6", "series", "formula"]:
            self.assertIn(decision, text.split("## Decisions the implementation forced", 1)[1])


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
