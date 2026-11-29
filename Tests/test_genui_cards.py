"""The genui cards' wiring, pinned.

The cards are the plugin's own renderer inside a webview, and every piece of that chain can be
severed by a tidy-up that looks harmless: the bridge route stops being registered, the transcript
stops stripping the directive, the app stops handing over a resolver, the page stops sending its
height. Each of those degrades to "no card, no error", which is why they are asserted here rather
than left to a screenshot.
"""
from __future__ import annotations

import pathlib
import re
import unittest

from _daemon import DAEMON
from _legacy import LEGACY_NAMES

ROOT = pathlib.Path(__file__).resolve().parents[1]
# The host service is the Rust crate in `duned/` now, and the shell it serves is an asset there.
BRIDGE_APP = (DAEMON / "src/main.rs").read_text()
GENUI = (DAEMON / "src/genui.rs").read_text()
HOST = (DAEMON / "assets/genui/host.html").read_text()
KIT = (ROOT / "Sources/DuneKit/GenUIBlocks.swift").read_text()
CARD = (ROOT / "Sources/DuneUI/GenUICard.swift").read_text()
MAC_ROW = (ROOT / "Apps/DuneMac/Conversation/TranscriptRowView.swift").read_text()
MAC_ROOT = (ROOT / "Apps/DuneMac/Workspace/WorkspaceRoot.swift").read_text()
IOS_ROW = (ROOT / "Apps/DuneMobile/Views/MobileTranscript.swift").read_text()
IOS_CHAT = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()
IOS_ENV = (ROOT / "Apps/DuneMobile/App/AppEnvironment.swift").read_text()


class BridgeTests(unittest.TestCase):
    def test_the_router_is_registered(self) -> None:
        # Retargeted from `dune_bridge/app.py` (deleted with the Python bridge): the module is
        # mounted route by route in `main.rs`.
        self.assertIn("mod genui;", BRIDGE_APP)
        for mounted in ('"/v1/genui/session"', '"/v1/genui/host"', '"/v1/genui/plugin.js"'):
            self.assertIn(mounted, BRIDGE_APP, mounted)

    def test_every_route_exists(self) -> None:
        for route in ('"/v1/genui/session"', '"/v1/genui/host"',
                      '"/v1/genui/assets/{name}"', '"/v1/genui/plugin.js"',
                      '"/v1/genui/blocks/{block_id}"',
                      '"/v1/genui/blocks/{block_id}/state"'):
            self.assertIn(route, BRIDGE_APP, route)
        self.assertIn("genui::save_block_state", BRIDGE_APP, "the state write is the PUT")

    def test_a_board_id_is_validated_before_the_disk(self) -> None:
        self.assertIn("fn valid_block(id: &str) -> bool", GENUI)
        self.assertIn("id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit()", GENUI)
        # A profile name is a directory name, so a path is refused as a name.
        self.assertIn("fn valid_bot(name: &str) -> bool", GENUI)
        self.assertIn("if !valid_block(&block_id) || !valid_bot(&q.bot)", GENUI)

    def test_only_allowlisted_assets_are_served(self) -> None:
        # The allow-list is the `match` arm set: anything else answers 404 rather than the file.
        for name in ('"app.mjs" =>', '"jsx.mjs" =>', '"sdk.mjs" =>', '"host.html" =>'):
            self.assertIn(name, GENUI, name)
        self.assertIn("_ => return not_found().into_response()", GENUI)

    def test_the_plugin_bundle_is_read_from_the_installed_plugin(self) -> None:
        # Serving a copy would freeze the cards at whatever shipped with the app.
        self.assertIn('.join("plugins")', GENUI)
        self.assertIn('.join("dune-genui")', GENUI)
        self.assertIn('.join("plugin.js")', GENUI)

    def test_a_webview_gets_a_session_not_a_device_credential(self) -> None:
        self.assertIn("const SESSION_TTL: f64 = 120.0", GENUI)
        self.assertIn("fn mint_session(", GENUI)
        self.assertIn("fn session_device(", GENUI)


class PageTests(unittest.TestCase):
    def test_the_page_builds_its_import_map_with_the_session(self) -> None:
        self.assertIn('q.get("session")', HOST)
        self.assertIn('"react": "/v1/genui/assets/app.mjs" + suffix', HOST)
        self.assertIn('"react/jsx-runtime": "/v1/genui/assets/jsx.mjs" + suffix', HOST)
        # The key is the engine's SDK specifier: the plugin bundle imports it by that name and the
        # page maps it to the local slice. Built from the needles so this file spells no old name.
        self.assertIn(f'"@{LEGACY_NAMES[0]}/plugin-sdk": "/v1/genui/assets/sdk.mjs" + suffix', HOST)

    def test_the_page_paints_the_apps_canvas_so_the_card_has_no_seam(self) -> None:
        # A webview has an under-page colour of its own (a system grey). A transparent page shows it
        # as a rectangle around the board, which is the one thing that makes a card look pasted on.
        self.assertIn("html { background-color: var(--background, transparent); }", HOST)
        self.assertIn("body { background: transparent; }", HOST)
        # ...and the canvas the page paints is the app's own, handed over in the query.
        self.assertIn('"--background": q.get("bg")', HOST)

    def test_the_page_reports_its_height_and_the_palette(self) -> None:
        self.assertIn('type: "height"', HOST)
        self.assertIn("new ResizeObserver(report)", HOST)
        for name in ('"--foreground"', '"--background"', '"--theme-primary"', '"--ui-success"'):
            self.assertIn(name, HOST, name)

    def test_a_failure_is_a_note_rather_than_a_blank_card(self) -> None:
        self.assertIn("Couldn't draw this board", HOST)


class AppTests(unittest.TestCase):
    def test_both_transcripts_draw_the_card_and_hide_the_directive(self) -> None:
        for source, name in ((MAC_ROW, "mac"), (IOS_ROW, "ios")):
            # The directive is read from the reply with any bot-made workspace link taken out
            # (that link is a file row); with no link the text is `entry.text` untouched.
            self.assertRegex(source, r"GenUITag\.boardID\(in: (?:entry\.text|files\.prose)\)", name)
            self.assertRegex(source, r"GenUITag\.textWithoutTags\((?:entry\.text|files\.prose)\)", name)
            self.assertIn("GenUICard(blockID: boardID)", source, name)

    def test_both_apps_supply_a_resolver(self) -> None:
        self.assertIn(".environment(\\.genUICards, genUICards)", MAC_ROOT)
        self.assertIn(".environment(\\.genUICards, app.genUICards(for: bot.id))", IOS_CHAT)

    def test_a_card_button_goes_through_the_composer(self) -> None:
        # The same path a typed message takes: the draft, then send.
        for source, name in ((MAC_ROOT, "mac"), (IOS_CHAT, "ios")):
            self.assertIn(".genUICardSend", source, name)
            self.assertIn("model.draft = text", source, name)

    def test_the_session_is_cached_so_a_transcript_mints_one(self) -> None:
        self.assertIn("actor GenUISessionCache", KIT)
        self.assertIn("GenUISessionCache.shared.live(bot: bot)", KIT)

    def test_the_card_is_transparent_and_sized_by_the_page(self) -> None:
        self.assertIn("underPageBackgroundColor = .clear", CARD)
        self.assertIn("view.backgroundColor = .clear", CARD)
        self.assertIn("scrollView.isScrollEnabled = false", CARD)


if __name__ == "__main__":
    unittest.main()
