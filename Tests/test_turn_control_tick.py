"""The turn's control tick is one ticker per turn, not a sleep rebuilt on every pass.

A `tokio::time::sleep(CANCEL_POLL)` built *inside* the turn's `select!` restarts on every finished
branch, so a driver that emits faster than the poll interval keeps it from ever elapsing — and every
check in that arm is starved for as long as the stream is chatty: the owner's mid-turn correction
(which timed out after 5 s and reported "it was not recorded" on a turn that was plainly alive),
Stop, and the silence window.

These assertions are on the source because the starvation is a property of the loop's shape, not of
anything a driver can be made to report: a fake child that is chatty enough to starve a rebuilt sleep
is also too slow to keep inside a unit suite. The behaviour end of it is
`a_steer_lands_in_a_turn_that_streams_faster_than_the_control_tick` in `duned/tests/harness_turn.rs`.
"""

from __future__ import annotations

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
SOURCE = (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8")
DAEMON = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")


class TheControlTickIsOnePerTurn(unittest.TestCase):
    def test_the_ticker_is_built_before_the_turn_loop(self) -> None:
        loop_at = SOURCE.index("let stopped: Result<acp::PromptReply, HarnessError> = loop {")
        built = SOURCE.index("let mut poll_tick = tokio::time::interval(CANCEL_POLL);")
        self.assertLess(built, loop_at,
                        "an interval built inside the loop is the starvation this pins")

    def test_the_control_arm_ticks_the_one_ticker(self) -> None:
        self.assertIn("_ = poll_tick.tick() => {", SOURCE,
                      "the control arm must wait on the turn's own ticker")

    def test_no_sleep_of_the_poll_interval_is_left_in_the_loop(self) -> None:
        self.assertNotIn(
            "tokio::time::sleep(CANCEL_POLL)", SOURCE,
            "a sleep(CANCEL_POLL) in the loop restarts on every finished branch and never fires "
            "while the driver is streaming faster than the interval",
        )

    def test_the_ticker_does_not_burst_after_a_slow_branch(self) -> None:
        # MissedTickBehavior::Burst would fire every missed tick back to back after a long await,
        # which turns one delayed poll into a rush of cancels and steers.
        self.assertIn("MissedTickBehavior::Delay", SOURCE)

    def test_a_steer_whose_waiter_gave_up_is_not_forwarded(self) -> None:
        # The route answers "it was not recorded" at 5 s. If the loop forwarded the words anyway the
        # session would carry a correction the app never drew, and the owner's resend would land
        # twice — so the closed ack receiver is checked before the prompt is sent.
        taken = SOURCE.index("while let Ok(Steer { text, ack }) = pending.try_recv()")
        checked = SOURCE.index("if ack.is_closed() {", taken)
        forwarded = SOURCE.index("client.session_prompt_queued", taken)
        self.assertLess(checked, forwarded, "the waiter is checked before the words are sent")


class TheRouteStillAnswersTheSameWay(unittest.TestCase):
    """The two shapes a client relies on: a mid-turn verb, and the 5 s bound that names itself."""

    def test_the_timeout_sentence_is_still_the_one_the_client_reads(self) -> None:
        self.assertIn("did not take the correction within 5s; it was not recorded", DAEMON)

    def test_a_queued_correction_answers_202_with_its_position(self) -> None:
        self.assertIn('"queued": true', DAEMON)
        self.assertIn("StatusCode::ACCEPTED", DAEMON)

    def test_the_poll_interval_is_short_enough_to_beat_the_route_timeout(self) -> None:
        poll = re.search(r"pub const CANCEL_POLL: Duration = Duration::from_millis\((\d+)\)", SOURCE)
        self.assertIsNotNone(poll, "CANCEL_POLL moved")
        self.assertLess(int(poll.group(1)), 5000 // 4,
                        "a poll this slow cannot answer the route inside its own timeout")


if __name__ == "__main__":
    unittest.main()
