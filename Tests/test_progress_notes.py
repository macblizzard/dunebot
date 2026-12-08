"""Progress text should help the owner, not crowd out the answer.

The owner's screenshot: a bot explaining that "a message ends my turn", then stopping between
stages and never finishing. Under ACP that belief is false — text emitted during a turn streams
into the same assistant message and only `stopReason` ends the turn — so the rule is taught in
three places, and the host also refuses to be fooled:

* the fleet rules (`prompt::fleet::REPORTING_RULE`, one block every bot gets) keep updates sparse;
* `progress-notes` ships as a bundled skill, installed by the one install path every skill uses;
* `prompt::TURN_RULE` is prepended to **every** turn, so a custom soul cannot remove it;
* `auto_continue.rs` continues a turn that ends on a promise, capped and audited.

This file pins the words and the wiring; the behaviour of the guard itself has Rust unit tests in
`duned/src/auto_continue.rs` (`cargo test` in `duned/`).
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
DUNED = ROOT / "duned"
ASSETS = DUNED / "assets"
SKILL = (ASSETS / "agent-skills" / "progress-notes" / "SKILL.md").read_text(encoding="utf-8")
SKILLS_RS = (DUNED / "src" / "skills.rs").read_text(encoding="utf-8")
INSTRUCTIONS = (DUNED / "src" / "instructions.rs").read_text(encoding="utf-8")
FLEET = (DUNED / "src" / "prompt" / "fleet.rs").read_text(encoding="utf-8")
PROMPT = (DUNED / "src" / "prompt" / "mod.rs").read_text(encoding="utf-8")


def const_text(source: str, name: str) -> str:
    """One `pub const NAME: &str = r#"…"#;` value, by name."""
    found = re.search(name + r': &str = r#"(.*?)"#;', source, re.S)
    assert found, f"{name} is not a constant in the prompt"
    return found.group(1)


REPORTING_RULE = const_text(FLEET, "REPORTING_RULE")
HARNESS = (DUNED / "src" / "harness" / "mod.rs").read_text(encoding="utf-8")
TURN = (DUNED / "src" / "harness_turn.rs").read_text(encoding="utf-8")
AUTO = (DUNED / "src" / "auto_continue.rs").read_text(encoding="utf-8")
AUDIT = (DUNED / "src" / "audit.rs").read_text(encoding="utf-8")
BINDING = (DUNED / "src" / "harness" / "binding.rs").read_text(encoding="utf-8")
ADMIN = (DUNED / "src" / "bot_admin.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def bullet_about_progress() -> str:
    """The one fleet bullet about concise progress updates."""
    assert "keep progress useful" in REPORTING_RULE.lower(), REPORTING_RULE
    return REPORTING_RULE


class TheFleetRulesTeachIt(unittest.TestCase):
    def test_it_avoids_routine_narration_and_keeps_meaningful_updates(self) -> None:
        bullet = bullet_about_progress().lower()
        for moment in ("quick requests", "long or multi-step work", "meaningful finding", "blocker"):
            self.assertIn(moment, bullet, f"the rule does not name the moment: {moment}")
        self.assertIn("play-by-play", bullet)

    def test_it_is_a_rule_not_a_paragraph(self) -> None:
        # This block rides every turn; a long bullet is a section, not an instruction.
        self.assertLess(len(bullet_about_progress()), 340)

    def test_no_compiled_default_soul_can_repeat_the_fleet_block(self) -> None:
        # One source: the fleet rules are host text, and a new bot seeds no soul at all. A compiled
        # starter here would be the drift the owner asked to remove.
        self.assertFalse((ASSETS / "default-soul.md").exists())


class TheSkillShipsLikeEveryOtherOne(unittest.TestCase):
    def test_the_directory_and_frontmatter_are_loadable(self) -> None:
        path = ASSETS / "agent-skills" / "progress-notes" / "SKILL.md"
        self.assertTrue(path.is_file())
        self.assertTrue(SKILL.startswith("---\n"))
        self.assertIn("name: progress-notes", SKILL)
        marker = [line for line in SKILLS_RS.splitlines() if "MANAGED_MARKER: &str" in line][0]
        self.assertIn(marker.split('"')[1], SKILL, "an unmarked skill is frozen as foreign")

    def test_it_is_embedded_and_installed_by_the_one_path(self) -> None:
        # `BUNDLED_SKILLS` is what `install_into` walks; membership is the install.
        self.assertIn('name: "progress-notes"', SKILLS_RS)
        self.assertIn('../assets/agent-skills/progress-notes/SKILL.md', SKILLS_RS)
        self.assertIn("BUNDLED_SKILLS", (DUNED / "src" / "skills.rs").read_text(encoding="utf-8"))

    def test_it_needs_no_cli_so_every_host_gets_it(self) -> None:
        # `needs_cli` is `template.contains("@@CLI@@")`; a text-only skill must not be held back
        # on a host that cannot write the scripts.
        self.assertNotIn("@@CLI@@", SKILL)
        self.assertNotIn("@@BIN@@", SKILL)

    def test_it_shows_useful_updates_and_discourages_routine_narration(self) -> None:
        self.assertIn("A useful progress line", SKILL)
        self.assertIn("The anti-pattern", SKILL)
        self.assertIn("Do not narrate routine tool calls", SKILL)
        self.assertIn("without a progress preamble", SKILL)

    def test_it_says_a_question_does_end_the_turn(self) -> None:
        self.assertIn("question only the owner can answer", SKILL)
        self.assertIn("does end the turn", SKILL)


class TheRuleSurvivesACustomSoul(unittest.TestCase):
    """The soul is the owner's text. The harness prompt is the host's, and it rides every turn."""

    def test_the_host_rule_is_compiled_in_and_always_pushed(self) -> None:
        # The fleet block is host text too: the same words for every bot, with the reply shape.
        self.assertIn("pub const FLEET_RULES: &[&str]", FLEET)
        self.assertIn("for rule in fleet::FLEET_RULES", PROMPT)
        self.assertIn("pub const TURN_RULE: &str", PROMPT)
        self.assertIn("out.push_str(TURN_RULE);", PROMPT)
        self.assertIn("Separate paragraphs with a blank line", PROMPT)
        self.assertIn("For a simple question or confirmation, use one or two sentences", PROMPT)
        self.assertIn("up to three short bullets", PROMPT)
        self.assertIn("generic closing offers", PROMPT)
        self.assertIn("Include the facts or caveats needed to act safely", PROMPT)
        # Not behind `if names.is_empty()`: the old early return is what would have skipped it.
        body = INSTRUCTIONS.split("pub fn context_block(", 1)[1]
        head = body.split("let mut omitted", 1)[0]
        self.assertNotIn("return String::new()", head)
        self.assertIn("## Fleet rules", PROMPT)

    def test_the_rule_is_not_read_from_the_soul_file(self) -> None:
        # A string the host injects cannot be edited by writing a soul; the constant is the source.
        self.assertNotIn("soul.md", AUTO)
        self.assertIn("TURN_RULE", PROMPT)

    def test_the_instructions_block_reaches_every_session_once(self) -> None:
        # The host block travels to a new session as `context` and to a later turn as `instructions`,
        # but only when that session does not already hold it (`prompt_delivery`): a copy per turn is
        # history the provider re-reads, and it kept the prompt cache cold.
        self.assertIn("let documents = crate::instructions::context_block(", TURN)
        self.assertIn("instructions: documents.clone()", TURN)
        self.assertIn("crate::prompt_delivery::stale(&bot.harness_home, id, &ctx.instructions)",
                      HARNESS)
        self.assertIn("crate::prompt_delivery::record(", HARNESS)
        self.assertIn("prompt_text.push_str(standing.trim());", HARNESS)


class TheHostDoesNotTakeAPromiseForWork(unittest.TestCase):
    def test_the_guard_exists_and_is_called(self) -> None:
        self.assertIn("pub fn should_continue(", AUTO)
        self.assertIn("crate::auto_continue::should_continue(", TURN)
        self.assertIn("crate::auto_continue::CONTINUE_PROMPT", TURN)

    def test_the_continuation_is_the_same_turn(self) -> None:
        # One turn id, one assistant row: the loop reuses the emitter and totals, it does not
        # `drive_turn` a second turn.
        self.assertIn("let outcome = loop {", TURN)
        self.assertIn("total_updates += joined.updates;", TURN)
        self.assertIn('"updates": total_updates', TURN)

    def test_it_is_audited(self) -> None:
        self.assertIn('"turn_auto_continued"', AUDIT)
        self.assertIn('"turn_auto_continued"', TURN)
        self.assertIn('reason: Some("promise_in_final_text")', TURN)

    def test_the_cap_and_the_switch_exist(self) -> None:
        self.assertIn('"DUNE_AUTO_CONTINUE_MAX"', AUTO)
        self.assertIn("pub const DEFAULT_MAX: u32 = 2", AUTO)
        self.assertIn("pub auto_continue: Option<bool>", BINDING)
        self.assertIn("bound.binding.auto_continue != Some(false)", TURN)
        # And the owner can set it on the route every other field of a bot changes on.
        self.assertIn("pub auto_continue: Option<Option<bool>>", ADMIN)
        self.assertIn("current.auto_continue = *next;", ADMIN)

    def test_never_on_a_question_error_cancel_or_finished_report(self) -> None:
        # The arms, stated once in the guard, so the tests below and the router cannot drift.
        for token in (
            'if stop_reason != "end_turn"',
            "cancelled",
            "permission_requests > 0",
            "continuations_used >= cap",
            "ends_with('?')",
            "let me know",
        ):
            self.assertIn(token, AUTO)
        self.assertIn("const CLOSED:", AUTO)


class TheDocsSayIt(unittest.TestCase):
    def test_the_boundary_is_the_stop_reason(self) -> None:
        self.assertIn("The turn boundary is `stopReason`, not a message", DOCS)

    def test_it_says_interim_text_is_the_reply(self) -> None:
        self.assertIn("streams into the *same* assistant message", DOCS)

    def test_it_names_the_guard_the_cap_and_the_switch(self) -> None:
        self.assertIn("turn_auto_continued", DOCS)
        self.assertIn("DUNE_AUTO_CONTINUE_MAX", DOCS)
        self.assertIn('"auto_continue": false', DOCS)

    def test_the_documented_continuation_prompt_is_the_one_sent(self) -> None:
        prompt = AUTO.split('pub const CONTINUE_PROMPT: &str =', 1)[1].split(";", 1)[0]
        prompt = " ".join(part.strip().strip('"') for part in prompt.splitlines() if part.strip())
        prompt = " ".join(fragment.strip() for fragment in prompt.split() if fragment.strip())
        self.assertIn(prompt.strip(), DOCS, "the doc quotes a prompt the host does not send")


if __name__ == "__main__":
    unittest.main()
