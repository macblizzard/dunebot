"""What a bot may reach for: its skills, and its MCP servers — one row per route write.

The engine's hub and its wholesale `profiles.configure` write (`skills.disabled`,
`enabled_mcp_servers`) went with the engine. On this host each list has its own route
(`GET /v1/bots/{bot}/skills`, `GET /v1/bots/{bot}/mcp-servers`) and each switch writes **that row**:
`PATCH …/skills/{name}` renames one marker file, `PATCH …/mcp-servers/{name}` changes one entry in the
bot's record. A write that sent the whole set could still silently switch off every other row, so this
file pins that neither the model nor the client sends one.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

CLIENT = ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift"
MODELS = ROOT / "Sources" / "DuneKit" / "ClientModels.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
SHEET = ROOT / "Apps" / "DuneMobile" / "Views" / "BotToolsSheet.swift"
SCREEN = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
DRAWER = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """A source without its `//` comments: a guard about code must not read prose."""
    without_blocks = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_blocks.splitlines())


class TheMenuHasBothPanels(unittest.TestCase):
    def test_skills_and_mcp_rows_exist(self) -> None:
        # Both rows live in the drawer now — the phone's ⋯ menu became a page swiped in from the
        # trailing edge — and they still open the same two sheets.
        drawer, screen = read(DRAWER), read(SCREEN)
        self.assertIn('row("Skills", systemImage: "book.closed"', drawer)
        self.assertIn('row("MCP", systemImage: "puzzlepiece.extension"', drawer)
        self.assertIn("onSkills: { closeDrawer(); showSkills = true }", screen)
        self.assertIn("onMCP: { closeDrawer(); showMCP = true }", screen)
        self.assertIn("BotToolsSheet(bot: bot, kind: .skills, model: model)", screen)
        self.assertIn("BotToolsSheet(bot: bot, kind: .mcp, model: model)", screen)


class TheHostContractIsTheOneWeRead(unittest.TestCase):
    def test_each_list_is_read_from_its_own_route(self) -> None:
        # One route per list, each carrying its rows' current state: two routes rather than a second
        # source that could disagree with them.
        client = read(CLIENT)
        self.assertIn('object["skills"] as? [Any]', client)
        self.assertIn('object["servers"] as? [Any]', client)
        self.assertIn('body: ["enabled": enabled]', client)
        self.assertIn("Self.skillsURL(bot: name, base: endpoint.baseURL)", client)
        self.assertIn("Self.mcpServersURL(bot: name, base: endpoint.baseURL)", client)

    def test_the_fields_match_the_hosts_rows(self) -> None:
        client, models = read(CLIENT), read(MODELS)
        self.assertIn("public struct HostSkill", client)
        self.assertIn("public struct HostMCPServer", client)
        self.assertIn("public let transport: String", client)
        # The engine's describe shape survives for the unreachable engine branch of a sheet.
        self.assertIn("public struct ProfileSkill", models)
        self.assertIn("public struct ProfileMCPServer", models)


class TheListIsTheWholeIndex(unittest.TestCase):
    def test_the_engine_hub_is_not_a_second_list(self) -> None:
        # `availableSkills` was the engine's hub index, merged over `describe`. The engine is gone,
        # and the host's own route is the list — no sheet may grow a second one again.
        for name, source in (("the model", read(MODEL)), ("the sheet", read(SHEET))):
            with self.subTest(source=name):
                self.assertNotIn("availableSkills", code(source))


class ItReplacesNothingButTheRowTapped(unittest.TestCase):
    def test_a_skill_toggle_sends_only_that_skill(self) -> None:
        model = code(read(MODEL))
        body = model.split("public func setSkill(", 1)[1].split("/// `POST /v1/bots/{bot}/skills`", 1)[0]
        self.assertIn("events.setSkillEnabled(bot: bot, name: name, enabled: enabled)", body)
        for wholesale in ("disabledSkills", "enabledMCPServers", "description.skills"):
            self.assertNotIn(wholesale, body, f"a skill tap must not send {wholesale}")

    def test_a_server_toggle_sends_only_that_server(self) -> None:
        model = code(read(MODEL))
        body = model.split("public func setMCPServer(", 1)[1].split("/// `POST /v1/bots/{bot}/mcp-servers`", 1)[0]
        self.assertIn("events.setMCPServerEnabled(bot: bot, name: name, enabled: enabled)", body)
        for wholesale in ("disabledSkills", "enabledMCPServers", "description.mcpServers"):
            self.assertNotIn(wholesale, body, f"a server tap must not send {wholesale}")
        # And the client's request is the one-row PATCH, not a config rewrite.
        client = code(read(CLIENT))
        patch = client.split("public func setMCPServerEnabled(", 1)[1].split("/// `POST", 1)[0]
        self.assertIn('body: ["enabled": enabled]', patch)

    def test_an_unauthorised_client_refuses_rather_than_pretending(self) -> None:
        model = code(read(MODEL))
        for verb in ("public func setSkill(", "public func setMCPServer(",
                     "public func addSkill(", "public func addMCPServer(",
                     "public func deleteMCPServer("):
            with self.subTest(verb=verb):
                body = model.split(verb, 1)[1].split("\n    }", 1)[0]
                self.assertIn("guard let events = botEvents else { throw BotEventsError.notHarnessBacked }",
                              body)


class TheSheetIsHonest(unittest.TestCase):
    def test_a_failed_save_moves_the_switch_back(self) -> None:
        sheet = read(SHEET)
        self.assertIn("description = current", sheet, "an optimistic switch that fails must unwind")
        self.assertIn("failure = error.localizedDescription", sheet)

    def test_it_says_what_off_means(self) -> None:
        # One word on the row, and the true one: off is off, not hidden-but-callable. The essay that
        # used to explain it is gone with the rest of the ambient text.
        sheet = read(SHEET)
        self.assertIn('Text("off")', sheet)
        self.assertNotIn("hidden and still callable", sheet)
        self.assertNotIn("cannot be reached by name either", sheet)

    def test_the_scope_is_named(self) -> None:
        # The sheet is one bot's: its two headings say which bot-level list is on screen, and the
        # sentence about the other bots keeping theirs is not coming back.
        sheet = read(SHEET)
        self.assertIn('Text("Skills")', sheet)
        self.assertIn('Text("MCP servers")', sheet)
        self.assertNotIn("Other bots keep theirs", sheet)

    def test_counts_are_shown_not_guessed(self) -> None:
        sheet = read(SHEET)
        self.assertIn("skills.filter(\\.enabled).count", sheet)
        self.assertIn("servers.filter(\\.enabled).count", sheet)


if __name__ == "__main__":
    unittest.main()
