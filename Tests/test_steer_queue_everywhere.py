"""A mid-turn message is never refused for want of a steering primitive.

The owner reported that "say something while it is running" did nothing on the DeepSeek harness.
It was true, and it was by design: `POST …/messages/{turn}/steer` answered `501 steer_unsupported`
for every driver whose `Capabilities::session_steer` was `false` — `opencode`, `codex` and `dsh` —
so a message typed into a working turn went nowhere.

The column was being asked to decide two different things. It really only decides **where** the
words go: `true` means the driver queues a second `session/prompt`, so the words land inside the
running turn; `false` means the host keeps them on a queue, writes the row at once and fires them as
the next turn in the same conversation when this one ends. Either way the owner may speak.

These read the source: the behaviour itself (positions, draining, the bound) is proven by the Rust
tests in `duned/src/harness_turn.rs`, which the Rust suite runs. What is checked here is the shape
that is easy to regress back into a refusal — the branch condition, the per-driver table, and the
one place a turn's slot is handed on.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TURNS = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
DRIVERS_RS = (ROOT / "duned" / "src" / "harness" / "drivers.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def handler_body(source: str, name: str) -> str:
    """The body of `pub async fn name(…)` up to the next top-level item."""
    match = re.search(rf"pub async fn {re.escape(name)}\s*\(", source)
    if not match:
        return ""
    rest = source[match.start():]
    end = rest.find("\n}\n")
    return rest[: end if end != -1 else len(rest)]


def function_body(source: str, signature: str) -> str:
    """The body of a private `fn signature(…)`, up to the next item at column 0."""
    match = re.search(rf"(?:async )?fn {re.escape(signature)}\s*\(", source)
    if not match:
        return ""
    rest = source[match.start():]
    end = rest.find("\n}\n")
    return rest[: end if end != -1 else len(rest)]


STEER = handler_body(TURNS, "steer_turn")
# The hand-off both routes use: `POST …/messages` while a turn runs, and the explicit steer route.
# The answers (position, 501, 429) live here so the two cannot drift.
MID = function_body(TURNS, "take_mid_turn")
DRIVE = function_body(TURNS, "drive_turn")
RUN = function_body(TURNS, "run_turn")
HAND = function_body(TURNS, "hand_steer")


class TheRouteDecidesWhereTheWordsGo(unittest.TestCase):
    def test_the_route_does_not_gate_on_the_drivers_capability(self):
        self.assertTrue(STEER, "`steer_turn` is gone")
        self.assertIn("hand_steer(", STEER, "one call decides: into the turn, or onto the queue")
        self.assertNotIn("if !steerable", STEER, "the capability must not refuse the owner's words")
        self.assertNotIn("session_steer", STEER, "where the words go is the hub's decision, not the route's")

    def test_a_queued_message_is_answered_202_with_its_position(self):
        self.assertTrue(MID, "`take_mid_turn` is gone: the shared hand-off")
        self.assertIn("StatusCode::ACCEPTED", STEER)
        self.assertIn('"steered": false', MID, "steered keeps its old meaning: false means not in the turn")
        self.assertIn('"queued": true', MID)
        self.assertIn('"position": position', MID)

    def test_the_501_is_only_for_a_slot_with_no_app_behind_it(self):
        self.assertIn("StatusCode::NOT_IMPLEMENTED", MID, "a routine, room or compaction turn still says no")
        self.assertIn("steer_unsupported", MID)
        self.assertIn("not dropped", MID, "the sentence still says the words were not swallowed")
        # The refusal must be the `Unsupported` arm — the only slot with no queue — and not the
        # driver's `session_steer`.
        at = MID.index("SteerRefused::Unsupported")
        arm = MID[at:].split("Err(SteerRefused::")[0]
        self.assertIn("steer_unsupported", arm, "the 501 is that arm's answer")
        self.assertIn("StatusCode::NOT_IMPLEMENTED", arm)

    def test_a_full_queue_names_its_bound_and_the_position(self):
        self.assertIn("StatusCode::TOO_MANY_REQUESTS", MID)
        self.assertIn('"queue_full"', MID)
        # The sentence interpolates the constant rather than a second copy of the number.
        self.assertIn("{MAX_QUEUED}", MID)
        self.assertIn("queued + 1", MID, "the position the message would have taken")


class TheQueueIsHandedOnAndNeverSwallowed(unittest.TestCase):
    def test_the_row_is_written_before_the_message_is_queued(self):
        self.assertTrue(HAND, "`hand_steer` is gone")
        write = HAND.index("append_harness_message_to")
        push = HAND.index("queue.push_back")
        self.assertLess(write, push, "the row exists before the queue claims it — that is the transcript showing it")

    def test_a_turn_ends_in_exactly_one_settle_so_every_ending_drains(self):
        self.assertEqual(
            DRIVE.count("settle_or_drain("),
            1,
            "one call site after the turn, so success, failure and cancel all drain the queue",
        )
        # And it is *after* the turn's own work returns, not on one arm of it: `run_turn` returns
        # however it ended — including a binding that will not load — and the wrapper always drains.
        self.assertIn("run_turn(&st, &input, &bot, &turn_id, &activity).await", DRIVE)
        self.assertLess(DRIVE.index("run_turn("), DRIVE.index("settle_or_drain("))
        self.assertTrue(RUN, "`run_turn` is gone")
        binding_error = RUN[RUN.index("Err(e) => {"):]
        arm = binding_error[: binding_error.index("\n        }\n") + 1]
        self.assertIn("return;", arm,
                      "a binding that will not load returns rather than skipping the drain")

    def test_the_queue_is_live_state_and_not_persisted(self):
        self.assertIn("fn queued_positions", TURNS, "the transcript marks a waiting row from the queue itself")
        self.assertIn("fn settle(", TURNS)
        self.assertIn("Settled::Next", TURNS)
        # A queued turn reuses the row it was written to, rather than writing the words twice.
        self.assertIn("restamp_harness_message", TURNS)


class EveryDriverHasAnAnswer(unittest.TestCase):
    def test_the_capability_table_still_says_which_drivers_steer(self):
        # The flag values are evidence, not policy: a driver nobody has seen queueing a second prompt
        # stays `false`. Lowering one of these would be a claim about the CLI, not a fix for the route.
        for driver in ("OPENCODE", "CODEX", "DSH"):
            entry = DRIVERS_RS[DRIVERS_RS.index(f"pub const {driver}: Driver = Driver {{"):]
            entry = entry[: entry.index("\n};")]
            self.assertIn("session_steer: false", entry, f"{driver} has not been seen queueing one")
        omp = DRIVERS_RS[DRIVERS_RS.index("pub const OMP: Driver = Driver {"):]
        omp = omp[: omp.index("\n};")]
        self.assertIn("session_steer: true", omp)

    def test_the_docs_give_every_driver_a_steer_or_queue_row(self):
        section = DOCS[DOCS.index("## Mid-turn messages"):]
        section = section[: section.index("###")]
        rows = [line for line in section.splitlines() if line.startswith("| `")]
        self.assertEqual(len(rows), 4, f"one row per driver, no more: {rows}")
        for driver, answers in (
            ("omp", "steered: true"),
            ("opencode", "queued: true"),
            ("codex", "queued: true"),
            ("dsh", "queued: true"),
        ):
            row = next((line for line in rows if line.startswith(f"| `{driver}`")), "")
            self.assertTrue(row, f"{driver} has no row in the steer table")
            self.assertIn(answers, row, f"{driver}'s answer is wrong: {row}")

    def test_the_docs_say_the_queue_is_not_persisted(self):
        section = DOCS[DOCS.index("## Mid-turn messages"):]
        section = section[: section.index("###")]
        self.assertIn("restart loses a message that was waiting", section,
                      "the honest limit belongs in the table's own section, not only in the code")


if __name__ == "__main__":
    unittest.main()


def test_the_app_reads_the_queue_answer_and_says_so() -> None:
    client = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
    ack = client.split("public struct HostSteerAck", 1)[1].split("\n}", 1)[0]
    assert "public let queued: Bool" in ack
    assert "public let position: Int?" in ack
    assert '(object["queued"] as? Bool) ?? false' in client
    model = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
    assert "if ack.queued {" in model, "a queued answer must not read as a correction"
    assert "it runs the moment this turn ends" in model
