"""The phone's Skills, MCP and Library sheets, and the Routines sentence.

Four reports from one iPhone on the shipped 0.1.715 build (2026-12-01):

**1. Done did nothing — on Skills, MCP and Library, and only those three.** Those are the sheets that
carry `duneSwipeToDismiss()`, and its first version laid a transparent 44 pt band over the top of the
sheet with `.contentShape(Rectangle())`. A sheet's top 44 pt *is* its navigation bar, so the band took
the hit test for the whole strip and the Done button underneath never received a tap. The guard lives
with the modifier (`test_window_language`); this file pins the other half — that each of the three
sheets has a Done that dismisses, and that nothing else is laid over its own toolbar.

**2. No way to switch a skill or an MCP server off.** A host-served bot's skills are directories in its
harness home and its MCP servers are the host's own record, so both panes were a reading list. The
host grew the routes (`PATCH …/skills/{name}`, `PATCH …/mcp-servers/{name}`) and each row grew a
switch whose value is the host's answer.

**3. No way to add a skill.** `POST /v1/bots/{bot}/skills` writes the `SKILL.md`; the sheet gets a
button and a form. The name rules are the route's — the form does not keep a second copy of them.

**4. Routines printed a raw error.** On 0.1.715 a Dunebot host had no routines at all: the per-bot
route translated the engine's `cron.manage`, and with no engine behind it the sheet showed
`502 engine unreachable: IO error: Connection refused…` verbatim. That route now answers one sentence
naming `cron.manage`, and the sheet draws it as its content instead of an error over an empty list.

The host has since grown its own scheduler (`duned/src/routines_host.rs`, `Tests/test_host_routines.py`),
so `/v1/routines` is the route a host bot reads and this per-bot sentence is the **fallback** — kept,
and still guarded here, because an app talking to an older daemon (or an engine profile on a host with
an engine) still reaches it. The matrix row moved from `engineOnly` to `host` for that reason: the
guards below pin the sentence and the two refusals that fall back, not a claim that the host has no
scheduler.

Swift and Rust do not build on this host, so these read the sources: they fail the moment a pane grows
the defect again rather than after a ten-minute build and a manual look. Comments are stripped first —
a guard a comment can satisfy is not a guard.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(path: str) -> str:
    return (ROOT / path).read_text(encoding="utf-8")


def code(text: str) -> str:
    """The file with comments removed, so only real code can satisfy a check."""
    without_blocks = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_blocks.splitlines())


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one of them is gone."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


TOOLS = code(read("Apps/DuneMobile/Views/BotToolsSheet.swift"))
LIBRARY = code(read("Apps/DuneMobile/Views/WorkspaceSheet.swift"))
ROUTINES_SHEET = code(read("Sources/DuneUI/BotRoutinesSheet.swift"))
SHEET_LANGUAGE = code(read("Sources/DuneUI/SheetLanguage.swift"))
KIT = code(read("Sources/DuneKit/BotEventsClient.swift"))
POINTER = code(read("Sources/DuneKit/EndlessSessionPointer.swift"))
HOST_ROUTE = code(read("Sources/DuneKit/HostRoute.swift"))
MODEL = code(read("Sources/DuneAppKit/AppModel.swift"))
DUNED_SKILLS = code(read("duned/src/bot_skills.rs"))
DUNED_MCP = code(read("duned/src/bot_mcp.rs"))
DUNED_ROUTINES = code(read("duned/src/routines.rs"))
DUNED_MAIN = code(read("duned/src/main.rs"))
MATRIX = read("docs/FEATURE_MATRIX.md")
APPS_DOC = read("docs/APPS.md")


class DoneDismissesOnAllThreeSheets(unittest.TestCase):
    """Report 1: the button is there, pressing it does nothing — on exactly these three sheets."""

    SHEETS = {
        "Skills and MCP": ("BotToolsSheet", TOOLS, "tools.done"),
        "Library": ("WorkspaceSheet", LIBRARY, None),
    }

    def test_each_sheet_has_a_done_that_dismisses(self) -> None:
        for name, (type_name, source, identifier) in self.SHEETS.items():
            with self.subTest(sheet=name):
                self.assertIn(f"struct {type_name}: View", source)
                self.assertIn('Button("Done") { dismiss() }', source)

    def test_the_done_button_is_not_inside_a_conditional_toolbar(self) -> None:
        # The Mac's lesson (`BotRoutinesSheet`): a toolbar item whose *first* member is conditional
        # collapsed and took Done with it. Done is drawn unconditionally; the + is the guest.
        for name, (_type, source, identifier) in self.SHEETS.items():
            with self.subTest(sheet=name):
                bar = block(source, "ToolbarItem(placement: .topBarTrailing)", "ToolbarItem(placement: .topBarLeading)")
                self.assertTrue(bar, f"{name} lost its trailing toolbar item")
                self.assertIn('Button("Done") { dismiss() }', bar)
                # The identifier is on the sheet's Done, so a UI test can name it.
                if identifier:
                    self.assertIn(f'accessibilityIdentifier("{identifier}")', bar)

    def test_nothing_is_laid_over_the_sheets_toolbar(self) -> None:
        # The cause, stated as a guard: the swipe modifier must add a gesture and no overlay band.
        # A band over the top 44 pt is a band over the navigation bar.
        strip = SHEET_LANGUAGE.split("struct DuneSwipeToDismiss", 1)[1]
        self.assertIn("simultaneousGesture(", strip)
        self.assertNotIn("overlay(alignment: .top)", strip)
        self.assertNotIn("allowsHitTesting", strip)
        for name, (_type, source, _id) in self.SHEETS.items():
            with self.subTest(sheet=name):
                self.assertIn(".duneSwipeToDismiss()", source)

    def test_the_sheet_is_dismissed_by_the_environment_and_not_a_flag(self) -> None:
        # A `.sheet(isPresented:)` whose binding is never reset is the other way Done dies: the flag
        # goes false on dismiss (SwiftUI owns that), but a sheet that "closes" by setting a flag
        # *inside* the child would need the binding plumbed in. The three sheets use `dismiss`.
        for name, (_type, source, _id) in self.SHEETS.items():
            with self.subTest(sheet=name):
                self.assertIn("private var dismiss", source)
                self.assertNotIn("showSkills = false", source)
                self.assertNotIn("showMCP = false", source)
                self.assertNotIn("showWorkspace = false", source)


class SkillsAndMCPSwitchOff(unittest.TestCase):
    """Report 2: a switch per row, honest about what the host accepted."""

    def test_a_skill_row_has_a_switch_drawn_from_the_hosts_value(self) -> None:
        row = block(TOOLS, "private func skillRow(_ skill: HostSkill) -> some View {",
                    "/// What the Skills section says with no rows.")
        self.assertTrue(row, "the host skills row is gone")
        self.assertIn("Toggle(isOn: Binding(", row)
        # The switch reads the host's answer, not a local optimistic flag.
        self.assertIn("get: { skill.enabled }", row)
        self.assertIn("await setHostSkill(skill, enabled: wanted)", row)
        self.assertIn(".disabled(busySkill != nil)", row)

    def test_a_skill_switch_is_a_host_write_not_a_display_filter(self) -> None:
        write = block(TOOLS, "private func setHostSkill(_ skill: HostSkill, enabled: Bool) async {",
                      "// MARK: A host-served bot: its MCP servers")
        self.assertTrue(write, "the skill switch has no write behind it")
        self.assertIn("try await model.setSkill(skill.name, enabled: enabled, for: bot.id)", write)
        # The row takes what came back; a refusal is the host's sentence, not a banner of our own.
        self.assertIn("hostSkills[index] = updated", write)
        self.assertIn("writeFailure = Self.sentence(error)", write)

    def test_an_mcp_row_has_a_switch_drawn_from_the_hosts_value(self) -> None:
        row = block(TOOLS, "private func serverRow(_ server: HostMCPServer) -> some View {",
                    "private var serversEmptySentence")
        self.assertTrue(row, "the host MCP row is gone")
        self.assertIn("Toggle(isOn: Binding(", row)
        self.assertIn("get: { server.enabled }", row)
        self.assertIn("await setHostServer(server, enabled: wanted)", row)

    def test_an_mcp_switch_is_a_host_write(self) -> None:
        write = block(TOOLS, "private func setHostServer(_ server: HostMCPServer, enabled: Bool) async {",
                      "/// A refused write")
        self.assertTrue(write, "the MCP switch has no write behind it")
        self.assertIn("try await model.setMCPServer(server.name, enabled: enabled, for: bot.id)", write)
        self.assertIn("hostServers[index] = updated", write)

    def test_the_mcp_pane_reads_its_own_route(self) -> None:
        # Before this, an MCP sheet on a host-served bot went through `profiles.describe`, which a
        # Dunebot host does not have: it drew an error over a bot whose servers were in a file.
        self.assertIn("kind == .mcp && model.usesHostInstructions(bot.id)", TOOLS)
        self.assertIn("serversPane", TOOLS)
        self.assertIn("hostServers = try await model.mcpServers(for: bot.id)", TOOLS)

    def test_the_client_calls_the_two_patch_routes(self) -> None:
        self.assertIn('tail: ["skills", name]', KIT)
        self.assertIn('tail: ["mcp-servers", name]', KIT)
        self.assertIn('"/v1/bots/{profile}/mcp-servers"', DUNED_MAIN)
        self.assertIn("bot_skills::set_enabled", DUNED_MAIN)
        self.assertIn("bot_mcp::set_enabled", DUNED_MAIN)
        self.assertIn("public func setSkillEnabled(", KIT)
        self.assertIn("public func setMCPServerEnabled(", KIT)

    def test_the_host_switch_is_a_rename_the_harness_itself_ignores(self) -> None:
        # The mechanism, pinned where a reader looks for it: `SKILL.md` ⇄ `SKILL.md.disabled`.
        self.assertIn('pub const SKILL_OFF_FILE: &str = "SKILL.md.disabled";', DUNED_SKILLS)
        self.assertIn("std::fs::rename(&skill.file, &target)", DUNED_SKILLS)
        # And the list reports the state, so a reopened sheet cannot draw it as on.
        self.assertIn('"enabled": enabled', DUNED_SKILLS)

    def test_the_host_mcp_store_is_private_and_is_what_the_session_gets(self) -> None:
        self.assertIn('pub const SERVERS_FILE: &str = "mcp-servers.json";', DUNED_MCP)
        self.assertIn(".mode(0o600)", DUNED_MCP)
        # One reader for the turn and the pane: a server switched off here is off in the session.
        self.assertIn("pub fn session_entries(", DUNED_MCP)
        self.assertIn("crate::bot_mcp::session_entries(&bot.harness_home)",
                      read("duned/src/harness/mod.rs"))
        self.assertIn("crate::bot_mcp::session_entries(&bound.harness_home)",
                      read("duned/src/harness/prewarm.rs"))

    def test_the_switch_footer_is_the_count_and_no_claim(self) -> None:
        # ACP hands a session its servers once. The footer says how many are on and nothing about
        # when a change lands, so it cannot imply the change reaches a turn already running.
        footer = block(TOOLS, "private var serversFooter: String {", "private func setHostServer")
        self.assertIn('"\(on) of \(hostServers.count) on."', footer)
        self.assertNotIn("next session", footer)


class AddASkill(unittest.TestCase):
    """Report 3: a button, a form, and the host's rules rather than ours."""

    def test_the_sheet_has_an_add_button_on_a_host_served_bot(self) -> None:
        bar = block(TOOLS, "ToolbarItem(placement: .topBarTrailing)", "ToolbarItem(placement: .topBarLeading)")
        self.assertIn("Image(systemName: \"plus\")", bar)
        self.assertIn('accessibilityIdentifier("skills.add")', bar)
        self.assertIn("if canAddSkill {", bar)
        self.assertIn("private var canAddSkill: Bool { servesInstructions }", TOOLS)

    def test_the_form_collects_a_name_a_description_and_an_optional_body(self) -> None:
        form = block(TOOLS, "private struct NewSkillSheet: View {", "private func save() async {")
        self.assertTrue(form, "the Add skill form is gone")
        self.assertIn("newSkill.name", form)
        self.assertIn("newSkill.description", form)
        self.assertIn("newSkill.body", form)
        self.assertIn("axis: .vertical", form)

    def test_the_form_creates_through_the_route_and_prints_its_refusal(self) -> None:
        self.assertIn("model.addSkill(name: name, description: summary,", TOOLS)
        form = block(TOOLS, "private func save() async {", "            if let localized")
        self.assertIn("try await create(", TOOLS)
        self.assertIn("failure = description", TOOLS)

    def test_the_form_keeps_no_rule_of_its_own(self) -> None:
        # The name is only checked for emptiness: lowercase, hyphens and uniqueness are the route's,
        # and two validators are two chances to disagree.
        form = block(TOOLS, "private var canSave: Bool {", "var body: some View {")
        self.assertIn("isEmpty", form)
        for rule in ("contains(\"-\")", "lowercased()", "isLowercase", "hasSuffix"):
            self.assertNotIn(rule, form)

    def test_the_host_validates_the_name_and_refuses_in_a_sentence(self) -> None:
        self.assertIn("pub fn valid_skill_name(", DUNED_SKILLS)
        self.assertIn("fn name_refusal(name: &str) -> String {", DUNED_SKILLS)
        refusal = block(DUNED_SKILLS, "fn name_refusal(name: &str) -> String {", "fn bad(")
        self.assertIn("lowercase letters, digits and hyphens", refusal)
        # A duplicate is a refusal with a sentence, not an overwrite.
        self.assertIn("already exists for", DUNED_SKILLS)
        self.assertIn("StatusCode::CONFLICT", DUNED_SKILLS)

    def test_the_host_writes_the_file_the_harness_reads_with_private_modes(self) -> None:
        self.assertIn("fn skill_file_text(name: &str, description: &str, body: &str) -> String {",
                      DUNED_SKILLS)
        self.assertIn('.mode(0o600)', DUNED_SKILLS)
        self.assertIn("Permissions::from_mode(0o700)", DUNED_SKILLS)
        # The path in the answer is the **driver's** skills root, not a hard-coded Claude one: an
        # `omp` bot writes to `.omp/agent/skills`, and a reply naming `.claude/skills` would be a
        # path that bot's harness never reads.
        self.assertIn('format!("{}/{name}/{SKILL_FILE}", skills_relative_dir(&st.home, &bot))',
                      DUNED_SKILLS)


class RoutinesSaysWhatItNeeds(unittest.TestCase):
    """Report 4: no 502, no raw JSON — one sentence naming `cron.manage`."""

    def test_the_host_has_one_sentence_and_names_the_engine_method(self) -> None:
        sentence = re.search(
            r'pub const NO_ENGINE_SENTENCE: &str = "(.*?)";', DUNED_ROUTINES, re.S)
        self.assertIsNotNone(sentence, "the routines sentence is gone")
        assert sentence is not None
        text = " ".join(sentence.group(1).split())
        self.assertIn("cron.manage", text)
        self.assertIn("engine", text)
        self.assertNotIn("{", text)
        self.assertNotIn("502", text)
        self.assertNotIn("404", text)

    def test_every_routines_route_answers_it_instead_of_the_socket_error(self) -> None:
        # The per-bot proxy's four verbs — list, create, pause/resume and delete — each map the
        # socket error through the one function. The count is pinned because a fifth mapping added
        # quietly is a route answering two different sentences; the host's own five verbs live in
        # `routines_host.rs` and never reach this mapping at all.
        # Three now: `list_routines` always reads the host's own routines, so it takes no engine
        # path to map. The remaining three (create, pause/resume, delete) still answer through the
        # one sentence.
        self.assertEqual(DUNED_ROUTINES.count(".map_err(engine_failure)?;"), 3)
        for verb in ("pub async fn list_routines(", "pub async fn create_routine(",
                     "pub async fn set_routine_state(", "pub async fn delete_routine("):
            with self.subTest(verb=verb):
                self.assertIn(verb, DUNED_ROUTINES)
        self.assertIn("StatusCode::SERVICE_UNAVAILABLE", DUNED_ROUTINES)
        self.assertIn('"code": "engine_only"', DUNED_ROUTINES)
        # And the host's own store does not answer it: it is not a translation, it is the scheduler.
        host = code(read("duned/src/routines_host.rs"))
        self.assertNotIn("engine_failure", host)
        self.assertNotIn("engine_only", host)

    def test_an_engine_refusal_is_stripped_of_its_json(self) -> None:
        self.assertIn("fn one_sentence(message: &str) -> String {", DUNED_ROUTINES)
        self.assertIn("message.split('{').next()", DUNED_ROUTINES)

    def test_the_app_turns_that_code_into_a_sentence_not_a_failure(self) -> None:
        self.assertIn("public struct EngineOnlyRefusal: Error", HOST_ROUTE)
        self.assertIn('(object["code"] as? String) == "engine_only"', POINTER)
        self.assertIn("return EngineOnlyRefusal(sentence: sentence)", POINTER)
        # The routines call is one of the bridge calls that maps it — not only the session pointer.
        routines = block(POINTER, "public func routines(_ profile: String) async throws -> [BotRoutine] {",
                         "public func createRoutine")
        self.assertIn('bridgeGET("v1/bots/\\(name)/routines"', routines)

    def test_the_sheet_draws_the_sentence_instead_of_an_error(self) -> None:
        self.assertIn("if let refusal = error as? EngineOnlyRefusal {", ROUTINES_SHEET)
        self.assertIn("engineReason = refusal.sentence", ROUTINES_SHEET)
        # The + goes away: there is no scheduler here to add a routine to.
        self.assertIn("if let create, engineReason == nil {", ROUTINES_SHEET)
        # And the sentence is the sheet's content, not a red footer under an empty list.
        self.assertIn('accessibilityIdentifier("routines.engineOnly")', ROUTINES_SHEET)

    def test_the_matrix_moved_to_host_and_still_names_the_fallback(self) -> None:
        # The row moved from `engineOnly` to `host` when the daemon grew its own scheduler. What is
        # pinned now is the agreement: the row says the host serves routines, and it still names the
        # engine's `cron.manage` as the path an engine profile keeps.
        rows = [line for line in MATRIX.splitlines()
                if line.startswith("| Routines: see, create, pause, resume")]
        self.assertEqual(len(rows), 1, "the routines row is gone from the matrix")
        self.assertIn("| host —", rows[0])
        self.assertNotIn("engineOnly", rows[0])
        self.assertIn("cron.manage", rows[0])
        # And the sentence above is still what the fallback answers, so a reader of either is not
        # misled: the per-bot route exists, and it is a fallback rather than the feature.
        self.assertIn("falls back to *only* when the host answers `engine_only` or `404`", APPS_DOC)
        self.assertIn("cron.manage", APPS_DOC)


if __name__ == "__main__":
    unittest.main()
