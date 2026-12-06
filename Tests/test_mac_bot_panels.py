"""The Mac's three per-bot panels: workspace, skills, MCP — wired to the same routes as the phone.

A source guard, because the interesting failures here are silent ones: a sheet that never presents
because the window owns exactly one modal, a menu verb that opens nothing, and a panel that reads a
different skill index than the phone does.
"""
from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

HEADER = ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift"
PANEL = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotPanel.swift"
ROOTVIEW = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift"
STORE = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift"
WORKSPACE = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacWorkspaceSheet.swift"
TOOLS = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotToolsSheet.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class TheMenuOpensAllThree(unittest.TestCase):
    def test_the_bots_panel_carries_them(self) -> None:
        # The verbs moved from the header's dropdown into the panel the name opens: a panel stays
        # open beside the chat it acts on, a dropdown has to be re-opened for every verb.
        panel = read(PANEL)
        # The same words as the phone's page: Library, MCP, and the new Routines door.
        for verb in ("Library", "Skills", "MCP", "Routines"):
            self.assertIn(f'row("{verb}"', panel)
        for call in ("store.openWorkspace(bot)", "store.openSkills(bot)", "store.openMCP(bot)",
                     "store.openRoutines(bot)"):
            self.assertIn(call, panel)
        # And the header no longer keeps a menu of its own.
        self.assertNotIn("moreMenu", read(HEADER))

    def test_the_panel_keeps_one_grouping(self) -> None:
        panel = read(PANEL)
        block = panel
        # The documents, then what the bot may reach for: the phone's order, in the panel.
        self.assertLess(block.index('row("Library"'), block.index('row("Skills"'))
        self.assertLess(block.index('row("Skills"'), block.index('row("MCP"'))
        self.assertLess(block.index('row("MCP"'), block.index('row("Routines"'))


class OneModalAtATime(unittest.TestCase):
    def test_the_window_has_a_route_for_each(self) -> None:
        root = read(ROOTVIEW)
        for case in ("case workspace(Bot)", "case skills(Bot)", "case mcp(Bot)",
                     "case routines(Bot)"):
            self.assertIn(case, root)
        self.assertIn("MacWorkspaceSheet(bot: bot, client: store.workspace, model: store.model)", root)
        self.assertIn("MacBotToolsSheet(bot: bot, kind: .skills, model: store.model)", root)
        self.assertIn("MacBotToolsSheet(bot: bot, kind: .mcp, model: store.model)", root)

    def test_opening_one_closes_the_others(self) -> None:
        store = read(STORE)
        self.assertIn("private func closePanels()", store)
        for opener in ("func openWorkspace", "func openSkills", "func openMCP",
                       "func openRoutines"):
            body = store.split(opener, 1)[1].split("}", 1)[0]
            self.assertIn("closePanels()", body, f"{opener} must not stack a second sheet")

    def test_dismissing_clears_every_flag(self) -> None:
        root = read(ROOTVIEW)
        setter = root.split("set: { route in", 1)[1].split(")\n", 1)[0]
        for flag in ("store.workspaceBot = nil", "store.skillsBot = nil", "store.mcpBot = nil",
                     "store.routinesBot = nil"):
            self.assertIn(flag, setter)

    def test_the_workspace_client_presents_the_device_access_token(self) -> None:
        store = read(STORE)
        block = store.split("var workspace: WorkspaceClient", 1)[1].split("func toggleComputerPanel", 1)[0]
        # The window's one credential, refreshed in place: a ticket would be spent by the first call
        # and dead for the second.
        self.assertIn("self?.credential", block)
        self.assertIn("credential.bearer()", block)
        self.assertNotIn("mintedTicket()", block)


class TheViewersStayHonest(unittest.TestCase):
    def test_the_document_viewer_renders_what_it_can_and_says_what_it_cannot(self) -> None:
        sheet = read(WORKSPACE)
        self.assertIn("PDFDocument(data: data)", sheet)
        self.assertIn("NSImage(data: data)", sheet)
        self.assertIn("No preview for this kind of file", sheet)

    def test_it_is_read_only(self) -> None:
        sheet = read(WORKSPACE)
        for verb in ("removeItem(", "moveItem(", "trashItem("):
            self.assertNotIn(verb, sheet)

    def test_the_skill_list_is_the_hub_index_too(self) -> None:
        tools = read(TOOLS)
        phone = read(ROOT / "Apps" / "DuneMobile" / "Views" / "BotToolsSheet.swift")
        # One index, both shells: the host's own skills route through the model's shared read,
        # never the profile folder's copy.
        self.assertIn("model.skills(for: bot.id)", tools,
                      "the Mac must read the same index as the phone, not the profile folder")
        self.assertIn("model.skills(for: bot.id)", phone,
                      "the phone changed index without the Mac following")

    def test_a_failed_toggle_moves_back(self) -> None:
        tools = read(TOOLS)
        self.assertIn("described = current", tools)


if __name__ == "__main__":
    unittest.main()
