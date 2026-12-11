"""A bot's shared files live in its Library, not in a second Settings screen.

The owner's ask: "we already have a library pane on the right sidebar for each bot, so whatever
files each bot share with me I suppose I should be able to see those files in the library."

These guards read the source. The Rust behaviour is proved by `cargo test` (`web/library.rs` and
`web/files.rs`), and the apps draw the list from `GET /v1/files?bot=` through
`AppModel.loadHostFiles(bot:)`.

What is pinned here:

* both Library views draw `FilesPane` and read the list for *their* bot;
* the section carries Download, Copy link and a Delete behind a confirmation;
* Settings no longer has a Files list of its own;
* a failed read is one line and no rows;
* the browser lists the same files on the bot's Library page, and the old `/app/files` list only
  redirects.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

FILES_PANE = (ROOT / "Sources" / "DuneUI" / "FilesPane.swift").read_text(encoding="utf-8")
MAC_LIBRARY = (ROOT / "Apps" / "DuneMac" / "Workspace" / "MacWorkspaceSheet.swift").read_text(
    encoding="utf-8"
)
IOS_LIBRARY = (ROOT / "Apps" / "DuneMobile" / "Views" / "WorkspaceSheet.swift").read_text(
    encoding="utf-8"
)
MAC_SETTINGS = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(
    encoding="utf-8"
)
IOS_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(
    encoding="utf-8"
)
APP_MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")

WEB_LIBRARY = (ROOT / "duned" / "src" / "web" / "library.rs").read_text(encoding="utf-8")
WEB_FILES = (ROOT / "duned" / "src" / "web" / "files.rs").read_text(encoding="utf-8")
WEB_MOD = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")


class TheLibraryPaneCarriesTheFiles(unittest.TestCase):
    def test_both_libraries_draw_the_section_for_their_own_bot(self) -> None:
        for name, source in (("Mac", MAC_LIBRARY), ("phone", IOS_LIBRARY)):
            self.assertIn("FilesPane(", source, f"{name} Library has no files section")
            self.assertIn("bot: bot.id", source, f"{name} Library does not narrow to its bot")
            self.assertIn(
                "loadHostFiles(bot: bot.id)",
                source,
                f"{name} Library does not read GET /v1/files?bot=",
            )

    def test_the_model_reads_the_bot_scoped_route(self) -> None:
        # `AppModel` is the one place the route is called; the section must not build a list of
        # its own from another bot's rows.
        self.assertIn("public func loadHostFiles(bot: String? = nil)", APP_MODEL)
        self.assertIn("client.hostFiles(bot: bot)", APP_MODEL)
        self.assertIn("client.deleteHostFile(bot: file.bot, name: file.name)", APP_MODEL)

    def test_each_row_has_download_copy_and_a_confirmed_delete(self) -> None:
        self.assertIn('Button("Download")', FILES_PANE)
        self.assertIn('Button("Copy link")', FILES_PANE)
        self.assertIn('Button("Delete") { pendingDelete = file }', FILES_PANE)
        self.assertIn('confirmationDialog("Delete this file?"', FILES_PANE)
        self.assertIn('Button("Delete", role: .destructive)', FILES_PANE)
        # The link is the host's, never a built one: the verbs only exist inside `if let url`.
        copy_at = FILES_PANE.index('Button("Copy link")')
        guard_at = FILES_PANE.index("if let url = file.url {")
        self.assertLess(guard_at, copy_at, "a link verb is drawn without the host's link")

    def test_settings_has_no_second_list(self) -> None:
        for name, source in (("Mac", MAC_SETTINGS), ("phone", IOS_SETTINGS)):
            self.assertNotIn("FilesPane(", source, f"{name} Settings still draws a second list")
            self.assertNotIn("loadHostFiles", source, f"{name} Settings still reads the store")


class AFailedReadIsOneLineAndNoRows(unittest.TestCase):
    def test_the_failure_branch_holds_only_the_sentence(self) -> None:
        failed = FILES_PANE.index("if readFailed {")
        empty = FILES_PANE.index("} else if rows.isEmpty {")
        branch = FILES_PANE[failed:empty]
        self.assertIn('Text("The host did not answer the file list.")', branch)
        self.assertNotIn("ForEach", branch, "a failed read still draws rows")
        self.assertNotIn("Button", branch, "a failed read still draws controls")
        # The rows are drawn only in the final, successful branch.
        self.assertLess(empty, FILES_PANE.index("ForEach(rows)"))

    def test_an_empty_store_is_quiet(self) -> None:
        empty = FILES_PANE.index("} else if rows.isEmpty {")
        good = FILES_PANE.index("} else {", empty)
        branch = FILES_PANE[empty:good]
        self.assertIn('Text("No files yet.")', branch)
        self.assertNotIn("ForEach", branch)
        self.assertNotIn("Refresh", branch, "an empty store still draws a toolbar")


class TheWebLibraryIsTheOneHome(unittest.TestCase):
    def test_the_bot_library_lists_its_shared_files(self) -> None:
        self.assertIn('super::files::rows(&web, &headers, Some(&bot))', WEB_LIBRARY)
        self.assertIn('"Files " (bot) " shared with you"', WEB_LIBRARY)
        self.assertIn("data-copy-url=(url)", WEB_LIBRARY)
        self.assertIn('a class="button small" href=(url) { "Download" }', WEB_LIBRARY)
        self.assertIn('"The host answered no link"', WEB_LIBRARY)
        self.assertIn('"No files yet."', WEB_LIBRARY)
        self.assertIn('"The host did not answer the file list."', WEB_LIBRARY)
        self.assertIn('"/app/files/delete?bot={}&name={}"', WEB_LIBRARY)

    def test_the_old_page_redirects_and_has_no_list(self) -> None:
        self.assertIn('Redirect::to("/app/bots")', WEB_FILES)
        self.assertNotIn("fn body(", WEB_FILES, "the old list is still rendered")
        self.assertNotIn("Files bots shared", WEB_FILES)
        self.assertIn('\"/app/files\"', WEB_MOD)
        self.assertIn('\"/app/files/delete\"', WEB_MOD)

    def test_a_delete_lands_back_on_the_bot_library(self) -> None:
        self.assertIn('let library = format!("/app/bots/{bot}/library");', WEB_FILES)
        self.assertIn("{library}?notice=", WEB_FILES)
        self.assertIn("{library}?error=", WEB_FILES)

    def test_a_markdown_file_is_rendered_and_a_pdf_is_embedded_from_a_safe_route(self) -> None:
        # Markdown goes through the host's escaping renderer, never into the page as HTML.
        self.assertIn("Preview::Markdown(text)", WEB_LIBRARY)
        self.assertIn("super::markdown::render(&text)", WEB_LIBRARY)
        self.assertIn('class="file-markdown"', WEB_LIBRARY)
        # The viewer's bytes are a session-gated, bot-relative route, not a filesystem path.
        self.assertIn('Preview::Pdf =>', WEB_LIBRARY)
        self.assertIn('class="file-pdf"', WEB_LIBRARY)
        self.assertIn('"/app/bots/{}/library/pdf?path={}"', WEB_LIBRARY)
        self.assertIn('"/app/bots/{bot}/library/pdf", get(library::pdf)', WEB_MOD)
        # Only a recognised .pdf is served, with its own type and a bounded size.
        self.assertIn("is_pdf(&path)", WEB_LIBRARY)
        self.assertIn("looks_like_pdf(head)", WEB_LIBRARY)
        self.assertIn("PDF_PREVIEW_CAP", WEB_LIBRARY)
        self.assertIn('"application/pdf".parse()', WEB_LIBRARY)
        self.assertIn('"X-Content-Type-Options", "nosniff"', WEB_LIBRARY)


if __name__ == "__main__":
    unittest.main()
