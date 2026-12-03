"""The phone's Connection pane and its Skills sheet, held to what the Mac already says.

Two reports, one branch (2026-12-01), both from iPhone screenshots of a Mac that had moved on:

**1. Connection still listed five rows.** `Disconnect`, `Sign in again…`, `Sign out`, `Sign out this
phone` and `Connect a new server`, with a footer about disconnecting the socket. The Mac's pane had
already been cut to exactly **Connect a server**, **Manage Devices**, **Sign out** — the phone was
left behind. Signing in is what *Connect a server* does for a host that is saved and signed out;
disconnecting is not an action a person needs, because the wire redials by itself and the banner's
Retry is the reconnect.

**2. The Skills sheet listed documents and called them skills.** Title *Skills*, description
"cody's persona and the documents behind it", two rows — `Persona` (208 characters) and `soul`
(1,587 characters) — and no `memory` at all, because the host only lists a document that has a file
and the pane drew exactly that list. The documents are what the bot **reads**
(`/v1/bots/{bot}/instructions`); the skills are what its harness **loads**
(`/v1/bots/{bot}/skills`). The sheet lists the second and only the second now: the persona and `soul`
are the **Soul** pane's, `memory` and `user` the **Memory** pane's, and the schema facts below (the
three required document names, the route they come from) stay guarded because those panes read them.

Swift and Rust do not build on this host, so these read the sources: they fail the moment a pane
grows the defect again rather than after a ten-minute build and a manual look. Comments are stripped
first — a guard a comment can satisfy is not a guard.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

PHONE_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
PHONE_TOOLS = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotToolsSheet.swift").read_text(encoding="utf-8")
PHONE_ENV = (ROOT / "Apps" / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
KIT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
HOST_ROUTE = (ROOT / "Sources" / "DuneKit" / "HostRoute.swift").read_text(encoding="utf-8")
DUNED_MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
DUNED_SKILLS = (ROOT / "duned" / "src" / "bot_skills.rs").read_text(encoding="utf-8")
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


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


SETTINGS = code(PHONE_SETTINGS)
TOOLS = code(PHONE_TOOLS)
ENV = code(PHONE_ENV)
KIT_CODE = code(KIT)
MODEL_CODE = code(MODEL)
DUNED_CODE = code(DUNED_MAIN) + "\n" + code(DUNED_SKILLS)

CONNECTION = block(SETTINGS, "private var connectionSection: some View", "private func hostRow")
SAVED_HOSTS = block(SETTINGS, "private var savedHostsSection: some View", "// MARK: How to set up a host")
SKILLS_PANE = block(TOOLS, "private var skillsPane: some View", "private func skillRow")
LISTING = block(KIT_CODE, "public var listing: [HostInstructionDocument] {", "\n    /// A document the host")
_required = re.search(r"public static let requiredNames: \[String\] = \[(.*?)\]", KIT_CODE, re.S)
assert _required is not None, "HostInstructions.requiredNames is gone"
REQUIRED = _required.group(0)


class ThePhoneConnectionHasExactlyThreeActions(unittest.TestCase):
    """Complaint 1: the Mac's three verbs, and nothing else."""

    def test_the_pane_draws_three_actions(self) -> None:
        self.assertTrue(CONNECTION, "the phone's Connection section is gone")
        actions = (CONNECTION.count("Button {")
                   + CONNECTION.count("Button(role: .destructive)")
                   + CONNECTION.count("NavigationLink {"))
        self.assertEqual(actions, 3, CONNECTION)

    def test_the_three_are_the_macs_verbs(self) -> None:
        for label in ('Label("Connect a server"', 'Label("Manage Devices"', 'Label("Sign out"'):
            self.assertIn(label, CONNECTION, f"the phone lost {label}")

    def test_the_five_row_shape_is_gone(self) -> None:
        # `Sign out this phone` was the same verb as `Sign out` with a louder name; `Sign in again`
        # was the connect page's job; `Disconnect` was a socket control nobody needs to press.
        for gone in ('"Disconnect"', '"Sign in again"', '"Sign out this phone"', '"Sign in to a host"'):
            self.assertNotIn(gone, CONNECTION, f"{gone} is still a row in the phone's Connection pane")
        self.assertNotIn("app.disconnect()", CONNECTION)
        self.assertNotIn("isSignInPresented", CONNECTION)
        # Signing a saved host out *while keeping its row* is a per-host verb: it stays one row down,
        # in Saved hosts, and must not reappear here as a fourth action.
        self.assertNotIn("signOutSavedHost", CONNECTION)
        self.assertIn("signOutSavedHost", SETTINGS, "the per-host sign-out left the screen entirely")

    def test_the_host_card_and_its_three_facts_are_still_there(self) -> None:
        self.assertIn("hostRow(host)", CONNECTION)
        self.assertIn("app.visibleConnection.label", CONNECTION)
        self.assertIn("latencyText", CONNECTION)
        # The card is inside the section, not a heading of its own.
        self.assertIn("Avatar(host.host", SETTINGS)

    def test_each_action_still_does_what_it_did(self) -> None:
        # Connect a server: this screen's own sheet, with nothing prefilled.
        self.assertIn("app.connectPrefill = nil", CONNECTION)
        self.assertIn("showAddHost = true", CONNECTION)
        self.assertIn(".sheet(isPresented: $showAddHost) {\n            OnboardingScreen(flow: .anotherHost)",
                      SETTINGS)
        # Manage Devices: the devices screen one push down, dead while signed out.
        self.assertIn("DevicesScreen()", CONNECTION)
        self.assertIn(".disabled(!app.isPaired)", CONNECTION)
        # Sign out: the confirmation, then `unpair()` — the same verb the Mac's pane runs.
        self.assertIn("showUnpairConfirm = true", CONNECTION)
        self.assertIn("Task { await app.unpair() }", SETTINGS)

    def test_the_footer_names_only_the_verbs_the_section_has(self) -> None:
        # The footer used to be a paragraph describing all three verbs; it is two short sentences
        # now, and the guard is that it still names the right ones and never the removed pair.
        footer = block(CONNECTION, "} footer: {", ".font(TypeScale.font(TypeScale.label))")
        self.assertTrue(footer, "the pane's footer is gone")
        self.assertIn("Signing out", footer)
        self.assertIn("Connect a server", footer)
        self.assertNotIn("Manage Devices lists", footer)
        self.assertNotIn("Disconnect", footer)
        self.assertNotIn("Sign in again", footer)

    def test_the_removed_verbs_are_still_reachable_elsewhere(self) -> None:
        # Signing in: the root presents the sign-in sheet, and the bot list opens it on a refusal.
        app_root = code((ROOT / "Apps" / "DuneMobile" / "DuneMobileApp.swift").read_text(encoding="utf-8"))
        bots = code((ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8"))
        self.assertIn(".sheet(isPresented: $app.isSignInPresented)", app_root)
        self.assertIn("app.isSignInPresented = true", bots)
        # Signing a saved host out *and keeping its row*: the Saved hosts section, one row down.
        self.assertIn("signOutSavedHost", SAVED_HOSTS)
        # Disconnecting: the app keeps the move, and the banner's Retry is the reconnect.
        self.assertIn("func disconnect() async {", ENV)
        self.assertIn("retry: { Task { await app.reconnect() } }", SETTINGS)


class NoPhoneSettingsButtonPromisesASheetItDoesNotOpen(unittest.TestCase):
    """Complaint 2: the same sweep the Mac's window had, on the phone's titles."""

    ELLIPSIS = ("\u2026", "...")

    def titles(self, source: str) -> list[str]:
        """Every string literal passed as a button's or a row's title."""
        text = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
        text = "\n".join(line.split("//", 1)[0] for line in text.splitlines())
        titles: list[str] = []
        literal = r'"((?:[^"\\]|\\.)*)"'
        for match in re.finditer(
            r'(?:Button|Label|DuneButton|TextButton)\((?:[^()"]|"(?:[^"\\]|\\.)*")*\)', text
        ):
            found = re.findall(literal, match.group(0))
            if found:
                titles.append(found[0])
        for match in re.finditer(r"label:\s*\{\s*Text\(([^\n]*)", text):
            titles += re.findall(literal, match.group(1))
        return titles

    def test_no_title_ends_in_an_ellipsis(self) -> None:
        offenders = [title for title in self.titles(SETTINGS) if title.endswith(self.ELLIPSIS)]
        self.assertEqual(offenders, [],
                         "these settings rows still promise a sheet: " + ", ".join(offenders))

    def test_the_one_that_was_there_is_gone(self) -> None:
        self.assertNotIn('"Sign in again…"', SETTINGS)
        self.assertNotIn('"Sign in again..."', SETTINGS)
        # And what the sweep must not touch: status text and progress sentences are not titles.
        self.assertIn('return "Loading…"', SETTINGS)
        self.assertIn('return "Checking…"', SETTINGS)


class TheSheetHoldsNoInstructionDocuments(unittest.TestCase):
    """The defect, from the other side: a document is not on this sheet at all any more.

    Its panes are elsewhere — persona and `soul` in the Soul pane, `memory` and `user` in the Memory
    pane — so the sheet reads one route and draws one kind of row. What stays guarded here is the
    schema the documents live on, because those panes read the same route the section used to list:
    the three names a bot always reads, the listing that cannot drop one of them, and the `memory`
    name the memory editor asks for.
    """

    def test_the_sheet_does_not_read_the_instructions_route(self) -> None:
        self.assertNotIn("model.instructions(for: bot.id)", TOOLS)
        self.assertNotIn("instructions?.listing", TOOLS)
        self.assertNotIn("ForEach(instructionRows)", TOOLS)
        self.assertNotIn("instructionRow", TOOLS)
        self.assertNotIn("document.chars", TOOLS)
        # And the shared editor that listed them is gone with its last door: a list of documents
        # beside a list of skills is the defect, and a view with no door is a trap for the next one.
        admin = code((ROOT / "Sources" / "DuneUI" / "ConversationAdmin.swift").read_text(encoding="utf-8"))
        self.assertNotIn("InstructionsEditor", admin)

    def test_the_three_names_are_persona_soul_and_memory(self) -> None:
        names = re.findall(r'"([a-z]+)"', REQUIRED)
        self.assertEqual(names, ["persona", "soul", "memory"])

    def test_the_listing_never_filters_a_required_name_out(self) -> None:
        self.assertTrue(LISTING, "HostInstructions.listing is gone")
        self.assertIn("Self.requiredNames", LISTING)
        self.assertIn("Self.unwritten(name)", LISTING, "a missing document must still be a row")
        # The only filter in the listing is about *other* documents, never the required three.
        self.assertIn("where !Self.requiredNames.contains(document.name)", LISTING)

    def test_memory_is_the_same_document_the_memory_editor_reads(self) -> None:
        # One name, two panes: the memory editor's `memoryName` must be one the listing carries, and
        # the editor reads it from the route the listing comes from.
        name = re.search(r'public static let memoryName = "([^"]+)"', MODEL_CODE)
        assert name is not None, "AppModel lost its memory document name"
        self.assertIn(f'"{name.group(1)}"', REQUIRED)
        self.assertIn("return try await events.getInstructions(bot: bot)", MODEL_CODE)


class TheSheetHasASeparateSkillsSection(unittest.TestCase):
    """Complaint 3, second half: what the harness loads, from the route that lists it."""

    def test_the_section_is_named_skills(self) -> None:
        self.assertIn('Text("Skills")', SKILLS_PANE)
        self.assertIn("ForEach(hostSkills)", SKILLS_PANE)

    def test_the_rows_come_from_the_hosts_skills_route(self) -> None:
        self.assertIn("hostSkills = try await model.skills(for: bot.id)", TOOLS)
        self.assertIn("return try await events.getSkills(bot: bot)", MODEL_CODE)
        self.assertIn('tail: ["skills"]', KIT_CODE)
        self.assertIn('"/v1/bots/{profile}/skills"', DUNED_CODE)

    def test_the_host_reads_the_bots_own_skills_folder(self) -> None:
        for anchor in ('join(".claude")', 'join("skills")', 'SKILL_FILE: &str = "SKILL.md"'):
            self.assertIn(anchor, DUNED_CODE, f"the skills route no longer looks at {anchor}")
        # A description is read from the file, never invented.
        self.assertIn("pub fn describe(text: &str) -> String {", DUNED_CODE)
        self.assertIn('strip_prefix("description:")', DUNED_CODE)

    def test_a_skill_with_no_description_prints_its_name_alone(self) -> None:
        self.assertIn("if !skill.description.isEmpty {", TOOLS)

    def test_a_names_only_answer_still_lists_the_names(self) -> None:
        # An older host could answer `{"skills": ["arxiv", "spotify"]}`. A bare name decodes to a row
        # with no description rather than being dropped, and the row then prints the name alone — a
        # sentence invented to fill the gap would be indistinguishable from the file's own.
        self.assertIn("if let name = row as? String { return Self.skillRow(name) }", KIT_CODE)
        self.assertIn("static func skillRow(_ name: String) -> HostSkill?", KIT_CODE)

    def test_the_empty_state_is_a_sentence(self) -> None:
        empty = block(TOOLS, "private var skillsEmptySentence: String {", "\n    private var skillsFooter")
        self.assertTrue(empty, "the Skills section has no empty state")
        self.assertIn("has no skills in its harness folder yet", empty)
        # A refusal is not an empty shelf: the host's own sentence is printed instead.
        self.assertIn("Couldn't read this bot's skills", empty)
        self.assertIn("if let skillsFailure", empty)
        self.assertNotIn('"Nothing installed"', block(TOOLS, "private var skillsPane", "private var skillsEmptySentence"))

    def test_the_title_is_the_list_and_the_bot(self) -> None:
        title = block(TOOLS, "private var title: String {", "\n    private var skills")
        self.assertTrue(title, "the sheet has no title of its own")
        self.assertIn(r'"\(kind.title) · \(bot.displayName)"', title)
        self.assertNotIn("Instructions and Skills", TOOLS)
        self.assertIn(".navigationTitle(title)", TOOLS)
        self.assertNotIn(".navigationTitle(kind.title)", TOOLS)

    def test_the_controls_the_sheet_kept(self) -> None:
        self.assertIn('Button("Done") { dismiss() }', TOOLS)
        self.assertIn('Image(systemName: "arrow.clockwise")', TOOLS)
        self.assertIn(".refreshable { await load() }", TOOLS)
        self.assertIn(".duneSwipeToDismiss()", TOOLS)


class AnEngineBotsSheetKeepsItsSwitches(unittest.TestCase):
    """Requirement 4, the other way: the phone's two sections must not swallow the engine path."""

    def test_the_toggle_list_is_still_there(self) -> None:
        # The two-section pane is only for a bot the host serves; an engine bot's skills still have
        # their switch, and the switch is still a `profiles.configure` write.
        self.assertIn("kind == .skills && model.usesHostInstructions(bot.id)", TOOLS)
        self.assertIn("ForEach(skills) { skill in", TOOLS)
        self.assertIn("await setSkill(skill, enabled: wanted)", TOOLS)
        self.assertIn("try await model.setSkill(", TOOLS)


class TheSharedViewsStillServeTheMac(unittest.TestCase):
    """Requirement 4: the Mac's pane and its heading are not collateral damage."""

    def test_the_mac_connection_pane_is_untouched(self) -> None:
        mac = code((ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(encoding="utf-8"))
        pane = block(mac, "private struct ConnectionSettingsTab: View", "\nprivate struct MacSettingsPreview")
        self.assertTrue(pane, "the Mac's Connection pane is gone")
        first = 'Button("Connect a server") {'
        actions = first + block(pane, 'Section {\n                ' + first,
                                '} header: {\n                Text("This Mac")')
        self.assertEqual(actions.count("Button("), 3, actions)
        self.assertIn('Button("Manage Devices", action: openDevices)', actions)
        self.assertIn('"Sign out" : "Sign out this device"', actions)
        self.assertNotIn("Disconnect", pane)

    def test_the_documents_moved_to_the_soul_pane(self) -> None:
        # The persona is not on the skills sheet any more, and it is not nowhere either: the Soul
        # pane draws it, from `AppModel.soulFields`, which is the one place either shell asks.
        door = code((ROOT / "Apps" / "DuneMobile" / "Views" / "BotSettingsDoor.swift").read_text(encoding="utf-8"))
        self.assertIn("SoulEditorSheet(", door)
        self.assertIn("model.soulFields(for: bot.id)", door)
        model = code(MODEL)
        self.assertIn('id: "persona"', model)
        self.assertIn('title: "Persona"', model)

    def test_the_mac_sheet_keeps_its_own_shape(self) -> None:
        mac = code((ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotToolsSheet.swift").read_text(encoding="utf-8"))
        self.assertIn("private var skillsPane: some View", mac)
        self.assertNotIn("private var instructionsPane: some View", mac)
        self.assertIn('sectionHeading("Skills"', mac)


class TheDocsSayBothSectionsAndThreeActions(unittest.TestCase):
    def test_the_phone_line_is_written_down(self) -> None:
        self.assertIn("**The phone carries the same three**", APPS_DOC)
        flat = " ".join(APPS_DOC.split())
        self.assertIn("*Skills* holds the folders the bot's harness loads", flat)
        self.assertNotIn("`memory` listed even before it has been written", APPS_DOC)

    def test_the_skills_route_is_in_the_table(self) -> None:
        self.assertIn("| Skills | `GET`+`POST` `/v1/bots/{bot}/skills`", APPS_DOC)


if __name__ == "__main__":
    unittest.main()
