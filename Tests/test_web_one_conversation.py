"""The web app and the native apps share one conversation — this is the guard over that.

Phase 0 of `docs/WEB_PARITY.md` (done) made the browser read and write the **harness transcript**:
`harness_messages`, the rows `GET /v1/bots/{bot}/messages` serves the Mac and iOS apps and the rows a
turn writes. It also retired `duned/src/web/store.rs` as a message store: what is left there is the
attachment shelf, the mark a browser-sent message leaves beside its row, and a reader for the log the
browser used to keep.

Three things can drift back quietly, and the owner sees every one of them as the same bug — the same
bot showing two different chats depending on where you look:

* **the page** rendering a private log again (`transcript.page`, a read of `web/conversations/…`);
* **a second message writer** growing in `web/store.rs` beside the one-time import;
* **a document** going back to describing the gap as open, which is how a closed bug gets re-opened
  as a task.

So this file reads the sources and the two documents, and pins the reader, the writer, the absence of
a second store, and the sentences a reader would trust. It deliberately does not run anything: the
Rust tests around it assert behaviour
(`the_conversation_page_draws_the_rows_the_app_route_serves`,
`a_legacy_log_is_imported_once_and_then_shown_on_both_screens`, `no_message_writer_lives_here`); this
one asserts that the code still *has the shape* those tests describe.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
MOD_RS = WEB / "mod.rs"
STORE_RS = WEB / "store.rs"
TURN_RS = WEB / "turn.rs"
MIGRATE_RS = WEB / "migrate.rs"
DOC = ROOT / "docs" / "WEB-APP.md"
PARITY = ROOT / "docs" / "WEB_PARITY.md"

# The sentence a reader is asked to believe, and the code that has to keep it true.
ONE_STORE_SENTENCE = "**One conversation.** The page draws the transcript the apps draw."
NO_MESSAGES_SENTENCE = "`duned/src/web/store.rs` therefore keeps **no messages at all**."
IMPORT_ONCE_SENTENCE = "is **imported once**, the first time that"
READER_SENTENCE = "`GET /v1/bots/{bot}/messages` calls (`Store::harness_page`)"
PHASE_ZERO_HEADING = "### Phase 0 — one conversation (correctness, ships first) — **done**"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def function_body(source: str, signature: str) -> str:
    """The text of one Rust function, from its signature to the closing brace at column 0.

    A cheap brace-free extraction is enough here: these handlers are top-level items, and the test is
    asking "which reader does this function name", not parsing Rust.
    """
    start = source.find(signature)
    assert start >= 0, f"no `{signature}` in the source any more"
    end = source.find("\n}\n", start)
    assert end > start, f"`{signature}` has no end"
    return source[start:end]


def production_source(source: str) -> str:
    """The file without its `#[cfg(test)]` module.

    `web/store.rs` carries a Rust guard (`no_message_writer_lives_here`) whose own text names the
    things it forbids — `fn append(`, `INSERT INTO` — so a scan over the whole file would match its own
    assertion. The module under review is the one that runs in production; the test that guards it is
    checked by the Rust suite.
    """
    cut = source.find("#[cfg(test)]")
    return source if cut < 0 else source[:cut]


class ThePageReadsTheHarnessTranscript(unittest.TestCase):
    """The conversation page names the reader `GET /v1/bots/{bot}/messages` names, and no other."""

    def setUp(self) -> None:
        self.source = read(MOD_RS)
        self.conversation = function_body(self.source, "async fn conversation(")

    def test_the_page_pages_the_one_reader_the_apps_use(self):
        self.assertIn(
            "harness_page(",
            self.conversation,
            "the conversation page no longer calls Store::harness_page — the reader the app route "
            "serves. A page with its own reader is a second conversation.",
        )

    def test_the_page_keeps_no_transcript_of_its_own(self):
        for stale in ("transcript.page(", "web.transcript", "Transcript::in_home"):
            self.assertNotIn(
                stale,
                self.source,
                f"duned/src/web/mod.rs still names `{stale}`: the browser's own log is back",
            )

    def test_paging_uses_the_transcripts_own_id(self):
        # `?before=<id>` is the same cursor `GET /v1/bots/{bot}/messages` returns; a `u64` sequence
        # number would be the retired file's.
        self.assertIn("before: Option<i64>", self.source, "the page's cursor is not a transcript id")

    def test_the_first_render_imports_the_old_log(self):
        self.assertIn(
            "import_once(&web.app.store",
            self.conversation,
            "the conversation page no longer imports the browser's old log on first use — history "
            "would vanish for every owner who upgraded",
        )


class TheStoreKeepsNoMessages(unittest.TestCase):
    """`web/store.rs` reads a legacy log and never writes a message. A second writer is the bug."""

    def setUp(self) -> None:
        self.source = production_source(read(STORE_RS))

    def test_no_message_writing_function(self):
        for forbidden in ("fn append(", "INSERT INTO", "UPDATE harness", "pub struct Transcript"):
            self.assertNotIn(
                forbidden,
                self.source,
                f"duned/src/web/store.rs contains `{forbidden}` — a second message store is exactly "
                "what Phase 0 removed",
            )

    def test_the_legacy_reader_and_the_rename_are_kept(self):
        self.assertIn("pub struct Legacy", self.source, "the upgrade path's reader is gone")
        self.assertIn("imported_path", self.source, "the `.imported` name is where a moved log goes")
        self.assertIn("pub fn forget", self.source, "a deleted bot's shelf must still be removable")

    def test_the_attachment_labels_are_still_browser_side(self):
        # The one thing about an attachment the transcript has no column for: a browser-local mark.
        self.assertIn("fn mark(", self.source, "the attachment label manifest is gone")
        self.assertIn("fn labels(", self.source, "the page can no longer read those labels back")


class TheTurnWritesTheSharedRows(unittest.TestCase):
    """What a browser sends is a row the apps can page: same writer, same conversation."""

    def setUp(self) -> None:
        self.source = read(TURN_RS)

    def test_the_send_writes_the_owner_and_answer_rows(self):
        self.assertIn(
            "append_harness_message_to(",
            self.source,
            "web/turn.rs does not write the user/assistant rows into the harness transcript",
        )
        self.assertIn(
            "finish_harness_message(",
            self.source,
            "web/turn.rs never finishes the answer's row — the answer would never reach the apps",
        )

    def test_no_private_transcript(self):
        self.assertNotIn("super::store::Transcript", self.source)
        self.assertNotIn("Transcript::in_home", self.source)

    def test_usage_is_recorded_against_the_conversation(self):
        # One ledger: the page's counter and an app's counter must read the same row.
        self.assertIn("record_turn_usage(", self.source)
        self.assertNotIn(
            'format!("web-{bot}")',
            self.source,
            "the web invents a conversation id again — usage would sit in a second ledger",
        )


class TheImportIsOnceOnly(unittest.TestCase):
    """The rename is the marker, and it happens before the first row is written."""

    def setUp(self) -> None:
        self.source = read(MIGRATE_RS)

    def test_the_file_is_renamed_before_it_is_imported(self):
        rename = self.source.find("std::fs::rename(")
        write = self.source.find("append_harness_message_to(")
        self.assertGreater(rename, 0, "the import never renames the old log")
        self.assertGreater(write, 0, "the import never writes a row")
        self.assertLess(
            rename,
            write,
            "the rename must come first: importing before the marker duplicates a conversation when "
            "the rename later fails",
        )

    def test_a_stalled_rename_writes_nothing(self):
        self.assertIn("Import::Stalled", self.source)
        stalled = function_body(self.source, "pub fn import_once(")
        self.assertIn("return Import::Stalled", stalled, "a failed rename must stop the import")


class TheDocumentsSayOneConversation(unittest.TestCase):
    """The document is the contract a person reads; a stale sentence is a plan for closed work."""

    def setUp(self) -> None:
        self.doc = read(DOC)
        self.parity = read(PARITY)

    def test_the_one_store_sentences_are_there(self):
        for sentence in (ONE_STORE_SENTENCE, NO_MESSAGES_SENTENCE, IMPORT_ONCE_SENTENCE):
            self.assertIn(sentence, self.doc, f"docs/WEB-APP.md lost its pinned sentence: {sentence}")

    def test_the_route_the_page_uses_is_named(self):
        self.assertIn(
            READER_SENTENCE,
            self.doc,
            "docs/WEB-APP.md no longer says which reader the page uses",
        )
        self.assertIn("/v1/bots/{bot}/messages", self.doc, "the app route is not named at all")

    def test_the_old_gap_is_not_described_as_open(self):
        for stale in (
            "keeps a third transcript",
            "The conversation is stored at `$DUNE_HOME/web/conversations/",
            "so it owns its own transcript",
            "its transcript is its own `.jsonl`",
        ):
            self.assertNotIn(stale, self.doc, f"docs/WEB-APP.md still claims: {stale}")

    def test_the_parity_plan_marks_phase_zero_done(self):
        self.assertIn(PHASE_ZERO_HEADING, self.parity, "Phase 0 is not marked done")
        self.assertNotIn(
            "documents this as a known gap",
            self.parity,
            "the paragraph that called one conversation a known gap is still there",
        )

    def test_the_parity_plan_names_the_reader_and_the_writer(self):
        self.assertIn("Store::harness_page", self.parity, "the plan does not name the reader")
        self.assertIn(
            "append_harness_message_to",
            self.parity,
            "the plan does not name the writer — the one thing that makes the history shared",
        )
        self.assertIsNotNone(
            re.search(r"`web/conversations/<bot>\.jsonl`", self.parity),
            "the plan no longer says what happened to the browser's old log",
        )


if __name__ == "__main__":
    unittest.main()
