"""A binding's model belongs to the driver beside it, and a foreign one is dropped, not carried.

The owner's report: `GET /v1/bots` answered `cody | harness omp | model
opencode-go/deepseek-v4.1-flash` and `jason | harness dsh | model opencode-go/deepseek-v4.1-flash`,
while `dsh` really runs the model its own ACP profile pins. The binding kept whatever `model` it had
when the harness changed, and every reader of `binding.json` — the composer's pill, a script, the
hardware sheet — repeated the wrong provider.

The behaviour lives in `duned/src/model_catalogue.rs` (`tenancy`), `duned/src/bot_admin.rs` (`edit`,
`repair_foreign_models`) and `duned/src/bots_index.rs` (`row`), and the Rust cases prove it:

* `changing_the_harness_drops_a_model_the_new_driver_does_not_offer`
* `changing_the_harness_keeps_a_model_the_new_driver_offers`
* `create_refuses_a_model_another_driver_owns`
* `the_boot_repair_clears_a_foreign_model_once_and_is_idempotent`
* `a_row_reports_null_and_a_note_for_a_model_from_another_driver`
* `tenancy_names_the_driver_a_model_belongs_to`

Swift does not build on this host, so what this file guards is the *ordering* that makes those
cases true and that a refactor can silently lose: the model is judged against the driver the bot
will run **after** the edit, and the judge runs **before** the binding is written. A version that
cleared the model after `binding::write` would pass a render test and still leave the file wrong
for one turn.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
ADMIN = (ROOT / "duned" / "src" / "bot_admin.rs").read_text(encoding="utf-8")
CATALOGUE = (ROOT / "duned" / "src" / "model_catalogue.rs").read_text(encoding="utf-8")
INDEX = (ROOT / "duned" / "src" / "bots_index.rs").read_text(encoding="utf-8")
INSTRUCTIONS = (ROOT / "duned" / "src" / "instructions.rs").read_text(encoding="utf-8")
MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
AUDIT = (ROOT / "duned" / "src" / "audit.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def flat(source: str) -> str:
    """Source with runs of whitespace collapsed, so a guard is about code rather than formatting."""
    return re.sub(r"\s+", " ", source)


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (so a removal fails its own check)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheEditJudgesTheModelAgainstTheNewDriver(unittest.TestCase):
    def test_edit_clears_a_carried_model_before_it_writes_the_binding(self):
        body = block(ADMIN, "pub fn edit(", "binding::write(home, bot, &current)")
        self.assertTrue(body, "edit is gone")
        # The judge is asked about the driver the bot will run *after* the edit, with the carried id.
        judge = flat(body)
        self.assertIn(
            'crate::model_catalogue::tenancy(home, &current.harness, &carried)', judge,
            "edit must judge the carried model against the new harness",
        )
        self.assertIn("current.model = None", judge, "a foreign model is cleared, not replaced")
        self.assertIn("driver_changed && changes.model.is_none()", judge,
                      "an explicitly named model was already validated; only a carried one is judged")
        # The note the app shows is set where the clear happens, so the two cannot disagree.
        self.assertIn("FOREIGN_MODEL_CLEARED", judge, "the answer says why the model went")

    def test_the_cleared_note_reaches_the_answer(self):
        body = block(ADMIN, "pub fn edit(", "\n/// Delete one harness bot")
        self.assertIn('answer["model_note"] = json!(note)', flat(body),
                      "edit's answer carries the sentence the app shows")

    def test_the_previous_drivers_config_loses_its_model(self):
        body = flat(block(ADMIN, "pub fn edit(", "\n/// Delete one harness bot"))
        self.assertIn("clear_model_for(previous)", body,
                      "a switch back must not read the old driver's config as a pin")


class TheJudgeHasThreeAnswers(unittest.TestCase):
    def test_tenancy_exists_and_is_what_check_model_uses(self):
        self.assertIn("pub enum Tenancy", CATALOGUE)
        for variant in ("Offered", "Unknown", "Foreign"):
            self.assertIn(variant, block(CATALOGUE, "pub enum Tenancy", "}"), variant)
        # `check_model` is the one write rule, and it now decides through the judge rather than by
        # accepting everything a non-authoritative catalogue is attached to.
        body = flat(block(CATALOGUE, "pub fn check_model(", "let configured"))
        self.assertIn("tenancy_of(dune_home, driver, &catalogue, model)", body)
        self.assertIn("Tenancy::Foreign => {}", body)


class TheReadNeverReportsAForeignModel(unittest.TestCase):
    def test_the_roster_row_reports_null_and_a_note(self):
        body = block(INDEX, "pub(crate) fn row(", "let last = store.harness_preview")
        judge = flat(body)
        self.assertIn("crate::model_catalogue::reported_model(", judge)
        self.assertIn("FOREIGN_MODEL_NOTE", judge, "the row carries the sentence")
        self.assertIn('"model_note": model_note', flat(INDEX))
        self.assertIn(
            "carried {stored} from another driver; showing the driver default",
            flat(INDEX),
            "the daemon logs the stale id once, in the words the report asked for",
        )


class TheRepairIsOnceAndAudited(unittest.TestCase):
    def test_the_boot_pass_exists_and_is_what_main_calls(self):
        self.assertIn("pub fn repair_foreign_models(", ADMIN)
        self.assertIn("repair_foreign_models(&repair_home, &repair_audit)", flat(MAIN))
        # After the warm, so the catalogues the repair judges by are already on disk.
        main = flat(MAIN)
        self.assertLess(
            main.index("crate::model_catalogue::warm(&warm_home)"),
            main.index("repair_foreign_models(&repair_home, &repair_audit)"),
            "the repair must run after the catalogues are warm",
        )

    def test_the_repair_clears_and_never_guesses(self):
        body = flat(block(ADMIN, "pub fn repair_foreign_models(", "\n// ---- the routes"))
        self.assertIn("stored.model = None", body, "cleared, not replaced")
        self.assertNotIn("default_model", body, "the repair must not pick a model for the owner")
        self.assertIn('"bots.model_cleared"', body)
        self.assertIn('"bots.model_cleared"', AUDIT, "the event is in the closed set")

    def test_the_docs_say_which_way_the_rule_runs(self):
        self.assertIn("**`model` belongs to the driver beside it.**", DOCS)
        self.assertIn("cleared, not carried", flat(DOCS))


class EveryWriterIsJudged(unittest.TestCase):
    """`bot_admin::edit` is not the only writer: a persona save rewrites the whole binding, so it
    must not carry a foreign id back over a repair that has already cleared it."""

    def test_the_persona_save_does_not_carry_a_foreign_model_back(self):
        body = block(
            INSTRUCTIONS,
            "pub async fn put_persona(",
            "binding::write(&st.home, &bot, &current)",
        )
        judge = flat(body)
        self.assertIn(
            "crate::model_catalogue::tenancy(&st.home, &current.harness, model).foreign()", judge
        )
        self.assertIn("current.model = None", judge, "cleared, never carried")


if __name__ == "__main__":
    unittest.main()
