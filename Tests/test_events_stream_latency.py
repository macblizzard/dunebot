"""The events stream: it opens at once, it says it is alive, and a pre-warm happens once.

One minute of the owner's use produced three lines in the iPhone's log, and each of them was a
different defect in the same route:

* `turn stream open: GET /v1/bots/suzy/events, HTTP 200 after 10034 ms` — the head was written at
  once but the body's first byte was not, so a client that measures its dial against the first body
  byte waited out the first keepalive tick (measured against the live host: headers at 3 ms, first
  body byte at 10 005 ms, exactly the interval). A stream is not a turn: it writes a line the moment
  it opens.
* `… has carried no bytes for 41s — no heartbeat either, so this stream is dead` — a ten-second
  comment is close enough to the app's own silence rule to be lost to one dropped write. The
  interval is five seconds or less and is used by the stream, not only by axum's keep-alive.
* `prewarm suzy: the host opened the session`, a dozen times in ninety seconds — every open of a
  conversation and every return to the foreground asked, with nothing in the app to bound it, and
  the host answered the repeats `already_warm`. Pre-warm is one per bot per window, and the app no
  longer claims a session it did not open.

Read out of the sources, because Swift does not build on this box and the daemon is one route.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

TURN = ROOT / "duned" / "src" / "harness_turn.rs"
PREWARM = ROOT / "duned" / "src" / "harness" / "prewarm.rs"
WARM = ROOT / "duned" / "src" / "harness" / "warm.rs"
MAIN = ROOT / "duned" / "src" / "main.rs"
CLIENT = ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
DOC = ROOT / "docs" / "TROUBLESHOOTING.md"


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


def block(text: str, start: str, end: str) -> str:
    """The source between two markers, both found by `str.find`; empty when a marker moved."""
    at = text.find(start)
    if at < 0:
        return ""
    stop = text.find(end, at + len(start))
    return text[at:] if stop < 0 else text[at:stop]


class TheStreamOpensAtOnce(unittest.TestCase):
    """Fault 1: the first body byte must not wait for a frame, a turn or a keepalive tick."""

    def test_the_events_route_is_the_one_under_test(self) -> None:
        self.assertIn('.route("/v1/bots/{profile}/events", get(harness_turn::events))', read(MAIN))

    def test_the_handler_writes_its_response_before_awaiting_anything(self) -> None:
        """No `await` before the response exists: nothing may hold the head behind a turn."""
        handler = block(read(TURN), "pub async fn events(", "\n}\n")
        self.assertTrue(handler, "`events` is gone")
        head = handler.split(".into_response()")[0] if ".into_response()" in handler else handler
        self.assertIn("into_response()", handler, "the handler does not build a response")
        # The gate and the ring read are synchronous; the only `.await`s in this handler would be a
        # wait on a turn, and there is none before the response is handed back.
        self.assertNotIn(".await", head,
                         "the events handler awaits something before it answers — a stream is not a turn")

    def test_the_stream_speaks_before_anything_else(self) -> None:
        """The opening comment is written before the replay and before the live loop."""
        stream = block(read(TURN), "fn event_stream(", "\n    tokio_stream_from(rx)\n")
        self.assertTrue(stream, "`event_stream` is gone")
        opening = stream.find("tx.send(Ok(heartbeat_line()))")
        replay = stream.find("if let Some(gap) = replay.gap")
        live = stream.find("receiver.recv()")
        self.assertGreaterEqual(opening, 0, "the stream opens with nothing to say for itself")
        self.assertTrue(0 <= opening < replay < live,
                        "the opening keepalive does not come first — a client measures its dial "
                        "against the first body byte")

    def test_the_opening_line_is_a_comment_and_not_invented_furniture(self) -> None:
        turn = read(TURN)
        line = block(turn, "fn heartbeat_line() -> SseEvent {", "\n}\n")
        self.assertIn("SseEvent::default().comment(HEARTBEAT_COMMENT)", line,
                      "a keepalive is an SSE comment: no client may read it as an event")


class TheStreamNeverGoesSilent(unittest.TestCase):
    """Fault 2: a healthy stream is never silent longer than the client's patience."""

    def test_the_interval_is_five_seconds_or_less(self) -> None:
        found = re.search(
            r"pub const EVENT_HEARTBEAT: std::time::Duration = std::time::Duration::from_secs\((\d+)\)",
            read(TURN),
        )
        assert found is not None, "EVENT_HEARTBEAT is gone or no longer a literal"
        seconds = int(found.group(1))
        self.assertLessEqual(seconds, 5,
                             f"a {seconds} s heartbeat is what the app re-dialled: read the log")
        self.assertGreater(seconds, 0, "a zero interval is a busy loop")

    def test_the_route_uses_it(self) -> None:
        turn = read(TURN)
        handler = block(turn, "pub async fn events(", "\n}\n")
        self.assertIn("event_stream(bot, receiver, replay, heartbeat())", handler,
                      "the stream is not handed the heartbeat interval")
        # One writer, one clock. `KeepAlive` is a second timer whose empty comment landed beside the
        # stream's own and made "which interval is the contract" unanswerable.
        self.assertNotIn(".keep_alive(", handler)

    def test_a_quiet_stream_is_timed_from_its_last_line(self) -> None:
        """The heartbeat is due `every` after the last thing written, not on a fixed ticker."""
        stream = block(read(TURN), "fn event_stream(", "\n    tokio_stream_from(rx)\n")
        self.assertIn("tokio::time::sleep_until(due)", stream)
        # One at the open, one after each frame, one after each comment: every write pushes the
        # next comment back, so a turn that is streaming is never interrupted by one.
        self.assertEqual(stream.count("due = tokio::time::Instant::now() + every;"), 3,
                         "the heartbeat is not re-armed by what the stream writes")

    def test_the_apps_own_silence_rule_cannot_fire_on_a_healthy_stream(self) -> None:
        client = read(CLIENT)
        threshold = re.search(r"public static let quietStreamThreshold: TimeInterval = (\d+)", client)
        beat = re.search(
            r"pub const EVENT_HEARTBEAT: std::time::Duration = std::time::Duration::from_secs\((\d+)\)",
            read(TURN),
        )
        assert threshold is not None, "the app's quiet threshold is gone"
        assert beat is not None, "EVENT_HEARTBEAT is gone"
        self.assertLessEqual(int(beat.group(1)) * 2, int(threshold.group(1)),
                             "two heartbeat intervals must fit inside the app's own silence rule")


class PrewarmHappensOnce(unittest.TestCase):
    """Fault 3: one session per bot, reused — not a call per open and a log line per call."""

    def test_the_daemon_answers_the_session_that_is_already_open(self) -> None:
        warm = block(read(PREWARM), "pub async fn warm(", "\n/// The part that costs something")
        self.assertIn("pool.parked_session(&bound.bot_id, bound.driver.id)", warm,
                      "the repeat call does not name the session that is already open")
        self.assertIn("report.session = session", warm,
                      "`already_warm` answers without a session, which reads like a fresh one")
        self.assertIn("pub fn parked_session(&self, bot: &str, driver: &str) -> Option<String>",
                      read(WARM))

    def test_the_daemon_opens_one_child_per_bot_whatever_arrives(self) -> None:
        warm = block(read(PREWARM), "pub async fn warm(", "\n/// The part that costs something")
        # The gate is taken per bot and the pool is re-checked under it, so two callers cannot both
        # spawn; the window stops a failed boot being retried by every tap.
        self.assertIn("let slot = gate().slot(&bound.bot_id);", warm)
        self.assertIn("let _held = slot.lock().await;", warm)
        # The window is the daemon's own short retry window, not the pool's idle window: a
        # fifteen-minute idle window would let a swept child sit unopened for fifteen minutes.
        self.assertIn("gate().within_window(&bound.bot_id, RETRY_WINDOW)", warm)

    def test_the_app_asks_once_per_bot_per_window(self) -> None:
        model = read(MODEL)
        warm = block(model, "public func prewarmConversation(_ botID: String)",
                     "/// The app came back to the foreground")
        self.assertTrue(warm, "`prewarmConversation` is gone")
        self.assertIn("prewarmedAt[botID]", warm,
                      "nothing bounds the call: every open and every foreground asks again")
        self.assertIn("< Self.prewarmRepeatWindow", warm)
        self.assertIn("prewarmedAt[botID] = now", warm)
        window = re.search(r"static let prewarmRepeatWindow: TimeInterval = (\d+)", model)
        assert window is not None, "the window has no number"
        self.assertGreater(int(window.group(1)), 0)

    def test_the_log_line_does_not_claim_a_session_it_did_not_open(self) -> None:
        """The old line said "the host opened the session" for `already_warm` too."""
        model = read(MODEL)
        warm = block(model, "public func prewarmConversation(_ botID: String)",
                     "/// The app came back to the foreground")
        self.assertNotIn('"prewarm \\(botID): the host opened the session"', warm)
        self.assertIn("asked the host to open the session", warm,
                      "the line should say what it is: a request, not a session it did not open")

    def test_a_re_dial_never_opens_a_session(self) -> None:
        """Re-dialling the stream is one GET; it is not an open, and it must not warm anything."""
        client = read(CLIENT)
        self.assertNotIn("prewarm", client, "the events client asks the host to open a session")
        redial = block(client, "public func redial() async {", "\n    }\n")
        self.assertTrue(redial, "`redial` is gone")
        self.assertIn("redialCurrentSubscription()", redial)
        restart = block(client, "private func redialCurrentSubscription() {", "\n    }\n")
        self.assertIn("await self?.run(bot: bot, generation: gen)", restart)
        self.assertNotIn("prewarm", restart)
        self.assertNotIn("openNow", restart)
        # The recovery path is the same stream, re-dialled — never a fresh host session.
        stale = block(client, "private func streamIsStale(bot: String, generation gen: Int) -> Bool {",
                      "\n    }\n")
        self.assertNotIn("prewarm", stale)
        self.assertNotIn("openNow", stale)


class TheDocsNameTheSymptom(unittest.TestCase):
    def test_troubleshooting_carries_the_entry(self) -> None:
        doc = read(DOC)
        self.assertIn("## A turn stream that opens slowly or goes silent", doc)
        entry = block(doc, "## A turn stream that opens slowly or goes silent", "\n## ")
        self.assertIn("heartbeat", entry.lower())
        self.assertIn("prewarm", entry.lower())


if __name__ == "__main__":
    unittest.main()
