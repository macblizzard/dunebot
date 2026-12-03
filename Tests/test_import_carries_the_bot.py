"""An imported bot must arrive with its words, its schedules and its group.

The owner's report, from a live direct host: "import worked and got the bots installed, but it
didn't import any soul or memory or routines nothing, just the bot name."

The files were written and the roster listed the bot. What was missing was everything this host
actually *reads*: `bots/<bot>/harness/instructions/{soul,memory,user}.md` behind the Soul and
Memory panes and the turn's own context, `routines.json` behind the routines page, and the
categories file. `duned/src/backup.rs`'s own tests read all of them back after a real import; this
pins the shape of the writes, so a later refactor cannot quietly drop one of them again.

It also pins the export side: both `"categories": []` placeholders were literal, so a backup of
this host carried no grouping at all — and no import could have brought back what was never
written.
"""

from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BACKUP = (ROOT / "duned" / "src" / "backup.rs").read_text(encoding="utf-8")
INSTRUCTIONS = (ROOT / "duned" / "src" / "instructions.rs").read_text(encoding="utf-8")

IMPORT_BODY = BACKUP[BACKUP.index("pub(crate) async fn import_backup("):]


def test_the_import_writes_the_three_documents_the_panes_read() -> None:
    # The Memory pane reads `soul`, `memory` and `user` (`AppModel.memoryLabel`); a soul-only seed
    # left "What it knows about you" blank while `memories/USER.md` had the text.
    for name in ('pub const SOUL: &str = "soul"',
                 'pub const MEMORY: &str = "memory"',
                 'pub const USER: &str = "user"'):
        assert name in INSTRUCTIONS, f"the pane's document name is not defined: {name}"
    for document in ("crate::instructions::SOUL", "crate::instructions::MEMORY",
                     "crate::instructions::USER"):
        assert document in BACKUP, f"the import carries no `{document}` document"
    assert "harness/instructions/{name}.md" in IMPORT_BODY, (
        "the import no longer names the file the panes and the turn's context read"
    )
    assert "crate::instructions::seed_document(&st.home, &target, name, text)" in IMPORT_BODY, (
        "the import writes instruction files itself instead of the route's own writer"
    )


def test_a_document_the_route_would_refuse_is_reported_not_dropped() -> None:
    # An oversized document must be named in the preview, and the preview must be what the run does:
    # both read `seed_plan`, and the run writes through `seed_document`, which reads it too.
    assert "crate::instructions::seed_plan(" in IMPORT_BODY
    assert "crate::instructions::Seed::Refused(why)" in IMPORT_BODY
    assert '"documents_refused": documents_refused' in BACKUP


def test_a_direct_host_schedules_its_own_routines() -> None:
    # A direct host's scheduler is `routines_host` (a `routines.json` of `Routine` records), not the
    # engine's `cron.manage`. Writing routines only for engine hosts is why a live import landed the
    # bots and none of their schedules.
    assert "crate::routines_host::add(st, draft)" in IMPORT_BODY, (
        "the import does not create a routine through the routines page's own validation"
    )
    assert "plan_host_routines(st, &target, routines)" in IMPORT_BODY, (
        "the preview and the run do not share one routine plan"
    )
    assert "pub(crate) fn add(st: &AppState, draft: RoutineDraft)" in (
        ROOT / "duned" / "src" / "routines_host.rs"
    ).read_text(encoding="utf-8"), "the routines handler no longer shares its create with the import"
    assert "carries no prompt" in BACKUP, (
        "a routine with nothing to run is dropped without a word"
    )
    assert BACKUP.count("restart_required = true") == 1, (
        "restart_required is set on more than one path; this host's scheduler needs no restart"
    )


def test_categories_are_created_and_assigned_on_import() -> None:
    assert "Grouping::plan(" in IMPORT_BODY, "the import has no category plan to preview"
    assert "crate::categories::assign(&st.home, &target, Some(first.as_str()))" in IMPORT_BODY, (
        "an imported bot is never put in its group"
    )
    assert '"categories_added": categories_added' in BACKUP
    # A bot's category may be an id from the document's own list or a name a hand-written file uses;
    # both resolve to the name this host stores, which is the identity here.
    assert "fn resolve(&self, wanted: &str) -> Option<String>" in BACKUP


def test_the_export_carries_the_grouping_too() -> None:
    assert '"categories": []' not in BACKUP, (
        "the export still hard-codes an empty grouping, so nothing can ever travel"
    )
    assert "categories.category_of(&profile)" in BACKUP, (
        "the export does not put each bot's own group in its entry"
    )
    assert "crate::categories::read(&st.home)" in BACKUP, (
        "the export does not read the host's categories file"
    )
    export_body = BACKUP[BACKUP.index("async fn routines_for("):BACKUP.index("pub async fn export(")]
    assert "routines_host" in export_body, (
        "a direct host's export still asks the engine for schedules it does not own"
    )


def test_the_restore_route_carries_them_too() -> None:
    """`/v1/backup/restore` is where the app posts a `.json`; both routes must agree."""
    restore_body = BACKUP[BACKUP.index("pub async fn restore("):BACKUP.index("POST /v1/backup/import")]
    assert "land_instructions(&st, &profile, bot)" in restore_body, (
        "a restore writes the profile files and leaves the panes empty"
    )
    assert "plan_host_routines(&st, &profile, routines)" in restore_body, (
        "a restore still lands routines only in the engine's store"
    )
    assert "crate::categories::assign(&st.home, &profile" in restore_body, (
        "a restore never puts a bot in its group"
    )
