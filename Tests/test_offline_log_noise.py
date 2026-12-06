"""A sweep never asks a host that is not answering — and a deferred read rechecks first.

The owner's 0.1.698 log carried `transcript refresh failed: not connected` five times in an hour,
every one of them directly under `sweep saw a newer host message`. Two faults compounding:

* the 25-second cache sweep woke `reconcileOpenChatWithHost` while the wire was down, and the
  refresh it started could only fail — the sweep was the reason there was something to report;
* the refresh logged every failure, so one dead wire read as five.

The transport has changed since: a harness conversation is the daemon's HTTP route, served with no
socket at all, and the stream that says a turn is alive is `GET /v1/bots/{bot}/events`. So the
sweep gates on the host's own reachability (`hostReachable`, the health probe's flag) rather than
on the old relay socket, the open-chat reconcile is deliberately not gated (a harness host answers
it over HTTP), and the deferred read rechecks after its 400 ms.

The one-shot rule survives the move: `refreshHarnessTranscript` logs `harness transcript refresh
failed: …` only while `refreshFailureNoted` is false, and `.ready` clears the flag, so a stream
that comes back makes the next failure news again.

Swift does not build on this host, so these checks read the source: they fail if the gate, the
recheck, the one-shot flag or the one-transport rule is removed or weakened.
"""

import re
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising: a removed guard has to fail the test that names it (with the
    assertion's own message), not the import of the whole file.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def flat(source: str) -> str:
    """One line, so a guard is about the code and not about where it wraps."""
    return re.sub(r"\s+", " ", source)


SWEEP = block(MODEL, "public func startUnreadSweep() {", "/// Whether the host is answering")
RECONCILE = block(MODEL, "private func reconcileOpenChatWithHost(_ reason: String = \"the sweep\") async {",
                  "/// Retry a dropped connection")
OPEN_REFRESH = block(MODEL, "private func scheduleOpenRefresh() {", "/// Re-read the open conversation")
REFRESH = block(MODEL, "private func refreshHarnessTranscript(_ botID: String) async -> Bool {",
                "/// One stored harness row as the transcript draws it.")
READY = block(MODEL, "        case .ready:", "            // A session that could not be opened")


class AFailedRefreshIsSaidOncePerConnection(unittest.TestCase):
    """A dead host fails every sweep identically; it has to be one line, not five."""

    def test_the_warning_is_behind_a_one_shot_flag(self):
        self.assertIn("private var refreshFailureNoted = false", MODEL)
        self.assertIn("if !refreshFailureNoted {", REFRESH,
                      "an unguarded note is the five lines the owner read")
        self.assertIn("refreshFailureNoted = true", REFRESH)

    def test_the_flag_is_set_before_the_line_is_written(self):
        # Otherwise a second failure inside the same read could print again.
        if ("refreshFailureNoted = true" not in REFRESH
                or 'ClientLog.note("harness transcript refresh failed:' not in REFRESH):
            self.fail("the one-shot flag, or the line it guards, is gone")
        self.assertLess(REFRESH.index("refreshFailureNoted = true"),
                        REFRESH.index('ClientLog.note("harness transcript refresh failed:'))

    def test_the_sentence_is_written_in_exactly_one_place(self):
        self.assertEqual(1, MODEL.count('ClientLog.note("harness transcript refresh failed:'))

    def test_the_next_message_from_the_host_clears_it(self):
        self.assertIn("refreshFailureNoted = false", READY,
                      "a failure after the wire returns is news again")


class TheSweepAsksTheHostNotTheSocket(unittest.TestCase):
    def test_the_sweep_skips_an_unreachable_host(self):
        self.assertIn("if self.hostReachable {", SWEEP,
                      "a sweep that runs while the host is down is what woke the failing refresh")
        self.assertIn("await self.loadBotPreviews()", SWEEP)
        self.assertNotIn("if self.connection.isLive", SWEEP,
                         "the socket is a channel, not the host: a harness conversation answers "
                         "over HTTP")

    def test_the_sweep_also_refreshes_the_roster_behind_the_gate(self):
        # Same gate for both reads: the roster is HTTP too, and a sweep must not spend a round trip
        # on a host the health probe already says is dark.
        body = flat(SWEEP)
        self.assertIn("if self.hostReachable { await self.loadBotPreviews() "
                      "await self.refreshHarnessRoster() }", body)


class TheOpenChatRepairIsNotGatedByTheSocket(unittest.TestCase):
    def test_the_open_chat_reconcile_is_not_behind_the_socket(self):
        # The gate protected the relay, and on a harness host the relay is never dialled — so it
        # disabled the one read that repairs a missed turn exactly where turns are missed most.
        # A harness conversation is the daemon's HTTP route and answers with no socket at all.
        body = flat(RECONCILE)
        self.assertNotIn("transportIsUp", body,
                         "the relay alone cannot gate a conversation the daemon serves over HTTP")
        self.assertIn("await refreshTranscript(sid)", body)
        self.assertIn("latestHostStamp(for: bot)", body)

    def test_the_deferred_open_refresh_rechecks_after_its_delay(self):
        self.assertIn("guard await self.transportIsUp() else {", OPEN_REFRESH,
                      "400 ms is long enough for the connection to die between scheduling and reading")


if __name__ == "__main__":
    unittest.main()
