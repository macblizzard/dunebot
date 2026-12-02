"""The block catalogue, its recipes, and the field-level door — held to the renderer and the host.

Three things ship as data and are easy to get wrong in a way no other test notices:

* **the catalogue** (`duned/assets/blocks/catalog.json`). It is what a bot reads instead of
  guessing, so a kind missing from it is a block a bot will never write, and an entry whose
  `example` the host refuses teaches a card that cannot be drawn — the exact opposite of the job.
  The kinds are therefore compared with the *Swift model* (`Sources/DuneCards/BlocksModel.swift`,
  the authority for what a surface draws) and with the host's own table (`BLOCK_TYPES`), so a kind
  added to one and not the others turns this file red.
* **the recipes** (`duned/assets/blocks/recipes/*.json`), which are starting points a bot copies.
  Each must be named after its file, say what it is for, and be a block list that only uses known
  kinds and carries every field those kinds require — walked here from the catalogue's own
  `requires`, the same data the Rust validator reads.
* **the door** — `POST /v1/blocks/validate` answers with the *same* validator the save path runs.
  That is checked structurally: `validate_blocks` must delegate to `blocks_check::validate_card`,
  and the four routes must exist and authenticate.

What this file cannot do is *run* the validator: the Python suite has no Rust toolchain, the same
reason `test_blocks_swift.py` reads the renderer instead of compiling it. So the executable half
lives where it can run — `duned/src/blocks_check.rs` has a test that passes every catalogue example
and every recipe through `validate_blocks`, the real one. This file asserts that guard exists and
names the catalogue, so it cannot be deleted quietly, and then holds the invariants a static read
can prove.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
CATALOGUE = ROOT / "duned" / "assets" / "blocks" / "catalog.json"
RECIPES = ROOT / "duned" / "assets" / "blocks" / "recipes"
BLOCKS_CHECK = ROOT / "duned" / "src" / "blocks_check.rs"
CARDS = ROOT / "duned" / "src" / "cards.rs"
MAIN = ROOT / "duned" / "src" / "main.rs"
MODEL = ROOT / "Sources" / "DuneCards" / "BlocksModel.swift"
SKILL = ROOT / "duned" / "assets" / "agent-skills" / "agent-blocks" / "SKILL.md"
DOC = ROOT / "docs" / "BLOCKS.md"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path.relative_to(ROOT)} is missing"
    return path.read_text(encoding="utf-8")


DATA = json.loads(read(CATALOGUE))
ENTRIES = DATA["blocks"]
BY_KIND = {entry["kind"]: entry for entry in ENTRIES}


def swift_kinds() -> list[str]:
    """The kinds `BlocksBlock` decodes, read out of the enum itself.

    One line per case, `case section(Section)` … `case include(id: String)`; `unknown` is the
    fallback for a type the build does not know, not a kind a bot may write, so it is dropped.
    """
    body = read(MODEL).split("public indirect enum BlocksBlock", 1)[1].split("\n}", 1)[0]
    found = re.findall(r"^\s*case ([a-z][a-z0-9]*)", body, re.M)
    return [name for name in found if name != "unknown"]


def host_kinds() -> list[str]:
    """`BLOCK_TYPES` in `duned/src/cards.rs`, in the order the host lists them."""
    text = read(CARDS)
    table = text.split("pub const BLOCK_TYPES: &[&str] = &[", 1)[1].split("];", 1)[0]
    return re.findall(r'"([a-z][a-z0-9]*)"', table)


def child_lists(block: dict) -> list[list[dict]]:
    """The block lists a block holds: `children`, and each tab's `children`."""
    lists: list[list[dict]] = []
    if isinstance(block.get("children"), list):
        lists.append([child for child in block["children"] if isinstance(child, dict)])
    if block.get("type") == "tabs" and isinstance(block.get("tabs"), list):
        for tab in block["tabs"]:
            if isinstance(tab, dict) and isinstance(tab.get("children"), list):
                lists.append([child for child in tab["children"] if isinstance(child, dict)])
    return lists


def walk(blocks: list, where: str) -> list[str]:
    """What the catalogue's own rules say is wrong with a block list.

    Only the rules that live in the data — a known kind and the fields it cannot be without — are
    applied here, at every depth, because those are the ones a static read can prove. The caps, the
    types, the choices and the formula grammar live in the Rust validator and are checked there.
    """
    problems: list[str] = []
    for index, block in enumerate(blocks):
        at = f"{where}[{index}]"
        kind = block.get("type")
        entry = BY_KIND.get(kind)
        if entry is None:
            problems.append(f"{at}: `{kind}` is not a kind the catalogue lists")
            continue
        for field in entry.get("requires", []):
            if block.get(field) is None:
                problems.append(f"{at}: `{kind}` is missing `{field}`")
        for children in child_lists(block):
            problems += walk(children, f"{at}.children")
    return problems


class TheCatalogueCoversWhatTheSurfacesDraw(unittest.TestCase):
    def test_the_kinds_are_exactly_the_swift_models(self) -> None:
        swift = swift_kinds()
        self.assertEqual(len(swift), 36, f"the Swift model lists {len(swift)} kinds: {swift}")
        self.assertEqual(
            sorted(BY_KIND),
            sorted(swift),
            "the catalogue and Sources/DuneCards/BlocksModel.swift disagree: "
            f"extra {sorted(set(BY_KIND) - set(swift))}, missing {sorted(set(swift) - set(BY_KIND))}",
        )

    def test_the_kinds_are_exactly_the_hosts_table_in_its_order(self) -> None:
        # The host's table is also the order the refusal lists ("… draw (section, row, …)"), so it
        # has to be the document's order, and the catalogue is served in the same order.
        self.assertEqual([entry["kind"] for entry in ENTRIES], host_kinds())

    def test_every_kind_in_the_document_is_in_the_catalogue(self) -> None:
        documented = []
        for line in read(DOC).splitlines():
            row = re.match(r"^\| `([a-z][a-z0-9]*)` \|", line)
            if row:
                documented.append(row.group(1))
        atoms = read(DOC).split("## Atoms", 1)[1].split("\n## ", 1)[0]
        documented += re.findall(r"`([a-z][a-z0-9]*)`\s*\{", atoms)
        self.assertEqual(sorted(set(documented)), sorted(BY_KIND), "docs/BLOCKS.md and the catalogue drifted")

    def test_no_kind_appears_twice(self) -> None:
        self.assertEqual(len(ENTRIES), len(BY_KIND), "a kind is listed twice")


class EveryEntryTeachesSomethingThatWorks(unittest.TestCase):
    def test_every_entry_says_what_it_is_for_and_when_to_use_it(self) -> None:
        for entry in ENTRIES:
            with self.subTest(kind=entry["kind"]):
                for field in ("kind", "for", "use_when", "fields", "example"):
                    self.assertTrue(
                        str(entry.get(field, "")).strip(),
                        f"{entry['kind']} has no `{field}`",
                    )
                self.assertIsInstance(entry["example"], dict)
                self.assertEqual(
                    entry["example"].get("type"),
                    entry["kind"],
                    f"{entry['kind']}'s example is not a block of that kind",
                )

    def test_every_example_carries_its_required_fields(self) -> None:
        for entry in ENTRIES:
            with self.subTest(kind=entry["kind"]):
                for field in entry.get("requires", []):
                    self.assertIn(
                        field,
                        entry["example"],
                        f"{entry['kind']}: the example omits `{field}`, which the entry says is required",
                    )

    def test_every_example_is_the_shape_the_catalogue_accepts(self) -> None:
        # The catalogue's own field rules, at every depth: known kinds and the fields each one
        # cannot be without. The caps, the types and the formulas are the Rust validator's job
        # (`cargo test`, `blocks_check::tests`); this is the half a static read can be sure of.
        for entry in ENTRIES:
            with self.subTest(kind=entry["kind"]):
                self.assertEqual(walk([entry["example"]], "example"), [])

    def test_the_examples_are_not_all_the_same_block(self) -> None:
        # A catalogue where every example is `{"type": "text"}` would pass the checks above.
        shapes = {json.dumps(entry["example"], sort_keys=True) for entry in ENTRIES}
        self.assertEqual(len(shapes), len(ENTRIES))
        self.assertGreater(len({entry["for"] for entry in ENTRIES}), 30)


class TheValidatorIsOneFunctionBehindTwoDoors(unittest.TestCase):
    def test_the_catalogue_is_embedded_and_parsed_once(self) -> None:
        text = read(BLOCKS_CHECK)
        self.assertIn(
            'include_str!("../assets/blocks/catalog.json")',
            text,
            "the catalogue must travel inside the binary, like every other asset",
        )
        self.assertIn("OnceLock", text)

    def test_the_save_path_uses_the_same_validator_as_the_route(self) -> None:
        cards = read(CARDS)
        body = cards.split("pub fn validate_blocks(card: &Value)", 1)[1].split("\n}", 1)[0]
        self.assertIn(
            "blocks_check::validate_card",
            body,
            "validate_blocks must delegate to the one validator, or the save path and the route drift",
        )
        route = read(BLOCKS_CHECK).split("pub async fn validate_route", 1)[1].split("\n}", 1)[0]
        self.assertIn("validate_blocks(", route)

    def test_the_four_routes_exist_and_authenticate(self) -> None:
        main = read(MAIN)
        for route in (
            '"/v1/blocks/catalog"',
            '"/v1/blocks/validate"',
            '"/v1/blocks/recipes"',
            '"/v1/blocks/recipes/{name}"',
        ):
            with self.subTest(route=route):
                self.assertIn(route, main)
        handlers = read(BLOCKS_CHECK)
        for handler in ("catalog_route", "validate_route", "recipes_route", "recipe_route"):
            with self.subTest(handler=handler):
                body = handlers.split(f"pub async fn {handler}(", 1)[1].split("\n}", 1)[0]
                self.assertIn("require_device(&st, &headers)?", body, f"{handler} has no device gate")

    def test_the_route_answers_the_shape_it_promises(self) -> None:
        # `{ok, problems: [{path, kind, field, message}]}` — an app pre-checks against this.
        text = read(BLOCKS_CHECK)
        self.assertIn('"ok": problems.is_empty()', text)
        self.assertIn('"path": self.path', text)
        self.assertIn('"kind": self.kind', text)
        self.assertIn('"field": self.field', text)

    def test_the_real_validator_runs_over_every_example_and_recipe_in_cargo_test(self) -> None:
        # The executable half of "every example validates clean". It lives in `cargo test` because
        # this suite has no Rust toolchain; deleting it would leave the catalogue unchecked, so it
        # is guarded here by name.
        text = read(BLOCKS_CHECK)
        self.assertIn("fn every_catalogue_example_is_a_block_the_host_accepts", text)
        self.assertIn("crate::cards::validate_blocks(", text.split("fn every_catalogue_example", 1)[1])
        self.assertIn("fn every_recipe_is_a_card_the_host_accepts_and_uses_only_known_kinds", text)


class TheRecipesAreStartingPointsThatDraw(unittest.TestCase):
    def files(self) -> list[pathlib.Path]:
        return sorted(path for path in RECIPES.glob("*.json"))

    def test_there_is_a_recipe_for_each_layout_worth_having(self) -> None:
        names = {path.stem for path in self.files()}
        for expected in (
            "monthly-report",
            "dashboard",
            "tracker",
            "checklist-plan",
            "comparison-table",
            "timeline-itinerary",
        ):
            self.assertIn(expected, names, f"the {expected} recipe is missing")

    def test_every_recipe_is_named_after_its_file_and_says_what_it_is_for(self) -> None:
        found = 0
        for path in self.files():
            recipe = json.loads(read(path))
            with self.subTest(recipe=path.name):
                self.assertEqual(recipe.get("name"), path.stem)
                self.assertTrue(str(recipe.get("for", "")).strip(), "a recipe needs a `for`")
                self.assertIsInstance(recipe.get("blocks"), list)
                self.assertGreaterEqual(len(recipe["blocks"]), 2, "one block is not a layout")
                found += 1
        self.assertGreaterEqual(found, 6)

    def test_every_recipe_uses_only_known_kinds_and_keeps_their_required_fields(self) -> None:
        for path in self.files():
            recipe = json.loads(read(path))
            with self.subTest(recipe=path.name):
                self.assertEqual(
                    walk(recipe["blocks"], "blocks"),
                    [],
                    f"{path.name} teaches a block the catalogue refuses",
                )

    def test_every_recipe_is_embedded_by_the_host(self) -> None:
        # A recipe on disk that `blocks_check.rs` does not embed is a recipe no host serves.
        text = read(BLOCKS_CHECK)
        for path in self.files():
            with self.subTest(recipe=path.name):
                self.assertIn(
                    f'"../assets/blocks/recipes/{path.name}"',
                    text,
                    f"{path.name} is not included in RECIPES, so GET /v1/blocks/recipes omits it",
                )

    def test_the_skill_says_what_each_recipe_is_for_and_that_they_are_starting_points(self) -> None:
        skill = read(SKILL)
        self.assertIn("## Recipes", skill, "the agent-blocks skill has no recipes section")
        section = skill.split("## Recipes", 1)[1]
        self.assertRegex(
            section.lower(),
            r"starting point",
            "the skill must say the recipes are starting points, not straitjackets",
        )
        for path in self.files():
            with self.subTest(recipe=path.name):
                self.assertIn(path.stem, section, f"the skill does not mention {path.stem}")


if __name__ == "__main__":
    unittest.main()
