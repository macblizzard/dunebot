"""The `blocks` card kind, pinned at the source.

Swift does not build on every host that runs this suite, so the renderer is checked the only way it
can be here: by reading it. What is checked is what a compiler could not tell you anyway —

* **the spec is covered.** Every `type` in `docs/BLOCKS.md` has a case in the model, an arm in the
  renderer, and an example in `fixtures/blocks/all-blocks.json`. The set is read *from the document*,
  never typed here, so a type added to the spec without a surface turns this file red.
* **nothing is dropped.** A type the build does not know becomes `.unknown(type:raw:)` and draws a
  readable card; a block whose own content is missing still draws a line. The guards prove the arm
  exists rather than that an empty view was left to stand in for it.
* **a bot's string is never markup.** Every string in the renderer reaches `Text(verbatim:)`; the
  one bit of formatting the spec allows — `**bold**` — is split into runs by hand, and no markdown
  parser, no `AttributedString` and no `LocalizedStringKey` is in the target.
* **the interaction is the card's own.** `actions`, `tiles`, `form` and `checklist` call `onSend`,
  which `CardView` builds into a `Card.Action` — the same send path every other card's button uses —
  and each of them draws as text when there is nothing to send with.

The formula grammar has its own file (`test_blocks_formula.py`), because the corpus it is checked
against is shared with the web surface.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SPEC = (ROOT / "docs" / "BLOCKS.md").read_text(encoding="utf-8")
MATRIX = (ROOT / "docs" / "FEATURE_MATRIX.md").read_text(encoding="utf-8")
APPS = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")

TARGET = ROOT / "Sources" / "DuneCards"
MODEL = (TARGET / "BlocksModel.swift").read_text(encoding="utf-8")
FORMULA = (TARGET / "BlocksFormula.swift").read_text(encoding="utf-8")
VIEW = (TARGET / "BlocksView.swift").read_text(encoding="utf-8")
ATOMS = (TARGET / "BlocksAtoms.swift").read_text(encoding="utf-8")
TALK = (TARGET / "BlocksTalk.swift").read_text(encoding="utf-8")
CONTAINERS = (TARGET / "BlocksContainers.swift").read_text(encoding="utf-8")
CHARTS = (TARGET / "BlocksCharts.swift").read_text(encoding="utf-8")
DATA = (TARGET / "BlocksData.swift").read_text(encoding="utf-8")
INTERACTIVE = (TARGET / "BlocksInteractive.swift").read_text(encoding="utf-8")

BLOCK_FILES = {
    "BlocksModel.swift": MODEL,
    "BlocksFormula.swift": FORMULA,
    "BlocksView.swift": VIEW,
    "BlocksAtoms.swift": ATOMS,
    "BlocksTalk.swift": TALK,
    "BlocksContainers.swift": CONTAINERS,
    "BlocksCharts.swift": CHARTS,
    "BlocksData.swift": DATA,
    "BlocksInteractive.swift": INTERACTIVE,
}

CARD_MODEL = (TARGET / "CardModel.swift").read_text(encoding="utf-8")
CARD_VIEW = (TARGET / "CardView.swift").read_text(encoding="utf-8")
CARD_LOADER = (TARGET / "CardLoader.swift").read_text(encoding="utf-8")

MAC = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptRowView.swift").read_text(encoding="utf-8")
IOS = (ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift").read_text(encoding="utf-8")

FIXTURES = ROOT / "fixtures" / "blocks"
ALL_BLOCKS = json.loads((FIXTURES / "all-blocks.json").read_text(encoding="utf-8"))
UNKNOWN = json.loads((FIXTURES / "unknown-block.json").read_text(encoding="utf-8"))


def spec_types() -> list[str]:
    """Every `type` `docs/BLOCKS.md` defines, read out of the document itself.

    Three shapes carry them: the tables (one row per type, the type in the first cell), the atoms
    paragraph (`heading` {`text`} · …), and nothing else — so a type that exists only in a table is
    still found, and a type deleted from the document disappears from here too.
    """
    found: list[str] = []
    for line in SPEC.splitlines():
        if not line.lstrip().startswith("|"):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if not cells:
            continue
        match = re.fullmatch(r"`([a-z][a-z0-9]*)`", cells[0])
        if match:
            found.append(match.group(1))

    # The atoms are a paragraph, not a table: `` `heading` {`text`} · `text` {`text`} … ``. Read from
    # the Atoms section only — a field name elsewhere (`highlight` {`row`}) is not a type.
    atoms = SPEC.split("## Atoms", 1)[1].split("\n## ", 1)[0]
    for match in re.finditer(r"`([a-z][a-z0-9]*)`\s*\{", atoms):
        if match.group(1) not in found:
            found.append(match.group(1))

    # Order kept, duplicates dropped.
    seen: list[str] = []
    for name in found:
        if name not in seen:
            seen.append(name)
    return seen


TYPES = spec_types()

#: The eight `chart` kinds, in the order the spec writes them.
CHART_KINDS = ["line", "bar", "hbar", "donut", "pie", "stacked", "area", "combo"]

#: The spec's icon vocabulary, read the same way it is drawn: one paragraph of backticked names.
_ICON_SECTION = SPEC.split("## Icons", 1)[1]
ICONS = re.findall(r"`([a-z][a-z0-9]*)`", next(part for part in _ICON_SECTION.split("\n\n") if "`mail`" in part))

#: Every call the grammar has, read off the paragraph that names them (`min`, `max`, `emi(p, …)`, …).
GRAMMAR_FUNCTIONS = sorted(set(re.findall(r"`([a-z_]+)\(", SPEC)))


class TheSpecIsCovered(unittest.TestCase):
    def test_the_document_names_the_types_the_guards_check(self) -> None:
        # A vacuous set would make every guard below pass over nothing.
        self.assertGreaterEqual(len(TYPES), 36, TYPES)
        for name in ("section", "chart", "calculator", "simulate", "callout", "bar", "image", "flow"):
            self.assertIn(name, TYPES, name)
        self.assertEqual(len(CHART_KINDS), 8)

    def test_every_spec_type_is_a_model_case(self) -> None:
        for name in TYPES:
            with self.subTest(block=name):
                # Declared as a case…
                self.assertIn(f"case {name}", MODEL, f"`{name}` has no case in BlocksBlock")
                # …decoded from its own wire name…
                self.assertIn(f'case "{name}":', MODEL, f"`{name}` has no decode arm")
                # …and named back out, which is what the fallback and the guards read.
                self.assertIn(f'return "{name}"', MODEL, f"`{name}` has no typeName")

    def test_every_spec_type_has_a_renderer_arm(self) -> None:
        for name in TYPES:
            with self.subTest(block=name):
                self.assertIn(f"case .{name}", VIEW, f"`{name}` has no arm in the renderer")
                # An arm that draws nothing is the failure this kind must never have.
                self.assertNotIn("EmptyView()", VIEW, "the renderer has an empty arm")

    def test_every_case_in_the_document_has_a_switch_arm(self) -> None:
        # Stated as one claim: the decode switch, the renderer switch and the spec's own list are the
        # same set — nothing in the document is unhandled and nothing handled is missing from it.
        decoded = set(re.findall(r'case "([a-z][a-z0-9]*)":', MODEL))
        rendered = set(re.findall(r"case \.([a-z][a-z0-9]*)[:(]", VIEW))
        missing_decode = [name for name in TYPES if name not in decoded]
        missing_render = [name for name in TYPES if name not in rendered]
        self.assertEqual(missing_decode, [], "types in docs/BLOCKS.md with no decode arm")
        self.assertEqual(missing_render, [], "types in docs/BLOCKS.md with no render arm")
        # `divider` and `unknown` are the two arms that carry no payload of their own name; the rest
        # of the extra arms are the containers' helpers, so the rendered set is never *smaller*.
        self.assertIn("unknown", rendered)

    def test_the_document_has_accessors_for_every_type(self) -> None:
        # `titleText` is what a collapsed section, a card title and a fallback read. Its switch is
        # exhaustive over the enum in Swift, so `default:` here would hide a case — there is none.
        self.assertIn("var titleText: String?", MODEL)
        self.assertIn("var fallbackSummary: String", MODEL)
        self.assertNotIn("default:\n            return nil", MODEL.split("var titleText", 1)[1].split("var fallbackSummary", 1)[0])

    def test_every_chart_kind_is_decoded_and_named(self) -> None:
        declaration = "case line, bar, hbar, donut, pie, stacked, area, combo"
        self.assertIn(declaration, MODEL)
        # Every kind the spec lists is on that one line, and nothing else is.
        self.assertEqual(declaration.replace("case ", "").split(", "), CHART_KINDS)

    def test_the_fixture_covers_every_type_and_kind(self) -> None:
        present = {block["type"] for block in ALL_BLOCKS["blocks"]}
        self.assertEqual(sorted(set(TYPES) - present), [], "a type with no example in the fixture")
        self.assertEqual(sorted(present - set(TYPES)), [], "the fixture invented a type")

        kinds = {block.get("kind") for block in ALL_BLOCKS["blocks"] if block["type"] == "chart"}
        self.assertEqual(sorted(kinds & set(CHART_KINDS)), sorted(CHART_KINDS),
                         "the fixture does not draw every chart kind")
        # The spec's own limits: 1–60 blocks in a document.
        self.assertGreaterEqual(len(ALL_BLOCKS["blocks"]), 1)
        self.assertLessEqual(len(ALL_BLOCKS["blocks"]), 60)
        self.assertEqual(ALL_BLOCKS["kind"], "blocks")

    def test_the_fixture_formulas_only_call_the_grammar(self) -> None:
        # A calculator's `outputs` and a simulate's `piles` are the grammar's only inputs. If the
        # fixture calls something the grammar does not have, the shared corpus is being checked
        # against a document no surface can draw.
        formulas: list[str] = []
        for block in ALL_BLOCKS["blocks"]:
            if block["type"] == "calculator":
                formulas += [output["formula"] for output in block["outputs"]]
                formulas += [series["formula"] for series in block.get("chart", {}).get("series", [])]
            if block["type"] == "simulate":
                formulas += [pile["formula"] for pile in block.get("view", {}).get("piles", [])]
        self.assertGreaterEqual(len(formulas), 4)

        called = {name for formula in formulas for name in re.findall(r"([a-z_]+)\s*\(", formula)}
        self.assertEqual(sorted(called - set(GRAMMAR_FUNCTIONS)), [],
                         "the fixture calls a function the grammar does not have")


class AnUnknownTypeIsDrawn(unittest.TestCase):
    def test_the_model_keeps_the_raw_block(self) -> None:
        self.assertIn("case unknown(type: String, raw: String)", MODEL)
        # The default arm builds it from the block exactly as the document wrote it.
        tail = MODEL.split('        default:', 1)[1]
        self.assertIn("return .unknown(type: type, raw: value.compactJSON)", tail)
        self.assertIn("var compactJSON: String", MODEL)

    def test_the_renderer_draws_it_and_not_an_empty_space(self) -> None:
        self.assertIn("case .unknown(let type, let raw):", VIEW)
        self.assertIn("BlocksUnknownView(type: type, raw: raw, summary: block.fallbackSummary, theme: theme)", VIEW)

        self.assertIn("struct BlocksUnknownView", TALK)
        body = TALK.split("struct BlocksUnknownView", 1)[1]
        self.assertIn("Text(verbatim: line)", body)
        self.assertNotIn("EmptyView()", body)
        # The block's own name is said, so a reader knows what did not draw.
        self.assertIn("A newer Dunebot may draw this", body)

    def test_the_fallback_reads_a_title_before_it_reads_json(self) -> None:
        summary = MODEL.split("var fallbackSummary", 1)[1]
        for key in ('"title"', '"text"', '"label"', '"caption"'):
            self.assertIn(key, summary, key)
        self.assertIn("this version of Dunebot cannot draw", summary)

    def test_the_fixture_proves_it_with_a_type_no_build_knows(self) -> None:
        types = [block["type"] for block in UNKNOWN["blocks"]]
        self.assertIn("hologram", types)
        self.assertNotIn("hologram", TYPES, "the fixture's unknown type is in the spec")
        # Blocks on both sides of it, so the guard really is "the rest still draws".
        self.assertGreaterEqual(len(types), 3)
        self.assertEqual(types[0], "heading")
        self.assertEqual(types[-1], "text")

    def test_an_empty_document_draws_a_line_too(self) -> None:
        # Only reachable from a card decoded before this build — but a card with nothing in it must
        # still say so rather than collapse to a zero-height shape.
        self.assertIn("This answer has no blocks to draw.", VIEW)


class NothingIsMarkup(unittest.TestCase):
    def test_no_markdown_or_attributed_string_anywhere_in_the_renderer(self) -> None:
        for name, source in BLOCK_FILES.items():
            with self.subTest(file=name):
                for banned in ("AttributedString", "LocalizedStringKey", "MarkdownUI", "markdown(",
                               "innerHTML", "<script"):
                    self.assertNotIn(banned, source, f"{name}: {banned}")

    def test_every_text_comes_from_the_verbatim_initialiser(self) -> None:
        for name, source in BLOCK_FILES.items():
            if name in ("BlocksModel.swift", "BlocksFormula.swift"):
                continue
            with self.subTest(file=name):
                # `Text("…")` picks the localised-string initialiser, which parses markdown; a bot's
                # string must never reach it. The rule is one initialiser, everywhere.
                # `valueText(`/`outputText(` are function names, not the initialiser: a letter
                # before `Text(` is not a draw.
                offenders = [match.group(0) for match in re.finditer(r"(?<![A-Za-z])Text\((?!verbatim:)", source)]
                self.assertEqual(offenders, [], f"{name} draws a string as a localised key")
                self.assertIn("Text(verbatim:", source, f"{name} draws no text at all — vacuous")

    def test_bold_is_the_only_formatting_and_it_is_split_by_hand(self) -> None:
        self.assertIn('components(separatedBy: "**")', ATOMS)
        self.assertIn("struct BlocksRun", ATOMS)
        self.assertIn("fontWeight(run.bold ? .semibold : .regular)", ATOMS)
        # An unmatched marker keeps its asterisks rather than eating the rest of the sentence.
        self.assertIn('previous + "**" + tail', ATOMS)

    def test_images_are_https_and_go_through_the_one_loader(self) -> None:
        self.assertIn('scheme == "http" || scheme == "https"', MODEL)
        self.assertIn("url.user == nil, url.password == nil", MODEL)
        self.assertIn("CardImageLoader.image(for: url)", ATOMS)
        for name, source in BLOCK_FILES.items():
            self.assertNotIn("URLSession", source, f"{name} opened a second image path")
            self.assertNotIn("AsyncImage", source, f"{name} opened a second image path")


class Icons(unittest.TestCase):
    def test_every_name_in_the_spec_resolves_to_a_symbol(self) -> None:
        self.assertGreaterEqual(len(ICONS), 30, ICONS)
        table = VIEW.split("static let symbols", 1)[1].split("= [", 1)[1].split("]", 1)[0]
        for name in ICONS:
            with self.subTest(icon=name):
                self.assertIn(f'"{name}":', table, f"`{name}` has no SF Symbol")

    def test_an_unknown_name_draws_a_dot_and_is_not_a_refusal(self) -> None:
        self.assertIn('static let fallback = "circle.fill"', VIEW)
        self.assertIn("return fallback", VIEW)
        self.assertNotIn("throw", VIEW.split("enum BlocksIcons", 1)[1].split("struct BlocksIcon", 1)[0])


class TheInteractionIsTheCards(unittest.TestCase):
    def test_the_card_hands_blocks_the_same_action_path(self) -> None:
        self.assertIn("BlocksCard(card: card, theme: theme, onSend: blockSend)", CARD_VIEW)
        # …which is a `Card.Action`, exactly what an approval's button sends.
        send = CARD_VIEW.split("private var blockSend", 1)[1]
        self.assertIn("guard let onAction else { return nil }", send)
        self.assertIn("onAction(Card.Action(label: BlocksFormat.clip(text, to: 40), send: text))", send)

    def test_each_speaking_block_sends_what_the_card_names(self) -> None:
        # `actions` sends its `run`, `tiles` its `run` or `ask`, a form its answers, a checklist the
        # item it ticked.
        self.assertIn("onSend(item.run)", TALK)                     # actions
        self.assertIn("onSend(ask)", TALK)                          # tiles
        self.assertIn("onSend(composed())", INTERACTIVE)            # form
        self.assertIn("onSend(item.text)", INTERACTIVE)             # checklist
        # A form's message is its title and one line per field: the words the card named, not a dump
        # of ids.
        composed = INTERACTIVE.split("private func composed()", 1)[1]
        self.assertIn('lines.append("\\(field.label): \\(answer)")', composed)

    def test_a_read_only_surface_draws_them_as_text(self) -> None:
        for name, source in (("BlocksTalk.swift", TALK), ("BlocksInteractive.swift", INTERACTIVE)):
            with self.subTest(file=name):
                self.assertIn("if let onSend", source, "an interactive block cannot be read-only")
        # Four blocks, four read-only branches: actions, tiles, form, checklist.
        self.assertIn("read-only: what could be pressed, said", TALK.lower())
        self.assertIn("read-only: the questions and the answers", INTERACTIVE.lower())
        self.assertIn("read-only: the box is a mark, not a control", INTERACTIVE.lower())

    def test_a_resolved_card_copy_keeps_its_blocks(self) -> None:
        # `CardLoader.choose` copies the card to tick a button; a copy that dropped the blocks would
        # cache a document that cannot draw itself.
        self.assertIn("blocks: card.blocks", CARD_LOADER)


class OneRendererForBothApps(unittest.TestCase):
    def test_the_renderer_lives_in_one_file(self) -> None:
        owners = [path.name for path in TARGET.glob("*.swift") if "public struct BlocksCard" in path.read_text()]
        self.assertEqual(owners, ["BlocksView.swift"])

    def test_each_app_only_calls_the_shared_card_view(self) -> None:
        for name, app in (("macOS", MAC), ("iOS", IOS)):
            with self.subTest(app=name):
                self.assertIn("CardView(model: model, theme: cardTheme)", app)
                self.assertNotIn("BlocksCard", app, "a per-app block renderer is the drift this blocks")
                self.assertNotIn("BlocksBlock", app)
                self.assertNotIn("BlockChart", app)

    def test_the_card_view_dispatches_the_kind(self) -> None:
        self.assertIn("case .blocks:", CARD_VIEW)


class Decoding(unittest.TestCase):
    def test_a_blocks_document_needs_no_schema_title_or_status(self) -> None:
        validated = CARD_MODEL.split("func validated()", 1)[1]
        # The branch comes before the card.v1 guards, because a blocks document has none of them.
        branch = validated.index("if kind == .blocks {")
        self.assertLess(branch, validated.index('schema == "card.v1"'))
        self.assertIn("guard let document = BlocksDocument.decode(blocks: blocks ?? []) else { return failure }", validated)
        self.assertIn("static func decode(blocks raw: [BlocksJSON]) -> BlocksDocument?", MODEL)

    def test_the_document_is_decoded_from_json_and_never_throws(self) -> None:
        self.assertIn("public enum BlocksJSON: Sendable, Equatable", MODEL)
        self.assertIn("public init(from decoder: Decoder) throws", MODEL)
        self.assertIn("guard let value = try? JSONDecoder().decode(BlocksJSON.self, from: data) else { return nil }", MODEL)
        # An unknown *field* is ignored for free: one reader, not a struct per shape.
        self.assertIn("struct BlocksReader", MODEL)

    def test_the_kind_is_on_the_shared_model_not_the_apps(self) -> None:
        self.assertIn("case blocks", CARD_MODEL)
        for name, app in (("macOS", MAC), ("iOS", IOS)):
            self.assertNotIn("case blocks", app, name)

    def test_a_number_that_is_a_string_is_not_a_number(self) -> None:
        # The spec's rule: numbers are JSON numbers. The reader asks for `.number` and nothing else,
        # so `"value": "12"` is absent rather than coerced.
        self.assertIn("if case .number(let value) = self, value.isFinite { return value }", MODEL)
        self.assertIn("guard value.isFinite else { return \"0\" }", MODEL)

    def test_a_missing_block_list_is_a_broken_card_and_says_so(self) -> None:
        self.assertIn("guard !blocks.isEmpty else { return nil }", MODEL)
        self.assertIn("CardModel.unavailableMessage", CARD_MODEL)


class Docs(unittest.TestCase):
    def test_the_apps_doc_says_blocks_draw_on_both(self) -> None:
        self.assertIn("blocks", APPS.lower())
        line = [row for row in APPS.splitlines() if "blocks" in row and "DuneCards" in row]
        self.assertTrue(line, "docs/APPS.md has no line for the blocks card")

    def test_the_feature_matrix_has_a_row(self) -> None:
        rows = [row for row in MATRIX.splitlines()
                if row.lstrip().startswith("|") and "BlocksCard" in row]
        self.assertEqual(len(rows), 1, "one row for the blocks renderer")
        row = rows[0]
        self.assertIn("BlocksView.swift", row)
        self.assertIn("`GET /v1/cards/{card_id}`", row)
        self.assertIn("| host |", row)
        # Every file the row names must exist; `test_feature_matrix` checks this too, and this is the
        # near-miss it would catch too late (after a doc edit).
        for candidate in re.findall(r"([A-Za-z0-9_./-]+\.swift)", row):
            self.assertTrue((ROOT / candidate).is_file(), candidate)


# One guard per block type, generated from the document so a type added to `docs/BLOCKS.md` arrives
# with its own test rather than silently joining a loop. A failure names the block.
def _guard_for(block_type: str):
    def guard(self: unittest.TestCase) -> None:
        # Decoded: a case, its wire name, and the name it reports back.
        self.assertIn(f"case {block_type}", MODEL, f"`{block_type}` has no case in BlocksBlock")
        self.assertIn(f'case "{block_type}":', MODEL, f"`{block_type}` has no decode arm")
        # Drawn: an arm in the one renderer both apps use.
        self.assertIn(f"case .{block_type}", VIEW, f"`{block_type}` has no arm in the renderer")
        # Shown: the fixture both surfaces are checked against carries one.
        self.assertIn(block_type, {block["type"] for block in ALL_BLOCKS["blocks"]},
                      f"`{block_type}` has no example in fixtures/blocks/all-blocks.json")

    guard.__name__ = f"test_the_{block_type}_block_is_decoded_drawn_and_exemplified"
    guard.__doc__ = f"`{block_type}`: a case, a render arm and a fixture example."
    return guard


for _block_type in TYPES:
    setattr(TheSpecIsCovered, f"test_the_{_block_type}_block_is_decoded_drawn_and_exemplified",
            _guard_for(_block_type))


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
