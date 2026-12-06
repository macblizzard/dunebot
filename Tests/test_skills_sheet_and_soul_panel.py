"""The Skills sheet, held to one list — and the Soul pane, held to the persona.

The owner, on the shipped Mac app (2026-12-01): **the Skills panel must show skills only.** Persona,
soul and memory already had panels of their own, so the sheet's *Instructions* section goes away and
the persona moves into the Soul panel. What is guarded here:

* **Skills, in both apps** — one list, from `GET /v1/bots/{bot}/skills`: the line each `SKILL.md` says
  about itself, the switch that sets one aside, **Add skill**, the empty-state sentence, the filter,
  refresh and Done. The title is `Skills · <bot>`.
* **No documents on that sheet** — no persona/soul/memory row, no character count, no
  `GET /v1/bots/{bot}/instructions` read, and no wording that calls a document a skill.
* **The Soul pane carries the persona** — `AppModel.soulFields(for:)` hands the pane two labelled
  fields: the persona, written with `PUT /v1/bots/{bot}/instructions` (no name, `binding.json`'s
  field) and the `soul` document, written with `PUT /v1/bots/{bot}/instructions/soul`. Each field
  says which document it is, and says so again when it holds nothing.
* **Nothing was lost** — persona and `soul` are the Soul pane's, `memory` and `user` the Memory
  pane's, and both panes read the same route the old section listed from.
* **Both apps have the same shape**, because a panel that differs between the two shells is two
  behaviours to keep in step.

This file replaced `test_mac_instructions_and_skills.py`, which pinned the *two-section* layout (the
Instructions rows above the Skills rows, `requiredNames` surviving the filter, a row opening the
shared editor, the title naming both halves). That layout is the defect now: it is why a list of
documents read as a list of skills.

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
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
SOUL_PANE = (ROOT / "Sources" / "DuneUI" / "BotAdminViews.swift").read_text(encoding="utf-8")
FIELD = (ROOT / "Sources" / "DuneKit" / "SoulField.swift").read_text(encoding="utf-8")
KIT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")

SHELLS = {
    "MacBotSettingsSheet": ROOT / "Apps" / "DuneMac" / "Views" / "MacBotSettingsSheet.swift",
    "WorkspaceRoot": ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift",
    "BotSettingsDoor": ROOT / "Apps" / "DuneMobile" / "Views" / "BotSettingsDoor.swift",
    "ConversationScreen": ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift",
}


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
PHONE_CODE = code(PHONE)
MODEL_CODE = code(MODEL)
PANE_SRC = code(SOUL_PANE)

MAC_PANE = block(MAC_CODE, "private var skillsPane: some View", "private func sectionHeading")
PHONE_PANE = block(PHONE_CODE, "private var skillsPane: some View", "private func skillRow")
MAC_SKILL_ROW = block(MAC_CODE, "private func skillRow", "private func setHostSkill")
PHONE_SKILL_ROW = block(PHONE_CODE, "private func skillRow", "private var skillsEmptySentence")

FIELDS = block(MODEL_CODE, "public func soulFields(for bot: BotID) async -> [SoulField]",
               "private func otherDocumentFields")


class TheSkillsSheetIsOneList(unittest.TestCase):
    """What the sheet holds: the harness's skills, from the route that lists them."""

    def test_each_shell_has_one_skills_section(self) -> None:
        self.assertTrue(MAC_PANE, "the Mac's skills pane is gone")
        self.assertTrue(PHONE_PANE, "the phone's skills pane is gone")
        self.assertIn('sectionHeading("Skills"', MAC_PANE)
        self.assertIn('Text("Skills")', PHONE_PANE)
        # One heading, not two: the second `sectionHeading`/`Section`-header is what the documents
        # used to have.
        self.assertEqual(MAC_PANE.count("sectionHeading("), 1)
        self.assertEqual(PHONE_PANE.count("} header: {"), 1)

    def test_the_rows_come_from_the_hosts_skills_route(self) -> None:
        for name, source in (("Mac", MAC_CODE), ("phone", PHONE_CODE)):
            with self.subTest(app=name):
                self.assertIn("hostSkills = try await model.skills(for: bot.id)", source)
        # And the model reaches it through the host client, with no second store to try.
        skills = block(MODEL_CODE, "public func skills(for bot: BotID)", "\n    }")
        self.assertIn("guard let events = botEvents else { throw BotEventsError.notHarnessBacked }",
                      skills)
        self.assertIn("events.getSkills(bot: bot)", skills)
        self.assertIn("ForEach(filteredHostSkills)", MAC_PANE)
        self.assertIn("ForEach(hostSkills)", PHONE_PANE)

    def test_each_row_carries_its_description_line_and_its_switch(self) -> None:
        for name, row in (("Mac", MAC_SKILL_ROW), ("phone", PHONE_SKILL_ROW)):
            with self.subTest(app=name):
                self.assertTrue(row, f"the {name} skill row is gone")
                self.assertIn("if !skill.description.isEmpty {", row)
                self.assertIn("Toggle(", row)
                self.assertIn("get: { skill.enabled }", row)
                self.assertIn("await setHostSkill(skill, enabled: wanted)", row)
                # A description is printed, never invented: no name is composed for a skill whose
                # file says nothing about itself.
                self.assertNotIn("description ?", row)

    def test_the_add_button_the_empty_state_and_the_controls_are_all_here(self) -> None:
        self.assertIn('addTitle: "Add skill", addIdentifier: "skills.add"', MAC_PANE)
        self.assertIn('accessibilityIdentifier("skills.add")', PHONE_CODE)
        for name, pane in (("Mac", MAC_PANE), ("phone", PHONE_PANE)):
            with self.subTest(app=name):
                self.assertIn("Text(skillsEmptySentence)", pane)
        for name, source in (("Mac", MAC_CODE), ("phone", PHONE_CODE)):
            with self.subTest(app=name):
                self.assertIn("has no skills in its harness folder yet", source)
                self.assertIn("Couldn't read this bot's skills", source)
                self.assertIn("Image(systemName: \"arrow.clockwise\")", source)
                self.assertIn('Button("Done") { dismiss() }', source)
        # The Mac's filter and its size; the phone's pull-to-refresh.
        self.assertIn('TextField("Filter", text: $query)', MAC_CODE)
        self.assertIn("refreshable { await load() }", PHONE_CODE)

    def test_one_route_failing_does_not_blank_the_sheet(self) -> None:
        load = block(MAC_CODE, "private func loadHostSkills() async", "private func loadServers")
        self.assertTrue(load, "the Mac reads its skills list nowhere")
        self.assertEqual(load.count("do {"), 1, "one route, one attempt")
        self.assertIn("skillsFailure = Self.sentence(error)", load)
        phone_load = block(PHONE_CODE, "private func loadHostSkills() async", "private func loadServers")
        self.assertTrue(phone_load, "the phone reads its skills list nowhere")
        self.assertIn("skillsFailure = Self.sentence(error)", phone_load)

    def test_the_title_is_the_list_and_the_bot(self) -> None:
        heading = block(MAC_CODE, "private var heading: String {", "private var notice")
        self.assertTrue(heading, "the Mac sheet has no heading of its own")
        self.assertIn("return Kind.skills.title", heading)
        self.assertIn('Text("\\(heading) · \\(bot.displayName)")', MAC_CODE)
        phone_title = block(PHONE_CODE, "private var title: String {", "private var skills")
        self.assertTrue(phone_title, "the phone sheet has no title of its own")
        self.assertIn('"\\(kind.title) · \\(bot.displayName)"', phone_title)
        for name, source in (("Mac", MAC_CODE), ("phone", PHONE_CODE)):
            with self.subTest(app=name):
                self.assertNotIn("Instructions and Skills", source)


class TheSkillsSheetHoldsNoDocuments(unittest.TestCase):
    """The defect: a list of the persona, `soul` and `memory` under a heading that said *Skills*."""

    def test_neither_shell_reads_the_instructions_route(self) -> None:
        for name, source in (("Mac", MAC_CODE), ("phone", PHONE_CODE)):
            with self.subTest(app=name):
                self.assertNotIn("model.instructions(for:", source)
                self.assertNotIn("HostInstructionDocument", source)
                # `usesHostInstructions` is the routing question, not the model; the model's own
                # `HostInstructions` answer is what must not be read here.
                self.assertIsNone(re.search(r"(?<!uses)HostInstructions\b", source))
                self.assertNotIn("instructions?.listing", source)
                self.assertNotIn("requiredNames", source)

    def test_no_persona_soul_or_memory_row_is_drawn(self) -> None:
        for name, pane in (("Mac", MAC_PANE), ("phone", PHONE_PANE)):
            with self.subTest(app=name):
                for forbidden in ("persona", "soul", "memory", "instructionRow", "characters"):
                    self.assertNotIn(forbidden, pane.lower(),
                                     f"the {name} skills pane draws a document row again")

    def test_the_shared_instructions_editor_is_not_opened_from_here(self) -> None:
        for name, source in (("Mac", MAC_CODE), ("phone", PHONE_CODE)):
            with self.subTest(app=name):
                self.assertNotIn("InstructionsEditor(", source)
                self.assertNotIn("showsEditor", source)
                self.assertNotIn("showInstructions", source)

    def test_no_wording_calls_a_document_a_skill(self) -> None:
        # The engine path's explanation is the one sentence that describes what a skill *is*; it
        # used to say "Skills are the instructions this bot can follow", which read as if the
        # instruction documents were the skills.
        for name, source in (("Mac", MAC_CODE), ("phone", PHONE_CODE)):
            with self.subTest(app=name):
                self.assertNotIn("Skills are the instructions", source)
                self.assertNotIn("each one is a folder its harness loads", source)


class TheSoulPaneCarriesThePersona(unittest.TestCase):
    """Where the persona went: its own labelled field in the bot's Soul pane."""

    def test_the_model_builds_the_panes_fields(self) -> None:
        self.assertTrue(FIELDS, "AppModel lost its soul fields")
        self.assertIn("public func soulFields(for bot: BotID) async -> [SoulField]", MODEL_CODE)

    def test_the_persona_is_a_field_of_its_own(self) -> None:
        self.assertIn('id: "persona"', FIELDS)
        self.assertIn('title: "Persona"', FIELDS)
        persona = block(FIELDS, 'id: "persona"', 'id: "soul"')
        self.assertTrue(persona, "the persona is not a field")
        # It is the binding's field, so it goes through `soul`/`saveSoul` — the two calls the pane
        # has always used, which write `PUT …/instructions` with no name.
        self.assertIn("load: { try await self.soul(for: bot) }", persona)
        self.assertIn("save: { try await self.saveSoul($0, for: bot) }", persona)
        # The route is the model's own record, in its doc comment — the field no longer prints
        # its HTTP path under the editor.
        self.assertIn("PUT /v1/bots/{bot}/instructions", MODEL)
        self.assertNotIn("PUT /v1/bots", FIELDS)

    def test_the_soul_document_is_the_other_field(self) -> None:
        soul = FIELDS.split('id: "soul"', 1)[1]
        self.assertIn('title: "Soul"', soul)
        self.assertIn('saveInstruction(text, name: "soul", for: bot)', soul)
        self.assertIn("PUT /v1/bots/{bot}/instructions/soul", MODEL)
        # The route the save goes to names the document, so the two fields cannot write one store.
        self.assertIn('"instructions", name', code(KIT))

    def test_the_pane_draws_a_labelled_editor_per_field_with_its_empty_state(self) -> None:
        pane = block(PANE_SRC, "public struct SoulEditorSheet: View {", "private func draft(for field")
        self.assertTrue(pane, "the soul pane is gone")
        self.assertIn("ForEach(listing) { field in", pane)
        self.assertIn("Text(field.title)", pane)
        # The caption is optional now: a field with nothing to add draws no line under its title.
        self.assertIn("if !field.caption.isEmpty {", pane)
        self.assertIn("Text(field.caption)", pane)
        self.assertIn("TextEditor(text: draft(for: field))", pane)
        # The empty state is the field's own sentence — it names the document rather than leaving a
        # blank box that reads as "nothing to see".
        self.assertIn("Text(field.empty)", pane)
        self.assertIn("Not written yet", FIELDS)
        self.assertIn("let empty: String", code(FIELD))

    def test_every_shell_builds_the_pane_from_the_model(self) -> None:
        for name, path in SHELLS.items():
            source = code(path.read_text(encoding="utf-8"))
            with self.subTest(shell=name):
                self.assertIn("SoulEditorSheet(", source)
                self.assertIn("model.soulFields(for: bot.id)", source)
                # No shell decides a field or a route of its own: that is where a shell could wire
                # the persona's text to the soul's route.
                self.assertNotIn("SoulField(", source)

    def test_the_pane_names_both_host_stores(self) -> None:
        # There is no engine-held bot to give one field to: every bot's persona and `soul` document
        # are the daemon's, and the pane draws both from the model.
        self.assertIn("load: { try await self.soul(for: bot) }", FIELDS)
        self.assertIn('saveInstruction(text, name: "soul", for: bot)', FIELDS)
        self.assertNotIn("profiles.configure", FIELDS)


class NothingTheOldSectionOpenedWentMissing(unittest.TestCase):
    """Every document the old Instructions list could open is still openable somewhere."""

    def test_memory_is_the_memory_panes(self) -> None:
        self.assertIn('public static let memoryName = "memory"', MODEL_CODE)
        self.assertIn('public static let userMemoryName = "user"', MODEL_CODE)
        for name in ("MacBotSettingsSheet", "BotSettingsDoor", "ConversationScreen"):
            source = code(SHELLS[name].read_text(encoding="utf-8"))
            with self.subTest(shell=name):
                self.assertIn("BotMemoryAccess(", source)
                self.assertIn("model.memory(for: bot.id)", source)

    def test_the_soul_document_is_written_through_the_instructions_route(self) -> None:
        save = block(MODEL_CODE, "public func saveInstruction(_ text: String", "\n    }")
        self.assertTrue(save, "AppModel no longer writes an instruction document")
        self.assertIn("events.putInstructions(bot: bot, name: name, text: text)", save)
        # `name: nil` is the persona; a name is a document. Both are the same route, and the pane
        # sends `soul` for the second field.
        self.assertIn("public func saveInstruction", MODEL_CODE)

    def test_a_document_nobody_has_written_opens_empty_rather_than_throwing(self) -> None:
        read = block(MODEL_CODE, "private func instructionDocument(named name: String", "\n    }")
        self.assertTrue(read, "the soul field has no reader of its own")
        self.assertIn("guard case .hostRefused(let status, _) = refusal, status == 404 else { throw refusal }",
                      read)
        self.assertIn('return ""', read)


class BothAppsDrawTheSameSheet(unittest.TestCase):
    """One behaviour, two shells: the same sections, identifiers and route."""

    def test_the_same_pieces_are_in_both(self) -> None:
        for marker in ("private var skillsPane: some View", "private var skillsEmptySentence: String",
                       "private var skillsFooter: String", "private func setHostSkill(",
                       "private var servesInstructions: Bool", "private var servesHostMCP: Bool"):
            with self.subTest(marker=marker):
                self.assertIn(marker, MAC_CODE)
                self.assertIn(marker, PHONE_CODE)

    def test_both_titles_say_skills_and_the_bots_name(self) -> None:
        self.assertIn('Text("\\(heading) · \\(bot.displayName)")', MAC_CODE)
        self.assertIn('"\\(kind.title) · \\(bot.displayName)"', PHONE_CODE)

    def test_the_mac_keeps_its_mcp_pane_and_its_size(self) -> None:
        self.assertIn("if kind == .mcp { return Kind.mcp.title }", MAC_CODE)
        self.assertIn(".frame(width: 560, height: 520)", MAC_CODE)
        # The sheet opens on its list, not on a paragraph about what skills and MCP servers are.
        self.assertNotIn("kind.explanation", MAC_CODE)


class TheDocsSayWhichPanelHoldsWhat(unittest.TestCase):
    def test_one_line_names_each_panel(self) -> None:
        flat = " ".join(APPS_DOC.split())
        self.assertIn("*Skills* holds the folders the bot's harness loads", flat)
        self.assertIn("*Soul and persona* holds the bot's persona", flat)
        self.assertIn("*Memory* holds the `memory` and `user` documents", flat)
        self.assertNotIn("Instructions and Skills", flat)


if __name__ == "__main__":
    unittest.main()
