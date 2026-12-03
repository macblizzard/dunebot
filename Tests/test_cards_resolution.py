"""A card draws only if the route looks in the directory the bot actually wrote to.

The owner, seeing five `::card{…}` markers render "Card not available" on both the desktop and iOS
apps: the files existed, and the bot had followed its skill. The route resolved one base — the
engine's recorded `cwd`, else `profiles/<name>` — and a harness bot on a direct host has neither: it
runs in `bots/<bot>/harness/workspace`, and the session id its transcript carries (`harness-<bot>`)
is a conversation id in duned's own store, not an engine `sessions` row. So the request answered
`no_such_card` before it built a path.

There is no cargo on this box, so this file is the guard for the parts a later tidy-up could quietly
drop — the ordered candidate list, the bot lookup, the host-side log line, and the skill text that
tells a bot where to write. The behaviour itself is pinned by the Rust cases in `duned/src/cards.rs`.
"""
from __future__ import annotations

import unittest
from pathlib import Path
from _daemon import DAEMON

ROOT = Path(__file__).resolve().parents[1]
RUST = (DAEMON / "src" / "cards.rs").read_text(encoding="utf-8")
STORE = (DAEMON / "src" / "store.rs").read_text(encoding="utf-8")
CARDS_SKILL = (DAEMON / "assets/agent-skills/agent-cards/SKILL.md").read_text(encoding="utf-8")
BLOCKS_SKILL = (DAEMON / "assets/agent-skills/agent-blocks/SKILL.md").read_text(encoding="utf-8")


def slice_between(source: str, start: str, end: str) -> str:
    begin = source.index(start)
    return source[begin:source.index(end, begin)]


class TheRouteResolvesWhereBotsWrite(unittest.TestCase):
    def test_the_base_is_a_list_not_one_directory(self) -> None:
        # One base was the bug: a harness bot has no engine row to name one.
        self.assertIn("fn card_bases(&self, st: &AppState) -> Vec<PathBuf>", RUST)
        self.assertNotIn("session.base(&st)", RUST)
        self.assertIn("fn read_first(bases: &[PathBuf], id: &str)", RUST)

    def test_the_workspace_and_the_bot_home_are_candidates(self) -> None:
        bases = slice_between(RUST, "fn card_bases(", "fn profile_dirs(")
        self.assertIn("harness.join(\"workspace\")", bases)
        self.assertIn("bases.push(harness.clone())", bases)
        # The path the older skill taught is last, not gone: cards already written there still draw.
        self.assertIn('st.engine_home.join("profiles").join(bot)', bases)
        self.assertLess(
            bases.index("harness.join(\"workspace\")"),
            bases.index('st.engine_home.join("profiles").join(bot)'),
            "the workspace is looked in before the profile path an older skill taught",
        )

    def test_a_direct_hosts_session_id_names_its_bot(self) -> None:
        # `harness-<bot>` / `conversation-<token>` live in this service's store, so the engine-shaped
        # walk misses them; the owner must be read back or no directory is ever tried.
        self.assertIn("pub fn conversation_bot(&self, id: &str) -> Option<String>", STORE)
        self.assertIn("SELECT bot FROM conversations WHERE id = ?1", STORE)
        find = slice_between(RUST, "fn find_session(", "/// The file, its mtime")
        self.assertIn("st.store\n        .conversation_bot(session)", find)

    def test_every_candidate_is_held_to_the_same_containment_rule(self) -> None:
        read_first = slice_between(RUST, "fn read_first(", "/// One line, host-side")
        self.assertIn("read_card(base, id)", read_first)
        # The guards are in `read_card`, and every candidate goes through it — no second, laxer path.
        self.assertIn("CardError::OutsideBase", RUST)
        self.assertIn("std::fs::canonicalize(&candidate)", RUST)

    def test_a_missing_card_names_the_paths_in_the_log_not_the_body(self) -> None:
        log = slice_between(RUST, "fn log_missing(", "#[cfg(unix)]")
        self.assertIn("eprintln!", log)
        self.assertIn("not found for session", log)
        self.assertIn("log_missing(&q.session, &card_id, &tried)", RUST)
        # The client keeps the contract's one word; a phone cannot act on a host path.
        self.assertNotIn("tried {}", slice_between(RUST, "pub async fn get_card(", "/// The same card"))
        self.assertIn('CardError::Missing.into_fail("no card file and no snapshot for this message")', RUST)


class TheSkillSaysTheSamePlace(unittest.TestCase):
    def test_the_card_skill_names_the_working_directory(self) -> None:
        self.assertIn(
            "cards/<id>.json` in your current working directory, never under a `profiles/` path",
            CARDS_SKILL,
        )

    def test_it_no_longer_tells_a_bot_to_write_a_second_copy(self) -> None:
        # The old bullet was the instruction that produced an invisible card: two places, "write to
        # both". One place is the rule now.
        self.assertNotIn("Two places the host looks for that file", CARDS_SKILL)
        self.assertNotIn("write\n  the same bytes to", CARDS_SKILL)

    def test_the_blocks_skill_agrees(self) -> None:
        self.assertIn("in your current working directory", BLOCKS_SKILL)


if __name__ == "__main__":
    unittest.main()
