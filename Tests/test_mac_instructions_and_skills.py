"""The Mac's Skills sheet, held to the shape the phone already has.

A host-served bot's sheet answered one question under two headings' worth of words: it listed the
persona and its documents under a title that said *Skills*, dropped `memory` whenever the bot had
not written it yet, and said nothing at all about the folders the harness was loading (reported with
a screenshot, 2026-12-01). Two sections now, two routes:

* **Instructions** — `GET /v1/bots/{bot}/instructions`, persona then `soul` then `memory`, each with
  its character count, an empty document saying so, and the shared editor behind each row.
* **Skills** — `GET /v1/bots/{bot}/skills`, name and the one line its `SKILL.md` says about itself,
  the name alone when the file says nothing, a sentence when the host lists none.

The title names both, so a list of documents cannot read as a list of skills again.

Swift does not build on this host, so these read the source, the method the other app guards use: a
pane that grows the defect back fails here rather than after a Mac build and a manual look. Comments
are stripped first — a guard a comment can satisfy is not a guard.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MAC = (ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotToolsSheet.swift").read_text(encoding="utf-8")
PHONE = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotToolsSheet.swift").read_text(encoding="utf-8")
KIT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


def code(text: str) -> str:
    """The file with comments removed, so only real code can satisfy a check."""
    without_blocks = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_blocks.splitlines())


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or '' when one of them is gone."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


MAC_CODE = code(MAC)
PANE = block(MAC_CODE, "private var instructionsPane: some View", "private func sectionHeading")
INSTRUCTION_ROW = block(MAC_CODE, "private func instructionRow", "private func skillRow")
SKILL_ROW = block(MAC_CODE, "private func skillRow", "private var editorSheet")


class TheMacSheetReadsInstructionsFirst(unittest.TestCase):
    """Section one: what the bot reads, from the instructions route."""

    def test_the_instructions_section_comes_before_skills(self) -> None:
        self.assertTrue(PANE, "the two-section pane is gone")
        instructions = PANE.index('sectionHeading("Instructions"')
        skills = PANE.index('sectionHeading("Skills"')
        self.assertLess(instructions, skills, "Instructions must be the first section")

    def test_the_rows_come_from_the_hosts_instructions_route(self) -> None:
        self.assertIn("instructions = try await model.instructions(for: bot.id)", MAC_CODE)
        # `listing`, not `documents`: the three names a bot always reads survive a host that has
        # written none of them yet.
        self.assertIn("instructions?.listing", MAC_CODE)
        self.assertIn("ForEach(filteredInstructions)", PANE)

    def test_the_three_names_are_persona_soul_and_memory(self) -> None:
        line = next((line for line in KIT.splitlines()
                     if "public static let requiredNames" in line), "")
        names = re.findall(r'"([a-z]+)"', line)
        self.assertEqual(names, ["persona", "soul", "memory"])

    def test_a_filter_cannot_drop_a_name_the_bot_always_reads(self) -> None:
        filtered = block(MAC_CODE, "private var filteredInstructions", "private var filteredHostSkills")
        self.assertTrue(filtered, "the Instructions section has no filter of its own")
        self.assertIn("HostInstructions.requiredNames.contains($0.name)", filtered)
        # Memory and soul survive any query; the filter only narrows the documents beyond them.
        self.assertIn("|| matching.contains($0.name)", filtered)

    def test_each_row_carries_its_character_count(self) -> None:
        self.assertIn('"\\(document.chars) characters"', INSTRUCTION_ROW)
        # An unwritten document says so instead of a zero that reads like a size.
        self.assertIn("not written yet — this document is empty", INSTRUCTION_ROW)

    def test_a_row_opens_the_shared_editor(self) -> None:
        self.assertIn("showsEditor = true", INSTRUCTION_ROW)
        self.assertIn("InstructionsEditor(persona: instructions.persona", MAC_CODE)


class TheMacSheetHasItsOwnSkillsSection(unittest.TestCase):
    """Section two: what the harness loads, from the skills route — never the documents."""

    def test_the_section_is_named_skills(self) -> None:
        self.assertIn('sectionHeading("Skills"', PANE)

    def test_the_rows_come_from_the_hosts_skills_route(self) -> None:
        self.assertIn("hostSkills = try await model.skills(for: bot.id)", MAC_CODE)
        self.assertIn("ForEach(filteredHostSkills)", PANE)
        # The section must not be fed by the instructions answer, nor by the engine's index.
        self.assertNotIn("instructions?.skills", MAC_CODE)
        self.assertNotIn("ForEach(hostSkills)", PANE)

    def test_a_skill_with_no_description_prints_its_name_alone(self) -> None:
        self.assertIn("if !skill.description.isEmpty {", SKILL_ROW)

    def test_the_empty_state_is_a_sentence(self) -> None:
        empty = block(MAC_CODE, "private var skillsEmptySentence: String {", "private var skillsFooter")
        self.assertTrue(empty, "the Skills section has no empty state")
        self.assertIn("has no skills in its harness folder yet", empty)
        # A refusal is not an empty shelf: the host's own sentence is printed instead.
        self.assertIn("Couldn't read this bot's skills", empty)
        self.assertIn("if let skillsFailure", empty)
        # And the section that draws it uses that sentence rather than an invented label.
        self.assertIn("Text(skillsEmptySentence)", PANE)

    def test_one_route_failing_does_not_blank_the_other(self) -> None:
        load = block(MAC_CODE, "private func loadSetup() async", "private func loadServers")
        self.assertTrue(load, "the two sections are not read together")
        self.assertEqual(load.count("do {"), 2, "instructions and skills each get their own attempt")
        self.assertIn("skillsFailure = Self.sentence(error)", load)
        self.assertIn("instructionDraftFailure = Self.sentence(error)", load)

    def test_a_skill_row_is_the_same_switch_the_phone_has(self) -> None:
        # A host-served skill *does* have an on/off: the host renames its marker file
        # (`SKILL.md` ⇄ `SKILL.md.disabled`), and the phone has drawn that switch since the route
        # existed. The Mac now draws it too — the same host answer, the same shared write.
        self.assertIn("Toggle(", SKILL_ROW)
        self.assertIn("get: { skill.enabled }", SKILL_ROW)
        self.assertIn("await setHostSkill(skill, enabled: wanted)", SKILL_ROW)
        self.assertIn("try await model.setSkill(", MAC_CODE)
        # A document is still not a switch: it is text the bot reads.
        self.assertNotIn("Toggle(", INSTRUCTION_ROW)


class TheTitleNoLongerCallsTheDocumentsSkills(unittest.TestCase):
    def test_the_heading_names_both_sections(self) -> None:
        heading = block(MAC_CODE, "private var heading: String {", "private var notice")
        self.assertTrue(heading, "the sheet has no heading of its own")
        self.assertIn('servesInstructions ? "Instructions and Skills"', heading)

    def test_the_header_prints_the_heading_not_the_kind(self) -> None:
        self.assertIn('Text("\\(heading) · \\(bot.displayName)")', MAC_CODE)
        self.assertNotIn('Text("\\(kind.title) · \\(bot.displayName)")', MAC_CODE)

    def test_the_persona_and_document_count_line_is_gone(self) -> None:
        # "persona + 2 documents" counted the documents as if they were the skills.
        self.assertNotIn("persona + ", MAC_CODE)

    def test_the_phone_keeps_its_own_title(self) -> None:
        self.assertIn('return servesInstructions ? "Instructions and Skills" : Kind.skills.title',
                      code(PHONE))


class TheControlsTheSheetKept(unittest.TestCase):
    def test_the_filter_refresh_and_done_are_still_there(self) -> None:
        self.assertIn('TextField("Filter", text: $query)', MAC_CODE)
        self.assertIn('Image(systemName: "arrow.clockwise")', MAC_CODE)
        self.assertIn('Button("Done") { dismiss() }', MAC_CODE)
        self.assertIn(".keyboardShortcut(.defaultAction)", MAC_CODE)

    def test_the_sheet_keeps_its_mac_size(self) -> None:
        self.assertIn(".frame(width: 560, height: 520)", MAC_CODE)

    def test_the_engine_path_still_has_its_switches(self) -> None:
        self.assertIn('toggleStyle(.switch)', MAC_CODE)
        self.assertIn("await setSkill(skill, enabled: wanted)", MAC_CODE)
        self.assertIn("try await model.setSkill(", MAC_CODE)

    def test_the_mcp_sheet_is_untouched(self) -> None:
        self.assertIn('if kind == .mcp { return Kind.mcp.title }', MAC_CODE)
        self.assertIn('Text(kind.explanation)', MAC_CODE)


class TheDocsSayTheMacHasBothSections(unittest.TestCase):
    def test_the_mac_line_is_written_down(self) -> None:
        self.assertIn("**The Mac's sheet has the same two sections.**", APPS_DOC)
        # Wrapped across lines in the document; compare with its whitespace collapsed.
        self.assertIn("has no skills in its harness folder yet", " ".join(APPS_DOC.split()))


if __name__ == "__main__":
    unittest.main()
