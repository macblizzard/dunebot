"""The bot's workspace, as a place to read: the list, the viewer, and how the app asks for them.

The host is duned (`duned/src/workspace.rs`), which is part of this repository now; its own Rust
tests run beside the handlers. This file guards the three things a source scan can catch and a
screenshot cannot: that the ⋯ menu offers the workspace, that the app asks the route the host actually
serves, and that the viewer does not pretend to render formats it cannot.
"""
from __future__ import annotations

import unittest
from pathlib import Path
from _daemon import DAEMON

ROOT = Path(__file__).resolve().parents[1]

KIT = ROOT / "Sources" / "DuneKit" / "WorkspaceBrowser.swift"
SHEET = ROOT / "Apps" / "DuneMobile" / "Views" / "WorkspaceSheet.swift"
SCREEN = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
DRAWER = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift"
ENV = ROOT / "Apps" / "DuneMobile" / "App" / "AppEnvironment.swift"
HOST = DAEMON / "src"
BRIDGE = HOST / "workspace.rs"
ROUTES = HOST / "main.rs"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class TheMenuOffersIt(unittest.TestCase):
    def test_the_drawer_has_a_workspace_row(self) -> None:
        # The phone's ⋯ became a page opened from the trailing edge (reported 2026-11-12); the row
        # moved with it, and it still opens the same sheet.
        # Renamed "Library" on 2026-11-14: it opens this bot's files, and only the code still
        # calls the folder a workspace.
        self.assertIn('row("Library", systemImage: "folder"', read(DRAWER))
        self.assertIn("onWorkspace: { closeDrawer(); showWorkspace = true }", read(SCREEN))

    def test_the_sheet_is_given_the_bot_and_the_client(self) -> None:
        self.assertIn("WorkspaceSheet(bot: bot, client: app.workspace, model: app.model)", read(SCREEN))
        self.assertIn("let workspace: WorkspaceClient", read(ENV))

    def test_the_client_presents_the_device_access_token(self) -> None:
        # A ticket is spent by the one call that carries it; the access token is good for 300 s and
        # is refreshed once, by the one credential every client in this file shares.
        env = read(ENV)
        self.assertIn("self.workspace = WorkspaceClient(endpoint:", env)
        workspace = env.split("self.workspace = WorkspaceClient", 1)[1][:600]
        # The device's access token from the one shared credential — not a one-use ticket, which a
        # second call in the same screen would present already spent.
        self.assertIn("credentials.credential(", workspace)
        self.assertIn("credential.bearer()", workspace)
        self.assertNotIn("mintTicket", workspace)


class ItSpeaksTheRouteTheBridgeServes(unittest.TestCase):
    def test_the_paths_match(self) -> None:
        kit = read(KIT)
        self.assertIn('"v1/workspace/\\(profile)"', kit)
        self.assertIn('"v1/workspace/\\(profile)/file"', kit)
        self.assertIn("queryItems = [URLQueryItem(name: \"path\"", kit)

    def test_the_host_serves_exactly_those(self) -> None:
        # Retargeted from `dune_bridge/workspace.py` (deleted with the Python bridge).
        routes = read(ROUTES)
        self.assertIn('"/v1/workspace/{profile}"', routes)
        self.assertIn('"/v1/workspace/{profile}/file"', routes)

    def test_the_payload_fields_are_the_ones_decoded(self) -> None:
        bridge, kit = read(BRIDGE), read(KIT)
        for field in ("name", "path", "source", "kind", "size", "modified", "previewable"):
            self.assertIn(f'"{field}":', bridge, f"the host must send {field}")
            self.assertIn(f"public let {field}", kit, f"the client decodes {field}")


class TheViewerIsHonest(unittest.TestCase):
    def test_text_pdf_and_images_each_get_their_own_renderer(self) -> None:
        sheet = read(SHEET)
        self.assertIn("PDFDocument(data: data)", sheet)
        self.assertIn("UIImage(data: data)", sheet)
        self.assertIn("String(data: data, encoding: .utf8)", sheet)

    def test_an_unpreviewable_file_says_so_instead_of_showing_blank(self) -> None:
        sheet = read(SHEET)
        self.assertIn("No preview for this kind of file", sheet)
        self.assertNotIn("Text(\"\")\n", sheet)

    def test_a_capped_list_is_admitted(self) -> None:
        self.assertIn("listing?.truncated == true", read(SHEET))


class TheWorkspaceCannotBeUsedAsAFileManager(unittest.TestCase):
    def test_nothing_here_writes(self) -> None:
        kit = read(KIT)
        for verb in ("delete(", "rename(", "move(", "write(to:"):
            self.assertNotIn(verb, kit, f"a viewer must not {verb}")

    def test_the_host_follows_no_links(self) -> None:
        # Retargeted from `dune_bridge/workspace.py` — same two guards, Rust spelling: a symlink
        # entry is skipped on the way out, and the resolved path must still start with the root.
        bridge = read(BRIDGE)
        self.assertIn("meta.file_type().is_symlink()", bridge)
        self.assertIn("Component::ParentDir", bridge)


if __name__ == "__main__":
    unittest.main()
