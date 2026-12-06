"""Adding a skill and adding an MCP server — on both apps, through one shared write.

The owner's ask: *"need options to add skills and mcp as well."* The host could already write a
skill (`POST /v1/bots/{bot}/skills`) and could only switch an MCP server on or off; there was no
create and no delete, and the Mac had no *Add* on either sheet.

What is pinned here, because Swift does not build on this host and these are the failures a build
would only find later:

* **Both apps offer both verbs.** A ＋ for skills and a ＋ for MCP on the phone, and *Add skill* /
  *Add server* on the Mac. The phone already had the first; the Mac had neither.
* **Neither app builds an MCP path.** The URL, the body and the decode live in `DuneKit`, and the
  action lives on `AppModel` (`DuneAppKit`) — one shape, two shells.
* **No answer can carry a credential.** The host's row is key names only (`env_keys`,
  `header_keys`); there is no field anywhere on the client that a value could be decoded into, and
  no app string that would print one.
* **A refusal is the host's sentence**, said under the list it belongs to — on the phone's rows, on
  the Mac's pane, and in both forms.

Comments are stripped before the code checks: a guard a comment can satisfy is not a guard. Where a
literal must be absent, the quoted form is searched in the raw text instead, so prose about a route
is not read as code that builds one.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
PHONE_PATH = ROOT / "Apps" / "DuneMobile" / "Views" / "BotToolsSheet.swift"
MAC_TOOLS_PATH = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotToolsSheet.swift"
MAC_FORMS_PATH = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacToolForms.swift"
APPKIT_PATH = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
KIT_PATH = ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift"
HOST_MCP_PATH = ROOT / "duned" / "src" / "bot_mcp.rs"
HOST_SKILLS_PATH = ROOT / "duned" / "src" / "bot_skills.rs"
MAIN_PATH = ROOT / "duned" / "src" / "main.rs"
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")
SECURITY_DOC = (ROOT / "docs" / "SECURITY.md").read_text(encoding="utf-8")

PHONE = PHONE_PATH.read_text(encoding="utf-8")
MAC_TOOLS = MAC_TOOLS_PATH.read_text(encoding="utf-8")
MAC_FORMS = MAC_FORMS_PATH.read_text(encoding="utf-8")
APPKIT = APPKIT_PATH.read_text(encoding="utf-8")
KIT = KIT_PATH.read_text(encoding="utf-8")
HOST_MCP = HOST_MCP_PATH.read_text(encoding="utf-8")
HOST_SKILLS = HOST_SKILLS_PATH.read_text(encoding="utf-8")
MAIN = MAIN_PATH.read_text(encoding="utf-8")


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


PHONE_CODE = code(PHONE)
MAC_CODE = code(MAC_TOOLS)
FORMS_CODE = code(MAC_FORMS)
APPKIT_CODE = code(APPKIT)
KIT_CODE = code(KIT)


def app_sources() -> list[pathlib.Path]:
    """Every Swift file either shell owns — the apps, never the shared modules."""
    return sorted((ROOT / "Apps").rglob("*.swift"))


class BothAppsOfferBothAdds(unittest.TestCase):
    """The two verbs, in both shells, each one wired to the shared call."""

    def test_the_phone_has_an_add_for_skills_and_one_for_mcp(self) -> None:
        bar = block(PHONE_CODE, "ToolbarItem(placement: .topBarTrailing)",
                    "ToolbarItem(placement: .topBarLeading)")
        self.assertIn('accessibilityIdentifier("skills.add")', bar)
        self.assertIn('accessibilityIdentifier("mcp.add")', bar)
        # Each ＋ is guarded by the capability it belongs to, not by the pane's title.
        self.assertIn("if canAddSkill {", bar)
        self.assertIn("if canAddServer {", bar)
        self.assertIn("private var canAddServer: Bool { servesHostMCP }", PHONE_CODE)

    def test_the_phone_presents_a_form_for_each(self) -> None:
        self.assertIn(".sheet(isPresented: $showNewSkill)", PHONE_CODE)
        self.assertIn(".sheet(isPresented: $showNewServer)", PHONE_CODE)
        self.assertIn("NewMCPServerSheet(botName: bot.displayName)", PHONE_CODE)
        # And the MCP form is a real form: a transport, the fields, and the refusal.
        form = block(PHONE_CODE, "private struct NewMCPServerSheet: View {",
                     "private func variables(")
        self.assertTrue(form, "the Add MCP form is gone")
        self.assertIn("newServer.name", form)
        self.assertIn("newServer.transport", form)
        self.assertIn("newServer.command", form)
        self.assertIn("newServer.url", form)
        self.assertIn("newServer.failure", form)

    def test_the_mac_has_an_add_for_skills_and_one_for_mcp(self) -> None:
        # The Mac had neither before this: no Add under the Skills heading, and no MCP pane of its
        # own at all (it drew the engine's list, which is empty for a host-served bot).
        self.assertIn('addTitle: "Add skill", addIdentifier: "skills.add"', MAC_CODE)
        self.assertIn('addTitle: "Add server", addIdentifier: "mcp.add"', MAC_CODE)
        self.assertIn(".sheet(isPresented: $showsNewSkill)", MAC_CODE)
        self.assertIn(".sheet(isPresented: $showsNewMCP)", MAC_CODE)
        self.assertIn("MacNewSkillForm(botName: bot.displayName)", MAC_CODE)
        self.assertIn("MacNewMCPForm(botName: bot.displayName)", MAC_CODE)

    def test_the_mac_mcp_pane_reads_the_hosts_record(self) -> None:
        # Without this the pane drew `described?.mcpServers`, which is the engine's answer — empty
        # on a host that serves the bot. The host's route is the only one that has the servers.
        self.assertIn("private var servesHostMCP: Bool", MAC_CODE)
        self.assertIn("hostServers = try await model.mcpServers(for: bot.id)", MAC_CODE)
        self.assertIn("} else if servesHostMCP {", MAC_CODE)
        self.assertIn("serversPane", MAC_CODE)

    def test_the_mac_forms_are_forms(self) -> None:
        skill = block(FORMS_CODE, "struct MacNewSkillForm: View {", "struct MacNewMCPForm")
        self.assertTrue(skill, "the Mac's Add skill form is gone")
        for identifier in ("newSkill.name", "newSkill.description", "newSkill.body", "newSkill.add"):
            self.assertIn(identifier, skill)
        mcp = block(FORMS_CODE, "struct MacNewMCPForm: View {", "struct MacFormHeader")
        self.assertTrue(mcp, "the Mac's Add MCP form is gone")
        for identifier in ("newServer.name", "newServer.transport", "newServer.command",
                           "newServer.url", "newServer.args", "newServer.failure"):
            self.assertIn(identifier, mcp)
        # The transport picks the fields: only one half of the form exists at a time.
        self.assertIn("if draft.transport == .stdio {", mcp)
        self.assertIn("variableRows(\"Environment\"", mcp)
        self.assertIn("variableRows(\"Headers\"", mcp)


class OneSharedShape(unittest.TestCase):
    """The write lives in the shared layer, so the two shells call the same function."""

    def test_the_create_toggle_and_delete_are_on_the_app_model(self) -> None:
        for verb in ("public func addSkill(", "public func setSkill(",
                     "public func setMCPServer(", "public func addMCPServer(",
                     "public func deleteMCPServer("):
            self.assertIn(verb, APPKIT_CODE)
        # Each is guarded by the host client the app holds: with none there is no route to try, and
        # the refusal is the model's rather than a request that could only fail.
        no_host = "guard let events = botEvents else { throw BotEventsError.notHarnessBacked }"
        add = block(APPKIT_CODE, "public func addMCPServer(", "public func deleteMCPServer(")
        self.assertIn(no_host, add)
        delete = block(APPKIT_CODE, "public func deleteMCPServer(", "public func saveInstruction(")
        self.assertIn(no_host, delete)

    def test_the_transport_request_is_built_in_the_client_layer(self) -> None:
        # The body, the verb and the URL: one place each.
        self.assertIn("public struct MCPServerDraft", KIT_CODE)
        self.assertIn("public var payload: [String: Any]", KIT_CODE)
        self.assertIn("public func createMCPServer(bot: String, draft: MCPServerDraft)", KIT_CODE)
        self.assertIn("public func deleteMCPServer(bot: String, name: String)", KIT_CODE)
        self.assertIn("mcpServersURL(bot: name, base: endpoint.baseURL)", KIT_CODE)

    def test_both_apps_call_the_shared_functions(self) -> None:
        self.assertIn("model.addSkill(name: name, description: summary", PHONE_CODE)
        self.assertIn("model.addMCPServer(draft, for: bot.id)", PHONE_CODE)
        self.assertIn("model.deleteMCPServer(server.name, for: bot.id)", PHONE_CODE)
        self.assertIn("model.addSkill(name: name, description: summary", MAC_CODE)
        self.assertIn("model.addMCPServer(draft, for: bot.id)", MAC_CODE)
        self.assertIn("model.deleteMCPServer(server.name, for: bot.id)", MAC_CODE)

    def test_no_app_builds_an_mcp_path_by_hand(self) -> None:
        # The quoted literal, searched in the raw text: the documents and the doc comments mention
        # the route in prose (`GET /v1/bots/{bot}/mcp-servers`), and prose is not a URL builder.
        for path in app_sources():
            source = path.read_text(encoding="utf-8")
            self.assertNotIn('"mcp-servers"', source, f"{path} builds an MCP path itself")
            self.assertNotIn('"mcp_servers"', source, f"{path} builds an MCP path itself")

    def test_the_forms_do_not_assemble_a_body(self) -> None:
        # A form fills the draft; it never names the fields the route takes.
        for app in ("phone", "mac"):
            forms = code(mcp_form(app))
            for field in ('["env"]', '["headers"]', '"transport":', '"command":'):
                self.assertNotIn(field, forms, f"the {app} form builds a body")


class NoAnswerCanCarryAValue(unittest.TestCase):
    """The write-only rule, from the route's row to the client's decoder."""

    def test_the_row_reports_key_names_and_never_a_value(self) -> None:
        row = block(HOST_MCP, "fn row(server: &Value) -> Value {", "fn keys_of(")
        self.assertTrue(row, "the row builder is gone")
        # A row never stores an `env`/`headers` object: only the key lists. (`keys_of` is *called*
        # with the map, which is the one reader allowed to see it.)
        self.assertNotIn('row["env"]', row)
        self.assertNotIn('row["headers"]', row)
        self.assertNotIn('"env":', row)
        self.assertNotIn('"headers":', row)
        self.assertIn('"env_keys"', row)
        self.assertIn('"header_keys"', row)

    def test_the_only_thing_read_from_a_secret_map_is_its_keys(self) -> None:
        keys = block(HOST_MCP, "fn keys_of(", "/// `GET /v1/bots/{bot}/mcp-servers`")
        self.assertIn("map.keys()", keys)
        self.assertNotIn(".values()", keys)

    def test_no_refusal_can_quote_a_value(self) -> None:
        # A refusal names a field, a rule or a *key*. `{value}` is never formatted into one, so a
        # credential typed into the wrong field cannot come back in the 422 that says so.
        create = block(HOST_MCP, "pub async fn create(", "pub async fn delete(")
        checked = block(HOST_MCP, "fn checked_vars(", "/// The servers a **session** is given")
        self.assertTrue(create and checked, "the create handler or its check is gone")
        for region, name in ((create, "the create handler"), (checked, "checked_vars")):
            self.assertNotIn("{value}", region, f"{name} formats a value into an answer")
            self.assertNotIn("json!(value", region, f"{name} stores a value in an answer")
            self.assertNotIn("value.to_string", region, f"{name} stringifies a value")
        self.assertIn("`{key}`", checked)

    def test_the_client_has_no_field_a_value_could_arrive_in(self) -> None:
        server = block(KIT, "public struct HostMCPServer: Sendable", "/// One MCP server being added")
        self.assertTrue(server, "the server row is gone")
        for forbidden in ("envValue", "headerValue", "public let env:", "public let headers:",
                          "var env:", "var headers:"):
            self.assertNotIn(forbidden, server)
        self.assertIn("public let envKeys: [String]", server)
        self.assertIn("public let headerKeys: [String]", server)
        # And the decoder reads the key lists, never an object of values.
        decoder = block(KIT, "static func mcpServerRow(", "// MARK: The host's harness logins")
        self.assertIn('row["env_keys"]', decoder)
        self.assertIn('row["header_keys"]', decoder)
        self.assertNotIn('row["env"]', decoder)
        self.assertNotIn('row["headers"]', decoder)

    def test_both_rows_print_the_keys_and_not_a_value(self) -> None:
        phone_row = block(PHONE_CODE, "private func serverRow(_ server: HostMCPServer)",
                          "private var serversEmptySentence")
        self.assertIn("server.secretSummary", phone_row)
        mac_row = block(MAC_CODE, "private func serverRow(_ server: HostMCPServer)",
                        "/// What the pane says with no rows")
        self.assertIn("server.secretSummary", mac_row)
        # A `SecureField` is where a value is typed, and the row is not one.
        self.assertNotIn("SecureField", phone_row)
        self.assertNotIn("SecureField", mac_row)


def mcp_form(app: str) -> str:
    """The Add MCP form of one app, whole — up to the next declaration after it."""
    if app == "phone":
        start = PHONE_CODE.index("private struct NewMCPServerSheet: View {")
        return PHONE_CODE[start:]
    start = FORMS_CODE.index("struct MacNewMCPForm: View {")
    tail = FORMS_CODE[start:]
    return tail.split("struct MacFormHeader", 1)[0]


class TheRefusalIsTheHostsSentence(unittest.TestCase):
    def test_the_forms_print_the_routes_words(self) -> None:
        # Each form keeps the host's own sentence, through the error's `errorDescription` — never a
        # sentence of its own making.
        phone = mcp_form("phone")
        self.assertIn("failure = description", phone,
                      "the phone form drops the host's sentence")
        self.assertIn("if let localized = error as? LocalizedError", phone)
        mac = mcp_form("mac")
        self.assertIn("failure = MacFormHeader.sentence(error)", mac,
                      "the mac form drops the host's sentence")
        sentence = block(FORMS_CODE, "static func sentence(_ error: Error) -> String {",
                         "/// A labelled field")
        self.assertIn("errorDescription", sentence)

    def test_the_sentence_is_shown_under_the_list_on_both_panes(self) -> None:
        # The phone: under the MCP rows. The Mac: under the server rows. Not a replacement view —
        # the list is still true, only the act did not happen.
        phone_pane = block(PHONE_CODE, "private var serversPane: some View", "private func serverRow")
        self.assertIn("if let writeFailure {", phone_pane)
        self.assertIn("sheetFailure(writeFailure)", phone_pane)
        mac_pane = block(MAC_CODE, "private var serversPane: some View",
                         "/// One server: its name")
        self.assertIn("if let writeFailure {", mac_pane)
        self.assertIn("sheetFailure(writeFailure)", mac_pane)
        self.assertIn("Self.sentence(error)", PHONE_CODE)
        self.assertIn("Self.sentence(error)", MAC_CODE)

    def test_the_host_refuses_in_sentences_with_the_status_the_comment_promises(self) -> None:
        create = block(HOST_MCP, "pub async fn create(", "pub async fn delete(")
        self.assertTrue(create, "the create handler is gone")
        self.assertIn("StatusCode::CONFLICT", create)
        self.assertIn("already exists for", create)
        self.assertIn("StatusCode::UNPROCESSABLE_ENTITY", create)
        # One of `command`|`url`, matched to the transport.
        for phrase in ("needs `command`", "cannot also have a `url`", "needs `url`",
                       "cannot also have a `command`"):
            self.assertIn(phrase, create)
        delete = block(HOST_MCP, "pub async fn delete(", "fn matches_name(")
        self.assertIn("StatusCode::NOT_FOUND", delete)
        self.assertIn("there is no MCP server called", delete)

    def test_the_routes_are_registered(self) -> None:
        self.assertIn('get(bot_mcp::list).post(bot_mcp::create)', MAIN)
        self.assertIn('axum::routing::patch(bot_mcp::set_enabled).delete(bot_mcp::delete)', MAIN)
        self.assertIn('get(bot_skills::list).post(bot_skills::create)', MAIN)


class TheNameIsCheckedAsItIsTyped(unittest.TestCase):
    """The Mac's form shows the rule while the name is being typed, in the host's words."""

    def test_the_rule_is_stated_once_and_it_is_the_routes(self) -> None:
        self.assertIn("public struct SkillNameRule", KIT_CODE)
        rule = block(KIT_CODE, "public struct SkillNameRule {", "extension BotEventsClient")
        self.assertIn("is not a skill name: use lowercase letters, digits and hyphens", rule)
        self.assertIn("a skill needs a name", rule)
        # The same sentence the route answers with, or the form and the file would disagree.
        self.assertIn("is not a skill name: use lowercase letters, digits and hyphens", HOST_SKILLS)

    def test_the_mac_form_checks_as_it_types(self) -> None:
        form = block(FORMS_CODE, "struct MacNewSkillForm: View {", "struct MacNewMCPForm")
        self.assertIn("SkillNameRule.refusal(name)", form)
        self.assertIn("SkillNameRule.isValid(name)", form)
        self.assertIn("if let nameRefusal {", form)

    def test_the_phone_keeps_the_routes_word_for_word(self) -> None:
        # The phone's form sends and prints the host's sentence; it does not grow a second rule.
        self.assertIn("try await create(name.trimmingCharacters", PHONE)


class TheDocsSaySo(unittest.TestCase):
    def test_apps_md_has_a_section_on_adding_both(self) -> None:
        text = " ".join(APPS_DOC.split())
        self.assertIn("## Adding a skill and an MCP server", text)
        self.assertIn("POST /v1/bots/<bot>/skills", text)
        self.assertIn("POST /v1/bots/<bot>/mcp-servers", text)
        self.assertIn("DELETE /v1/bots/<bot>/mcp-servers/<name>", text)
        # The write-only rule, said where a person adding a server will read it.
        self.assertIn("env", text)
        self.assertIn("header", text)

    def test_security_md_says_the_values_are_write_only(self) -> None:
        text = " ".join(SECURITY_DOC.split())
        self.assertIn("write-only", text)
        self.assertIn("MCP", text)


if __name__ == "__main__":
    unittest.main()
