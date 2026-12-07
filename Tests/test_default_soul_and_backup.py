"""The soul a new bot starts from, and a JSON copy of the roster.

Asked for 2026-11-15: "an option to set the default bot soul instructions" and "a custom backup
which saves all bot infos like bot name, description, memory, soul, routines as json files".

The host behaviour lives in `duned/src/bridge_routes.rs` (defaults) and `duned/src/backup.rs`
(export/restore), with its own Rust tests; this pins what the apps do with it.
"""

from __future__ import annotations

import unittest
from pathlib import Path
from _daemon import DAEMON

ROOT = Path(__file__).resolve().parents[1]
# The host service is the Rust crate in `duned/` now.
DEFAULTS = (DAEMON / "src" / "bridge_routes.rs").read_text(encoding="utf-8")
BACKUP = (DAEMON / "src" / "backup.rs").read_text(encoding="utf-8")
APP_PY = (DAEMON / "src" / "main.rs").read_text(encoding="utf-8")

KIT = (ROOT / "Sources" / "DuneKit" / "BotDefaults.swift").read_text(encoding="utf-8")
POINTER = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
PANES = (ROOT / "Sources" / "DuneUI" / "BotSettingsPanes.swift").read_text(encoding="utf-8")
IOS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
MAC = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(encoding="utf-8")


class TheDefaultSoulLivesOnTheHost(unittest.TestCase):
    def test_both_verbs_exist_and_are_mounted(self) -> None:
        # Retargeted from `dune_bridge/bot_defaults.py` (deleted with the Python bridge).
        self.assertIn("pub async fn get_defaults(", DEFAULTS)
        self.assertIn("pub async fn put_defaults_soul(", DEFAULTS)
        self.assertIn('"/v1/bot-defaults"', APP_PY)
        self.assertIn('"/v1/bot-defaults/soul"', APP_PY)

    def test_an_empty_text_is_the_reset(self) -> None:
        # The bridge unlinked the file; duned keeps the document and marks it absent, which the
        # app reads as "no default soul" just the same.
        self.assertIn('"present": !text.trim().is_empty()', DEFAULTS)

    def test_it_does_not_guess_dunes_wording(self) -> None:
        """The built-in default is read from the install, not copied into this repo."""
        self.assertIn('"built_in": null', DEFAULTS)

    # Removed with the Python bridge: `test_a_soul_has_a_ceiling` guarded
    # `bot_defaults.py::MAX_SOUL_CHARS = 64_000`. duned's defaults document has no length ceiling
    # (the engine's own profiles.configure is the only writer), so there is no constant to assert;
    # the missing cap is reported with this change.


class TheBackupIsConfigOnly(unittest.TestCase):
    def test_the_two_routes_exist_and_are_mounted(self) -> None:
        self.assertIn("pub async fn export(", BACKUP)
        self.assertIn("pub async fn restore(", BACKUP)
        self.assertIn('"/v1/backup"', APP_PY)
        self.assertIn('"/v1/backup/restore"', APP_PY)

    def test_it_reads_every_document_a_bot_is(self) -> None:
        for name in ("SOUL.md", "memories/MEMORY.md", "memories/USER.md"):
            self.assertIn(name, BACKUP)
        # Schedules used to be the engine's `cron/jobs.json`. This host's own scheduler keeps
        # `routines.json` (`routines_host`), and the import writes there too — writing only the
        # engine's store is why a live import landed the bots and none of their routines.
        self.assertIn("crate::routines_host::add(", BACKUP)
        self.assertIn('"NOTES.md"', BACKUP)
        self.assertIn('"description": description,', BACKUP)

    def test_it_carries_no_conversations(self) -> None:
        self.assertNotIn("state.db", BACKUP)
        self.assertNotIn("sessions", BACKUP)

    def test_a_restore_never_overwrites_a_live_bot(self) -> None:
        # The default path still refuses to write over a live bot's own words; only the explicit
        # "overwrite" mode may, and it has to be named in the code to exist.
        self.assertIn('if !here.trim().is_empty() && mode != "overwrite"', BACKUP)
        self.assertIn('matches!(mode, "merge" | "overwrite" | "copy")', BACKUP)

    def test_restoring_twice_does_not_double_a_schedule(self) -> None:
        # The engine mints its own job ids, so duned compares name + schedule against what the
        # bot already has instead of the backup's own id.
        self.assertIn("if known.contains(&(name.clone(), schedule.clone()))", BACKUP)

    def test_a_newer_backup_is_refused(self) -> None:
        self.assertIn("const IMPORT_VERSION: i64 = 2", BACKUP)
        self.assertIn("StatusCode::CONFLICT", BACKUP)

    def test_a_profile_name_is_checked_before_a_directory_is_made(self) -> None:
        # The name is validated before any directory is made, whatever the entry is called here.
        self.assertIn("fn valid_profile(name: &str) -> bool", BACKUP)
        body = BACKUP.split("if !valid_profile(&wanted)", 1)
        self.assertEqual(len(body), 2, "the import validates the name it is about to create")


class ANewBotStartsFromTheSavedDefaultSoul(unittest.TestCase):
    """The owner's report: a bot created from the app came up with an empty soul.

    The Rust guard (`bot_admin::tests::a_new_bot_starts_from_the_saved_default_soul` and its two
    neighbours) is the behaviour; this pins the shape of the write, because the failure mode was a
    create that never wrote a soul at all.
    """

    BOT_ADMIN = (DAEMON / "src" / "bot_admin.rs").read_text(encoding="utf-8")
    INSTRUCTIONS = (DAEMON / "src" / "instructions.rs").read_text(encoding="utf-8")

    def test_create_reads_the_saved_default_and_seeds_it(self) -> None:
        self.assertIn("crate::bridge_routes::default_soul(home)", self.BOT_ADMIN,
                      "create reads `bot_defaults`, the document the settings screen wrote")
        self.assertIn("crate::instructions::seed_soul(home, &name, &soul)", self.BOT_ADMIN,
                      "and writes it as the new bot's own soul document")

    def test_the_seed_is_the_same_document_the_route_writes(self) -> None:
        # One path, one writer: the seed goes through `document_path` and the same `write_document`
        # the route wraps, not a second file convention the Soul pane would never read.
        self.assertIn('pub const SOUL: &str = "soul"', self.INSTRUCTIONS)
        self.assertIn("write_document(&document_path(home, bot, name), text)", self.INSTRUCTIONS)
        self.assertIn("seed_document(home, bot, SOUL, text).map(|_| ())", self.INSTRUCTIONS,
                      "the create's soul is the shared seed's, not a second writer")
        self.assertIn("fn write_atomic(path: &FsPath, text: &str) -> Result<(), Fail>", self.INSTRUCTIONS)
        self.assertIn("write_document(path, text).map_err(|refusal| bad(refusal.status, refusal.message))",
                      self.INSTRUCTIONS)
        # And the route's own ceiling, so a seeded soul cannot be one a save would refuse.
        self.assertIn("if text.len() > MAX_DOCUMENT_BYTES", self.INSTRUCTIONS)

    def test_a_symlinked_soul_is_refused_on_both_writers(self) -> None:
        # The seed shares the route's protection: a `soul.md` that is a symlink is a `409` on the
        # route and a refusal on the seed, never a write through the link.
        self.assertIn("StatusCode::CONFLICT,\n            \"refusing to write through a symlink\",",
                      self.INSTRUCTIONS)
        self.assertIn("fn a_seeded_soul_is_not_written_through_a_symlink()", self.INSTRUCTIONS)

    def test_a_fresh_host_falls_back_to_the_builtin_soul(self) -> None:
        # Nothing saved (or only whitespace) is the built-in baseline, compiled into the binary,
        # never an empty soul. The empty soul a fresh host used to create is the report this closes.
        self.assertIn('include_str!("../assets/default-soul.md")', DEFAULTS)
        self.assertIn("Some(saved.unwrap_or_else(|| BUILTIN_SOUL.trim_end().to_string()))", DEFAULTS)
        self.assertIn(".filter(|text| !text.trim().is_empty())", DEFAULTS)
        # The shipped soul is identity only: the fleet rules are host text now (one copy for every
        # bot), so the seeded soul must not carry a second copy that can drift.
        soul = (DAEMON / "assets" / "default-soul.md").read_text(encoding="utf-8")
        self.assertTrue(soul.startswith("# A Dunebot"), soul[:60])
        self.assertNotIn("Never work silently", soul)
        self.assertNotIn("Cards first", soul)
        instructions = (DAEMON / "src" / "instructions.rs").read_text(encoding="utf-8")
        self.assertIn("pub const FLEET_RULES: &str", instructions)
        self.assertIn("**Report as you work.**", instructions)
        self.assertIn("**Cards first, every bot, every turn.**", instructions)
        # An explicit empty write still writes nothing through the instruction path.
        self.assertIn("if text.trim().is_empty() {\n        return Seed::Nothing;", self.INSTRUCTIONS)

    def test_both_create_paths_are_the_one_create(self) -> None:
        # `POST /v1/bots` and the web form's `POST /app/bots` both call `bot_admin::create`, so the
        # seed cannot be applied to one surface only.
        web = (DAEMON / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
        self.assertIn("crate::bot_admin::create(", web)
        self.assertIn("create(&st.home, &st.data_home, path_env.as_deref(), &new)", self.BOT_ADMIN)


class BothAppsEditTheSameThing(unittest.TestCase):
    def test_the_client_carries_the_four_verbs(self) -> None:
        for token in ("func botDefaults", "func setDefaultSoul", "func exportBackup",
                      "func restoreBackup"):
            # The protocol requirement and `HostHTTPClient`'s implementation, in one file.
            self.assertGreaterEqual(POINTER.count(token), 2, token)

    def test_the_hosts_answers_are_typed(self) -> None:
        self.assertIn("public struct BotDefaults", KIT)
        self.assertIn("public struct BackupRestoreResult", KIT)
        self.assertIn('case builtIn = "built_in"', KIT)
        # The keys are named explicitly, so the decoder must not rewrite them first: with
        # `.convertFromSnakeCase`, `built_in` and `updated_at` never match their CodingKeys.
        self.assertIn('case updatedAt = "updated_at"', KIT)
        defaults_block = KIT[KIT.index("public struct BotDefaults"):
                            KIT.index("public struct BackupRestoreResult")]
        self.assertNotIn("keyDecodingStrategy = .convertFromSnakeCase", defaults_block)

    def test_a_restore_rereads_the_roster(self) -> None:
        self.assertIn("await loadBots()", MODEL)
        self.assertIn("await loadBotCategories()", MODEL)

    def test_a_failed_save_says_so_instead_of_going_quiet(self) -> None:
        self.assertIn("The host refused the change", MODEL)
        self.assertIn("The host refused the file", MODEL)

    def test_both_screens_draw_both_panes(self) -> None:
        self.assertIn("public struct DefaultSoulPane", PANES)
        self.assertIn("public struct BackupPane", PANES)
        self.assertIn("rosterSection", IOS)
        self.assertIn("DefaultSoulPane(current: model.botDefaults.soul.text", IOS)
        self.assertIn("DefaultSoulPane(current: model.botDefaults.soul.text", MAC)
        self.assertIn("BackupPane(botCount: model.bots.count", MAC)

    def test_the_routine_restart_is_not_hidden(self) -> None:
        self.assertIn("restartRequired", KIT)
        self.assertIn("restart the host for the restored routines to run", PANES)


class TheBoxStartsWithTheTextTheHostServes(unittest.TestCase):
    """The owner's screenshot: an empty box while the host was answering with a default soul.

    The pane was seeded once in `init`, before `loadBotDefaults()` had answered, and a `@State`
    initial value is never read again — so the text sat in the model and never reached the editor.
    These pin the two properties that stop it: the box follows the decoded `soul.text`, and the
    line above it says where that text came from.
    """

    def test_the_editor_follows_the_hosts_text_after_it_lands(self) -> None:
        # Both apps hand the pane the decoded text, not a flag saying a default was saved.
        self.assertIn("DefaultSoulPane(current: model.botDefaults.soul.text", IOS)
        self.assertIn("DefaultSoulPane(current: model.botDefaults.soul.text", MAC)
        self.assertIn("private let current: String", PANES)
        self.assertIn("readFailed: model.botDefaultsReadFailed", IOS)
        self.assertIn("readFailed: model.botDefaultsReadFailed", MAC)
        # The Mac pane sits in a tab that reaches the model through the store; it must observe the
        # model itself or the answer that arrives after the first render never redraws the box.
        self.assertIn("@ObservedObject var model: AppModel", MAC)
        self.assertIn("model: store.model", MAC)
        # The host's answer can arrive after the first render, so the editor follows it by identity.
        self.assertIn(".onChange(of: hostText, initial: true)", PANES)
        self.assertIn("text = hostText", PANES)
        self.assertIn("_text = State(initialValue: Self.shownText(saved: current,", PANES)
        self.assertNotIn("_text = State(initialValue: current)", PANES,
                         "a one-shot seed leaves the box empty when the answer lands later")
        self.assertIn("return builtIn ?? \"\"", PANES,
                      "an empty saved text must fall back to the host's built-in, not a blank box")

    def test_the_line_above_the_box_names_both_provenances(self) -> None:
        self.assertIn("Built into this host — edit it and Save to make it yours", PANES)
        self.assertIn("Your default — new bots start from this", PANES)
        self.assertIn("The defaults could not be read.", PANES)
        self.assertIn("Text(provenance)", PANES)

    def test_a_clear_rereads_and_shows_the_builtin_again(self) -> None:
        commit = PANES[PANES.index("private func commit(reset: Bool) async"):]
        self.assertIn("await onChange()", commit,
                      "a clear must re-read the defaults instead of assuming an empty box")
        self.assertIn("Cleared. New bots start from this host's built-in again", commit)
        self.assertIn("seenBuiltIn", PANES,
                      "the built-in the host served before the clear is kept for the box")

    def test_a_failed_read_says_so_and_does_not_invent_text(self) -> None:
        self.assertIn("botDefaultsReadFailed", MODEL)
        self.assertIn("botDefaultsReadFailed = true", MODEL)
        self.assertIn("if readFailed { return \"\" }", PANES)


if __name__ == "__main__":
    unittest.main()

def test_a_backup_from_the_fork_is_accepted_for_import():
    """The owner moved bots over from the product this one grew out of: same document, same shape."""
    source = (ROOT / "duned" / "src" / "backup.rs").read_text(encoding="utf-8")
    assert "KIND_SUFFIX" in source, "the accepted kinds are hard-coded to one product again"
    assert "accepted_kind" in source, "there is no single place that decides which kinds are read"
    assert "'-bot-backup'" in source, "the refusal no longer says what a backup looks like"


def test_an_imported_bot_gets_the_binding_the_roster_reads():
    """A bot an import creates must be a bot `GET /v1/bots` lists, not files in a directory.

    Reproduced on a direct host: an import answered "created" for every bot and wrote their files,
    and the roster — bots with `harness/binding.json` — still listed none. The files were right and
    the owner saw nothing, which no file-level test could see. The step is the one `POST /v1/bots`
    uses, so an imported bot is bound, has the home a turn needs, and is written the model.
    """
    source = (ROOT / "duned" / "src" / "backup.rs").read_text(encoding="utf-8")
    admin = (ROOT / "duned" / "src" / "bot_admin.rs").read_text(encoding="utf-8")
    import_body = source[source.index("pub(crate) async fn import_backup("):]
    lander = source[source.index("fn land_created_bot("):source.index("fn read_text(")]
    assert "land_created_bot(st, &target)" in import_body, (
        "an imported bot is written as files only, so it exists on disk and in no roster"
    )
    assert "crate::bot_admin::write_binding_and_prepare(" in lander, (
        "an imported bot gets no binding, home or model, so GET /v1/bots cannot list it"
    )
    assert import_body.count("land_created_bot(st, &target)") == 1, (
        "the import binds a bot it did not create, which would overwrite the owner's own binding"
    )
    assert "write_binding_and_prepare(home, &name, &binding_file)" in admin, (
        "the import no longer takes the same step POST /v1/bots takes"
    )
    assert "crate::bots_index::list_bots(" in source, (
        "no test reads the roster after an import, so this cannot fail again where it failed before"
    )


def test_the_picker_lets_a_file_without_an_extension_through():
    """An export saved as a bare name is greyed out in the picker and cannot be chosen at all."""
    panes = (ROOT / "Sources" / "DuneUI" / "BotSettingsPanes.swift").read_text(encoding="utf-8")
    assert "allowedContentTypes: [.json, .zip, .item]" in panes, (
        "the picker only accepts json and zip, so any other file it is handed cannot be selected"
    )
