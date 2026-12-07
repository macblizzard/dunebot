"""The host's own file store, the skill every bot gets, and the `file` card.

The owner's ask: "I want to have this builtin so that any bot can share files with me from a
central place and they just send me links from there which I can actually download on my client
device" — plus "the bots should share files in cards" and "every bot must know how to do this".

The host behaviour is Rust (`duned/src/files.rs`) and is proved by `cargo test files::`. This file
pins what a static read can prove: the routes are mounted, the soul no longer promises a directory
that does not exist, the skill and its helper ship and are installed for a new bot, the block is in
the catalogue and every renderer draws it, and the panes actually call the routes.
"""

from __future__ import annotations

import json
import os
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DUNED = ROOT / "duned" / "src"
FILES = (DUNED / "files.rs").read_text(encoding="utf-8")
MAIN = (DUNED / "main.rs").read_text(encoding="utf-8")
SKILLS = (DUNED / "skills.rs").read_text(encoding="utf-8")
STORE = (DUNED / "store.rs").read_text(encoding="utf-8")
BOT_ADMIN = (DUNED / "bot_admin.rs").read_text(encoding="utf-8")
CARDS = (DUNED / "cards.rs").read_text(encoding="utf-8")
PROMPT_DIR = DUNED / "prompt"
FLEET_SOURCE = (PROMPT_DIR / "fleet.rs").read_text(encoding="utf-8")
MOD_SOURCE = (PROMPT_DIR / "mod.rs").read_text(encoding="utf-8")
INSTRUCTIONS = (DUNED / "instructions.rs").read_text(encoding="utf-8")

SKILL_DIR = ROOT / "duned" / "assets" / "agent-skills" / "file-share"
SKILL = (SKILL_DIR / "SKILL.md").read_text(encoding="utf-8")
HELPER = ROOT / "duned" / "assets" / "agent-skills" / "bin" / "share_file"

CATALOGUE = json.loads(
    (ROOT / "duned" / "assets" / "blocks" / "catalog.json").read_text(encoding="utf-8")
)
CATALOGUE_BY_KIND = {entry["kind"]: entry for entry in CATALOGUE["blocks"]}

MODEL = (ROOT / "Sources" / "DuneCards" / "BlocksModel.swift").read_text(encoding="utf-8")
BLOCKS_VIEW = (ROOT / "Sources" / "DuneCards" / "BlocksView.swift").read_text(encoding="utf-8")
BLOCKS_TALK = (ROOT / "Sources" / "DuneCards" / "BlocksTalk.swift").read_text(encoding="utf-8")
BLOCKS_JS = (ROOT / "duned" / "assets" / "web" / "blocks.js").read_text(encoding="utf-8")

MAC_SETTINGS = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(
    encoding="utf-8"
)
IOS_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(
    encoding="utf-8"
)
FILES_PANE = (ROOT / "Sources" / "DuneUI" / "FilesPane.swift").read_text(encoding="utf-8")
MAC_LIBRARY = (ROOT / "Apps" / "DuneMac" / "Workspace" / "MacWorkspaceSheet.swift").read_text(
    encoding="utf-8"
)
IOS_LIBRARY = (ROOT / "Apps" / "DuneMobile" / "Views" / "WorkspaceSheet.swift").read_text(
    encoding="utf-8"
)
APP_MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
WEB_FILES = (DUNED / "web" / "files.rs").read_text(encoding="utf-8")
WEB_LIBRARY = (DUNED / "web" / "library.rs").read_text(encoding="utf-8")
WEB_MOD = (DUNED / "web" / "mod.rs").read_text(encoding="utf-8")
MATRIX = (ROOT / "docs" / "FEATURE_MATRIX.md").read_text(encoding="utf-8")


class TheFleetRulesStopPromisingADirectoryThatIsNotThere(unittest.TestCase):
    """The file rule now lives once, in the host's fleet block, not in seventeen souls."""

    def test_the_file_bullet_points_at_the_shipped_skill(self) -> None:
        self.assertIn("pub const FILES_RULE: &str", FLEET_SOURCE)
        bullet = re.search(r'FILES_RULE: &str = r#"(.*?)"#;', FLEET_SOURCE, re.S)
        self.assertIsNotNone(bullet, "the file rule is not a prompt constant")
        self.assertIn("file-share", bullet.group(1), "the rule must name the skill every bot is given")
        self.assertNotIn("/srv/dunebot-files", FLEET_SOURCE, "the dead directory is still promised")
        self.assertNotIn("/srv/dunebot-files", MOD_SOURCE, "the dead directory is still promised")
        self.assertNotIn("verify HTTP 200", FLEET_SOURCE, "the rules ask for a check nothing can pass")

    def test_the_skill_is_short_enough_to_be_an_instruction(self) -> None:
        # The block is not documentation (asked for in the brief): one line, and it is a rule.
        bullet = re.search(r'FILES_RULE: &str = r#"(.*?)"#;', FLEET_SOURCE, re.S).group(1)
        self.assertLess(len(bullet), 320, "the file rule grew into a paragraph")


class TheRoutesAreMounted(unittest.TestCase):
    def test_the_four_verbs_exist(self) -> None:
        for route in (
            '"/v1/files"',
            '"/v1/files/{bot}/{name}"',
            '"/files/{bot}/{name}"',
        ):
            self.assertIn(route, MAIN, f"{route} is not mounted")
        self.assertIn("get(files::list)", MAIN)
        self.assertIn("post(files::save)", MAIN)
        self.assertIn(".delete(files::delete)", MAIN)
        self.assertIn("get(files::download)", MAIN)

    def test_the_cap_is_the_documented_one(self) -> None:
        self.assertIn("pub const MAX_FILE_BYTES: usize = 100 * 1024 * 1024;", FILES)
        self.assertIn("the host stores files up to 100 MB", FILES)
        # The route also refuses before buffering: the handler's sentence must be the one seen.
        self.assertIn("DefaultBodyLimit::max(files::MAX_FILE_BYTES + 1024)", MAIN)

    def test_the_link_lives_seven_days_and_is_signed(self) -> None:
        self.assertIn("pub const LINK_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;", FILES)
        self.assertIn("fn hmac_sha256", FILES)
        self.assertIn("fn signature(", FILES)
        self.assertIn("format!(\"{bot}\\n{name}\\n{exp}\")", FILES)
        self.assertIn(".host-key", FILES)
        self.assertIn("0o600", FILES)

    def test_the_origin_is_the_requests_unless_it_is_loopback(self) -> None:
        self.assertIn("fn resolve_origin(headers: &HeaderMap, configured: Option<&str>)",
                      FILES.replace("pub(crate) ", ""))
        self.assertIn("x-forwarded-proto", FILES)
        self.assertIn("x-forwarded-host", FILES)
        self.assertIn("header::HOST", FILES)
        # The old fallback was the bug: loopback must never be a default origin.
        self.assertNotIn('unwrap_or("127.0.0.1:8788")', FILES)
        self.assertIn("fn is_loopback_host", FILES)
        self.assertIn("NO_PUBLIC_URL_REASON", FILES)

    def test_a_range_is_answered_not_ignored(self) -> None:
        self.assertIn("StatusCode::PARTIAL_CONTENT", FILES)
        self.assertIn("CONTENT_RANGE", FILES)
        self.assertIn("RANGE_NOT_SATISFIABLE", FILES)

    def test_the_store_is_on_the_data_volume_and_in_the_database(self) -> None:
        self.assertIn('home.join("files")', FILES)
        self.assertIn("CREATE TABLE IF NOT EXISTS host_files", STORE)
        self.assertIn("SCHEMA_VERSION: i32 = 8", STORE)

    def test_the_rust_guards_exist_for_every_refusal(self) -> None:
        for guard in (
            "a_saved_file_comes_back_through_its_signed_link_with_the_right_headers",
            "a_wrong_signature_and_an_expired_link_are_refused_with_a_sentence",
            "traversal_and_separators_are_refused_before_anything_is_joined_to_a_path",
            "the_cap_is_refused_and_the_sentence_names_it",
            "saving_the_same_name_twice_gets_a_suffix_and_keeps_both_files",
            "a_range_returns_206_with_exactly_the_requested_slice",
            "a_file_survives_a_fresh_process_on_the_same_data_directory",
            "the_listing_is_per_bot_newest_first",
            "delete_removes_the_file_and_the_old_link_then_404s",
            "the_signing_key_is_0600_and_never_appears_in_an_answer_or_a_log",
            "a_loopback_request_with_a_configured_base_mints_the_configured_origin",
            "a_loopback_request_with_no_base_refuses_the_link_and_says_why",
            "a_real_host_and_a_forwarded_host_are_kept",
            "the_public_address_setting_round_trips_and_refuses_a_bad_value",
            "a_loopback_host_is_recognised_in_every_spelling",
        ):
            self.assertIn(guard, FILES, f"the guard `{guard}` is gone")


class EveryBotGetsTheSkill(unittest.TestCase):
    def test_the_skill_ships_with_the_host(self) -> None:
        self.assertIn('name: "file-share"', SKILLS)
        self.assertIn('include_str!("../assets/agent-skills/file-share/SKILL.md")', SKILLS)
        self.assertIn('name: "share_file"', SKILLS)
        self.assertIn('include_bytes!("../assets/agent-skills/bin/share_file")', SKILLS)

    def test_a_new_bot_is_given_it_by_the_create_path(self) -> None:
        # `bot_admin::create` runs the same install the boot does; this is the call that makes a
        # bot created minutes after launch able to share a file.
        self.assertIn("crate::skills::install_for_bot(", BOT_ADMIN)
        create = BOT_ADMIN[BOT_ADMIN.index("pub fn create("):]
        self.assertIn("crate::skills::install_for_bot(", create)

    def test_the_rust_guard_installs_it_for_a_new_bot_and_checks_the_mode(self) -> None:
        self.assertIn("fn a_new_bot_gets_the_file_share_skill_and_its_helper_runs", SKILLS)
        guard = SKILLS[SKILLS.index("fn a_new_bot_gets_the_file_share_skill_and_its_helper_runs"):]
        self.assertIn("install_for_bot(&state, \"newbot\"", guard)
        self.assertIn("install_scripts(&state)", guard)
        self.assertIn("mode & 0o111", guard)

    def test_the_helper_is_an_executable_script_in_the_tree(self) -> None:
        self.assertTrue(HELPER.is_file())
        self.assertEqual(HELPER.stat().st_mode & 0o111, 0o111, "share_file must be executable")
        self.assertTrue(HELPER.read_text(encoding="utf-8").startswith("#!/usr/bin/env python3"))

    def test_the_token_comes_from_the_harness_never_a_literal(self) -> None:
        source = HELPER.read_text(encoding="utf-8")
        self.assertIn("DUNED_LOCAL_TOKEN", source)
        self.assertIn("DUNED_LOCAL_TOKEN_FILE", source)
        self.assertIn("local.token", source)
        self.assertNotRegex(source, r"Bearer\s+[A-Za-z0-9_\-]{20,}", "a token is hardcoded")

    def test_the_helper_prints_the_link_and_the_block_and_never_invents_one(self) -> None:
        source = HELPER.read_text(encoding="utf-8")
        self.assertIn("the host did not answer with a link", source)
        self.assertIn('answer.get("reason")', source, "the host's own sentence is not passed on")
        self.assertIn('"type": "file"', source)
        self.assertIn("json.dumps(block", source)
        self.assertIn("::card{{id=", source)

    def test_the_skill_says_the_contract_in_plain_words(self) -> None:
        for needle in (
            "Never invent a link",
            "100 MB",
            "seven days",
            "no sign-in",
            "::card{",
            "agent-blocks",
        ):
            self.assertIn(needle, SKILL, f"the skill does not say {needle!r}")


class TheBlockCatalogueAndEverySurfaceDrawIt(unittest.TestCase):
    def test_the_catalogue_has_a_file_entry_with_the_documented_fields(self) -> None:
        self.assertIn("file", CATALOGUE_BY_KIND, "the catalogue has no `file` kind")
        entry = CATALOGUE_BY_KIND.get("file") or {}
        self.assertEqual(entry["requires"], ["name", "url"])
        for field in ("name", "url", "size", "mime", "title"):
            self.assertIn(field, entry["fields"])
        self.assertIn("never an invented link", entry["use_when"].lower())
        self.assertEqual(entry["example"]["type"], "file")

    def test_the_host_validator_has_the_arm_and_accepts_http_links(self) -> None:
        self.assertIn('"file",', CARDS)
        self.assertIn('"file" => {', CARDS)
        self.assertIn("fn http_url_at", CARDS)
        # A signed link from a loopback or tailnet host is http; refusing it would make the only
        # link a local host can mint undrawable.
        self.assertIn('must be an http or https URL', CARDS)

    def test_the_swift_model_decodes_it(self) -> None:
        self.assertIn("case file(FileBlock)", MODEL)
        self.assertIn("struct FileBlock", MODEL)
        self.assertIn('case "file":', MODEL)

    def test_both_native_renderers_and_the_web_one_draw_it(self) -> None:
        self.assertIn("BlocksFileView(file: file", BLOCKS_VIEW)
        self.assertIn("struct BlocksFileView", BLOCKS_TALK)
        self.assertIn("Link(destination: file.url)", BLOCKS_TALK)
        self.assertIn('"file": drawFile', BLOCKS_JS)
        self.assertIn("function drawFile", BLOCKS_JS)
        self.assertIn('anchor("Download", spec.url)', BLOCKS_JS)

    def test_the_card_never_fetches_the_bytes_itself(self) -> None:
        # A download is the platform opening the host's link; a renderer that fetched would
        # duplicate Range/Content-Disposition in three languages.
        for source in (BLOCKS_TALK, BLOCKS_JS):
            self.assertNotIn("URLSession", source)
            self.assertNotIn("fetch(spec.url", source)


class ThePanesCallTheRoutes(unittest.TestCase):
    def test_the_native_pane_reads_and_deletes_through_the_model(self) -> None:
        self.assertIn("public func loadHostFiles", APP_MODEL)
        self.assertIn("public func deleteHostFile", APP_MODEL)
        self.assertIn("client.hostFiles(", APP_MODEL)
        self.assertIn("client.deleteHostFile(", APP_MODEL)
        self.assertIn("FilesPane(", MAC_LIBRARY)
        self.assertIn("FilesPane(", IOS_LIBRARY)
        self.assertIn("loadHostFiles(bot: bot.id)", MAC_LIBRARY)
        self.assertIn("loadHostFiles(bot: bot.id)", IOS_LIBRARY)
        self.assertIn("Copy link", FILES_PANE)
        self.assertIn('Button("Download")', FILES_PANE)
        self.assertIn("The host answered no link", FILES_PANE)
        self.assertIn("confirmationDialog", FILES_PANE)

    def test_the_client_speaks_the_routes(self) -> None:
        pointer = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(
            encoding="utf-8"
        )
        self.assertIn('bridgeGET(path)', pointer)
        self.assertIn('"v1/files"', pointer)
        self.assertIn('bridgeDELETE("v1/files/', pointer)

    def test_the_web_page_lists_and_confirms_a_delete(self) -> None:
        # The list lives in the bot's Library now; `/app/files` only sends the owner there.
        self.assertIn("Files \" (bot) \" shared with you", WEB_LIBRARY)
        self.assertIn("data-copy-url", WEB_LIBRARY)
        self.assertIn("No files yet.", WEB_LIBRARY)
        self.assertIn("The host answered no link", WEB_LIBRARY)
        self.assertIn('form method="post" action="/app/files/delete"', WEB_FILES)
        self.assertIn('Redirect::to("/app/bots")', WEB_FILES)

    def test_the_matrix_has_a_row_for_every_new_surface(self) -> None:
        for needle in (
            "POST /v1/files/{bot}/{name}",
            "GET /v1/files",
            "DELETE /v1/files/{bot}/{name}",
            "GET /files/{bot}/{name}",
            "GET /app/files",
        ):
            self.assertIn(needle, MATRIX, f"docs/FEATURE_MATRIX.md has no row for {needle}")
        self.assertTrue((ROOT / "docs" / "FILES.md").is_file(), "docs/FILES.md is missing")


class ALinkIsNeverLoopbackForABotSave(unittest.TestCase):
    """The owner's screenshot was `http://127.0.0.1:8788/files/...` in a chat: the bytes were
    fine, the host part was not. These pin the rules that remove that shape."""

    def test_the_save_handler_uses_the_resolved_origin(self) -> None:
        save = FILES[FILES.index("pub async fn save("):FILES.index("pub async fn list(")]
        self.assertIn("origin_for(&st.store, &headers)", save)
        self.assertIn("link_for(&st, &origin", save)
        self.assertIn('"reason": origin.reason', save)
        self.assertNotIn("request_origin", save)

    def test_no_code_path_defaults_to_loopback(self) -> None:
        # The only `127.0.0.1` left in the store is prose (the bug it explains), never a URL.
        self.assertNotIn('unwrap_or("127.0.0.1:8788")', FILES)
        self.assertNotIn('format!("http://127.0.0.1', FILES)
        self.assertIn("fn is_loopback_host", FILES)
        self.assertIn("Origin::unknown()", FILES)

    def test_the_web_page_uses_the_same_origin_decision(self) -> None:
        self.assertIn("crate::files::origin_for(&web.app.store, headers)", WEB_FILES)
        self.assertNotIn("request_origin", WEB_FILES)
        self.assertIn("origin.reason", WEB_FILES)

    def test_the_skill_says_the_link_is_used_exactly_as_answered(self) -> None:
        self.assertIn("When the host answers no link", SKILL)
        self.assertIn('"url": null', SKILL)
        self.assertIn("reason", SKILL)
        self.assertIn("Do not build one from", SKILL)
        self.assertIn("`127.0.0.1`", SKILL)
        # The card is only drawn when the host answered a URL, so the skill and the catalogue agree.
        self.assertIn("Do **not** print a card", SKILL)
        self.assertIn('"url": null', CATALOGUE_BY_KIND["file"]["use_when"])

    def test_the_settings_page_draws_the_public_address_field(self) -> None:
        setup_web = (DUNED / "web" / "setup.rs").read_text(encoding="utf-8")
        self.assertIn('span class="settings-label" { "Public address" }', setup_web)
        self.assertIn('action="/app/settings/public-url"', setup_web)
        self.assertIn('name="public_url"', setup_web)
        self.assertIn("DUNED_PUBLIC_URL", setup_web)
        self.assertIn('"/app/settings/public-url", post(setup::save_public_url)', WEB_MOD)

    def test_the_setup_wizard_offers_it_and_defaults_from_the_real_origin(self) -> None:
        setup_web = (DUNED / "web" / "setup.rs").read_text(encoding="utf-8")
        # Prefilled only when the wizard was reached on an origin that is not loopback.
        self.assertIn("crate::files::resolve_origin(&headers, None)", setup_web)
        self.assertIn('name="public_url"', setup_web)
        self.assertIn("crate::files::validate_public_url", setup_web)


if __name__ == "__main__":
    unittest.main()
