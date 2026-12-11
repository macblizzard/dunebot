"""The Library's shared files are listed on the phone too, and a file opens where it is listed.

The owner, on the shipped 0.1.737: "library shows files on desktop, but still nothing on library of
bot on iOS. also on both iOS and desktop the files in library should be viewable inside the library
as well as a download".

Why the phone was empty, and what pins it shut
----------------------------------------------
The phone drew its `List` only when the *workspace* listing had rows. A bot with nothing in
`workspace/` — the normal case, since a bot shares files from its store rather than writing them to
the Library — fell into the "Nothing here yet" screen, so the shared-files section was never built
and the loader inside its `.task` never ran. The Mac drew its sections unconditionally, which is why
the same bot showed its files on one device and not the other.

So: the loader belongs to the Library's own appearance, not to a section that may never be laid out,
and the empty screen is only allowed when both halves answered empty. Both are pinned here.

These are source guards. The Rust route is proved by `cargo test` (`files::`), and the Swift is
proved by the app build, which this tree cannot run.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

FILES_PANE = (ROOT / "Sources" / "DuneUI" / "FilesPane.swift").read_text(encoding="utf-8")
VIEWER = (ROOT / "Sources" / "DuneUI" / "HostFileViewer.swift").read_text(encoding="utf-8")
HOST_MARKDOWN = (ROOT / "Sources" / "DuneUI" / "HostMarkdownView.swift").read_text(
    encoding="utf-8"
)
HOST_FILES = (ROOT / "Sources" / "DuneKit" / "HostFiles.swift").read_text(encoding="utf-8")
MAC_LIBRARY = (ROOT / "Apps" / "DuneMac" / "Workspace" / "MacWorkspaceSheet.swift").read_text(
    encoding="utf-8"
)
IOS_LIBRARY = (ROOT / "Apps" / "DuneMobile" / "Views" / "WorkspaceSheet.swift").read_text(
    encoding="utf-8"
)


class ThePhoneReadsTheStoreOnAppear(unittest.TestCase):
    def test_the_library_loads_the_store_itself(self) -> None:
        # `load()` is what `.task` runs when the Library appears; the store read must live there,
        # not in the section, or a bot with no workspace files never triggers it.
        for name, source in (("Mac", MAC_LIBRARY), ("phone", IOS_LIBRARY)):
            self.assertIn(".task { await load() }", source, f"{name} Library never loads on appear")
            load = source[source.index("private func load() async {"):]
            load = load[: load.index("\n    }")]
            self.assertIn(
                "loadHostFiles(bot: bot.id)",
                load,
                f"{name} Library does not read GET /v1/files?bot= on appear",
            )
            # Whichever order it runs in, both reads happen inside that one appearance.
            self.assertIn("client.list(profile: bot.id)", load)

    def test_the_section_does_not_fetch_on_its_own_layout(self) -> None:
        # The bug was exactly this: the fetch lived on a view that was only built when the listing
        # had rows.
        self.assertNotIn(".task { await reload() }", FILES_PANE)
        self.assertNotIn(".task", FILES_PANE.split("public var body: some View {")[1])

    def test_the_phone_only_says_empty_when_both_halves_are_empty(self) -> None:
        condition = IOS_LIBRARY[
            IOS_LIBRARY.index('} else if (listing?.files ?? []).isEmpty'):
        ]
        condition = condition[: condition.index("ContentUnavailableView")]
        self.assertIn("model.hostFiles.isEmpty", condition,
                      "the phone hides the shared store behind an empty workspace")
        self.assertIn("model.hostFilesReadFailed", condition,
                      "a failed store read is drawn as the empty screen")


class ARowOpensTheViewer(unittest.TestCase):
    def test_both_libraries_draw_the_same_pane(self) -> None:
        # One pane, one viewer, both platforms: the tap cannot work on one app and not the other.
        for name, source in (("Mac", MAC_LIBRARY), ("phone", IOS_LIBRARY)):
            self.assertIn("FilesPane(", source, f"{name} Library does not draw the shared rows")

    def test_the_row_has_a_tap_and_the_pane_presents_the_viewer(self) -> None:
        self.assertIn("onTapGesture", FILES_PANE)
        self.assertIn("viewing = file", FILES_PANE)
        self.assertIn(".sheet(item: $viewing)", FILES_PANE)
        self.assertIn("HostFileViewer(file: file)", FILES_PANE)
        # The chrome rule that every sheet carries, applied where the viewer is presented.
        self.assertIn(".duneSheetChrome()", FILES_PANE)
        # A row without a link has no bytes to open, and says so instead of opening nothing.
        tap = FILES_PANE[FILES_PANE.index("onTapGesture"):]
        tap = tap[: tap.index("}")]
        self.assertIn("file.url != nil", tap)

    def test_download_survives_on_the_row_and_in_the_viewer(self) -> None:
        self.assertIn('Button("Download") { openURL(url) }', FILES_PANE)
        self.assertIn('Button("Download") { openURL(url) }', VIEWER)
        self.assertIn('DuneButton("Download"', VIEWER)


class TheViewerDrawsWhatItCan(unittest.TestCase):
    def test_images_markdown_text_and_pdfs_have_a_branch_each(self) -> None:
        self.assertIn("case .pdf:", VIEWER)
        self.assertIn("PDFDocument(data: data)", VIEWER)
        self.assertIn("case .image:", VIEWER)
        self.assertIn("Self.image(from: data)", VIEWER)
        # Markdown is formatted by the shared renderer; other text stays source.
        self.assertIn("case .markdown:", VIEWER)
        self.assertIn("HostMarkdownView(text: text)", VIEWER)
        self.assertIn("case .text:", VIEWER)
        self.assertIn(".font(.system(size: 13, design: .monospaced))", VIEWER)
        self.assertIn("textSelection(.enabled)", VIEWER)

    def test_the_markdown_preview_is_the_transcript_subset_and_has_safe_links(self) -> None:
        for block in ("case .paragraph", "case .heading", "case .bullet, .numbered",
                      "case .quote", "case .code(", "case .table(", "case .rule"):
            self.assertIn(block, HOST_MARKDOWN, f"the Markdown preview lost {block}")
        # Selection is kept, except on the Mac where a live link would swallow the click.
        self.assertIn("textSelection(.enabled)", HOST_MARKDOWN)
        self.assertIn("carriesLink", HOST_MARKDOWN)
        # A file cannot hand the system a `javascript:` or `file:` handler.
        self.assertIn('scheme == "http" || scheme == "https" || scheme == "mailto"', HOST_MARKDOWN)
        self.assertIn("return .discarded", HOST_MARKDOWN)

    def test_the_kind_comes_from_the_name_then_the_hosts_type(self) -> None:
        self.assertIn("public enum HostFilePreview", HOST_FILES)
        self.assertIn('case "pdf":', HOST_FILES)
        self.assertIn('case "md", "markdown":', HOST_FILES)
        self.assertIn('"json", "csv", "tsv"', HOST_FILES)
        self.assertIn("contentType", HOST_FILES)

    def test_a_kind_with_no_preview_says_so_and_keeps_download(self) -> None:
        branch = VIEWER[VIEWER.index("private func noPreview("):]
        branch = branch[: branch.index("\n    }")]
        self.assertIn("Text(file.name)", branch, "the no-preview card does not name the file")
        self.assertIn("Text(file.sizeText)", branch, "the no-preview card does not give the size")
        self.assertIn("There is no preview for this kind of file.", VIEWER)
        self.assertIn("Download", branch, "the no-preview card hides the way to keep the file")

    def test_nothing_is_fetched_for_a_kind_it_cannot_draw(self) -> None:
        load = VIEWER[VIEWER.index("private func load() async {"):]
        load = load[: load.index("\n    }")]
        self.assertIn("file.preview != .other", load)
        self.assertIn("Self.previewLimit", load)

    def test_a_failed_fetch_is_one_line_and_no_rows(self) -> None:
        failed = VIEWER.index("} else if let failure {")
        ready = VIEWER.index("} else if let bytes {")
        branch = VIEWER[failed:ready]
        self.assertIn("Text(failure)", branch)
        self.assertNotIn("ForEach", branch, "a failed fetch still draws rows")
        self.assertIn('"The host did not send this file."', VIEWER)


class TheStoreRowStillSaysWhatItHolds(unittest.TestCase):
    def test_a_row_with_no_link_is_unchanged(self) -> None:
        self.assertIn('Text("The host answered no link")', FILES_PANE)
        self.assertIn("if readFailed {", FILES_PANE)
        self.assertIn('Text("The host did not answer the file list.")', FILES_PANE)


class TheMacReadsASharedFileInItsPane(unittest.TestCase):
    """The owner, with a screenshot of his Library: "files now do open in library, but they open on
    a new window instead of the right side space which says pick a document." So on the Mac one
    selection spans both halves: a shared row's tap chooses in the sheet, and the right-hand pane
    draws the file there. The phone keeps the sheet it always had.
    """

    def test_one_selection_spans_both_halves(self) -> None:
        self.assertIn("case workspace(WorkspaceFile.ID)", MAC_LIBRARY)
        self.assertIn("case shared(HostFile.ID)", MAC_LIBRARY)
        self.assertIn("selectedShared", MAC_LIBRARY)
        # The shared rows wear the sheet's one highlight rather than a list highlight of their own.
        self.assertIn("selectedID: sharedSelectionID", MAC_LIBRARY)

    def test_a_single_tap_chooses_the_pane_not_a_window(self) -> None:
        call = MAC_LIBRARY[MAC_LIBRARY.index("FilesPane("):]
        call = call[: call.index("reload:")]
        self.assertIn("onOpen: { file in selection = .shared(file.id) }", call)

    def test_the_right_pane_draws_a_shared_document(self) -> None:
        self.assertIn("else if let file = selectedShared", MAC_LIBRARY)
        self.assertIn("MacSharedDocumentView(file: file", MAC_LIBRARY)
        self.assertIn('Text("Pick a document")', MAC_LIBRARY, "the empty state was lost")
        pane = MAC_LIBRARY[MAC_LIBRARY.index("struct MacSharedDocumentView"):]
        # The same renderers the app already uses for a host file, inside the pane.
        for branch in ("case .pdf:", "PDFDocument(data: data)",
                       "case .image:", "NSImage(data: data)",
                       "case .markdown:", "HostMarkdownView(text: text)",
                       "case .text:", "String(data: data, encoding: .utf8)"):
            self.assertIn(branch, pane)
        # The file's name is the pane's title, and its verbs are reachable there.
        self.assertIn(".task(id: file.id)", pane)
        for verb in ('Button("Copy link")', 'Button("Download")', 'Button("Delete")'):
            self.assertIn(verb, pane)
        self.assertIn('confirmationDialog("Delete this file?"', pane)

    def test_a_double_click_hands_off_to_the_files_own_app(self) -> None:
        self.assertIn("TapGesture(count: 2)", MAC_LIBRARY)
        self.assertIn("onOpenExternally: { openShared($0) }", MAC_LIBRARY)
        self.assertIn("NSWorkspace.shared.open(url)", MAC_LIBRARY)
        self.assertIn("FileHandoff.open", MAC_LIBRARY)

    def test_the_phone_passes_no_host_opener(self) -> None:
        # Nil means the rows behave exactly as they did: the sheet over the list, and no double
        # click to hand a file to a Mac app.
        self.assertNotIn("onOpen:", IOS_LIBRARY)
        self.assertNotIn("onOpenExternally:", IOS_LIBRARY)
        self.assertNotIn("selectedID:", IOS_LIBRARY)


class AHostRowPresentsNoViewerOfItsOwn(unittest.TestCase):
    def test_the_tap_hands_over_when_the_host_supplies_onOpen(self) -> None:
        tap = FILES_PANE[FILES_PANE.index(".onTapGesture"):FILES_PANE.index(".simultaneousGesture")]
        self.assertIn("if let onOpen { onOpen(file) } else { viewing = file }", tap,
                      "FilesPane opens its own window even when the host has a pane")
        # Without a host pane the old path is still there for the phone.
        self.assertIn(".sheet(item: $viewing)", FILES_PANE)
        self.assertIn("HostFileViewer(file: file)", FILES_PANE)

    def test_the_row_keeps_its_chevron_for_a_host_pane(self) -> None:
        self.assertIn("if file.url != nil || onOpen != nil {", FILES_PANE)


if __name__ == "__main__":
    unittest.main()
