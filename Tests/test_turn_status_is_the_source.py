"""A finished turn must stop looking like it is still thinking.

The owner's report: a bot's turn completed (`turn_usage` recorded, `stopReason: stop`) and the app
still showed the thinking indicator; the next message was accepted eleven minutes later, proving
nothing was running. Two conflations were behind it:

* `live` was read as "answering". It means the warm harness session is loaded, which the host keeps
  across an idle gap (fifteen minutes), so a badge drawn from it stays up long after the answer.
  `GET /v1/bots` now carries `answering` separately, from the turn registry.
* The spinner cleared only on a terminal frame (`message.done` / `turn.idle`). Events are not
  persisted — a 256-frame ring, then `replay.gap` — so a backgrounded app, or a reconnect after the
  ring rolled, never saw the terminal frame. The ring now keeps the last terminal state outside the
  window and re-sends it on a gap; both clients and the web page follow `GET …/turn` as the
  authority on whether a turn is running.

Swift does not build on this host, so these checks read the sources. The behaviour itself is pinned
in `duned/src/harness_turn.rs` (`a_reconnect_after_the_ring_rolled_learns_the_turn_is_over` and
`a_new_turn_clears_the_terminal_state_a_gap_would_resend`) and `duned/src/bots_index.rs`.
"""

from __future__ import annotations

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TURN = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
INDEX = (ROOT / "duned" / "src" / "bots_index.rs").read_text(encoding="utf-8")
ADMIN = (ROOT / "duned" / "src" / "bot_admin.rs").read_text(encoding="utf-8")
WEB = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
WEB_TURN = (ROOT / "duned" / "src" / "web" / "turn.rs").read_text(encoding="utf-8")
ASSETS = (ROOT / "duned" / "src" / "web" / "assets.rs").read_text(encoding="utf-8")
CONVERSATION = (ROOT / "duned" / "src" / "conversation.rs").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising: a removed guard must fail the check that names it, not the import of
    the whole file — the other checks are about code that is still there.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class AnsweringIsNotLive(unittest.TestCase):
    def test_the_roster_reports_both_facts_from_their_own_authorities(self):
        row = block(INDEX, "fn row(", "/// One line per bot per process.")
        self.assertIn('"live": crate::harness::warm::Pool::shared().is_warm(bot)', row,
                      "live must be the warm session, not the turn")
        self.assertIn('"answering": crate::harness_turn::is_running(bot)', row,
                      "answering must be the turn registry")
        # The single-bot read answers the same pair, so the settings sheet cannot disagree.
        read = block(ADMIN, "pub fn view(", "fn no_such_bot")
        self.assertIn('"live": crate::harness::warm::Pool::shared().is_warm(bot)', read)
        self.assertIn('"answering": crate::harness_turn::is_running(bot)', read)

    def test_a_warm_session_is_loaded_but_not_answering(self):
        warm = (ROOT / "duned" / "src" / "harness" / "warm.rs").read_text(encoding="utf-8")
        fn = block(warm, "fn is_warm(&self, bot: &str) -> bool {", "fn put(&self, warm: Warm)")
        self.assertIn("warm.client.is_closed()", fn)
        self.assertIn("warm.link.is_some()", fn, "warm = the child AND the session it holds")
        self.assertNotIn("running", fn, "the warm pool has no turn state to consult")

    def test_the_web_badge_reads_answering_never_live(self):
        self.assertIn("pub answering: bool,", WEB)
        self.assertIn("answering: active.contains(id),", WEB,
                      "the browser turn registry is answering")
        self.assertIn("live: warm.is_warm(id),", WEB)
        self.assertNotIn('row.live { span class="dot live" title="answering"', WEB,
                         "a warm session must not draw the answering dot")
        self.assertIn('row.answering { span class="dot live" title="answering"', WEB)
        self.assertIn('row.answering {\n                        div class="notice bad"', WEB,
                      "the delete page must refuse only a live turn")
        self.assertIn('row.answering {\n                                                span class="row-beacon"',
                      WEB, "the sidebar beacon is the answering state")

    def test_the_client_decodes_answering_separately(self):
        self.assertIn("public let answering: Bool", CLIENT)
        self.assertIn('answering: (row["answering"] as? Bool) ?? false', CLIENT)
        live = block(CLIENT, "Whether the warm harness session for this bot is loaded",
                     "public let answering: Bool")
        self.assertIn("Not", live, "the type must say live is not a turn")
        self.assertIn("answering", live, "and point the badge at the right field")


class TheRingKeepsTheTerminalState(unittest.TestCase):
    def test_the_terminal_state_lives_outside_the_ring(self):
        log = block(TURN, "struct BotLog {", "impl BotLog {")
        self.assertIn("last_terminal: Option<Terminal>", log)
        terminal = block(TURN, "struct Terminal {", "/// One bot's events:")
        self.assertIn("turn_id: String", terminal)
        self.assertIn("ended_at: f64", terminal)

    def test_a_new_turn_clears_the_old_terminal_state(self):
        record = block(TURN, 'match name {', "let frame = Frame {")
        self.assertIn('"message.start" => {', record)
        self.assertIn("self.last_terminal = None;", record,
                      "a running turn must never be handed an idle frame")
        self.assertIn('"turn.idle" => {', record)
        self.assertIn("self.last_terminal = Some(Terminal", record)

    def test_a_gap_resends_the_terminal_state_as_the_newest_frame(self):
        replay = block(TURN, "fn replay(&self, bot: &str, last_event_id: Option<u64>) -> Replay {",
                       "/// What [`TurnHub::stop`] found.")
        self.assertIn("logs.get_mut(bot)", replay, "replay has to be able to record the frame")
        self.assertIn("if let Some(gap) = &gap {", replay)
        self.assertIn("t.id < gap.oldest", replay,
                      "only when the terminal itself rolled out")
        self.assertIn('log.record("turn.idle", &payload)', replay)
        self.assertIn('"ended_at": terminal.ended_at', replay)
        self.assertIn("frames.push(frame)", replay,
                      "it is appended as the newest frame, so Last-Event-ID advances")

    def test_every_turn_end_says_turn_idle_on_the_app_channel(self):
        helper = block(TURN, "pub(crate) fn publish_turn_idle(", "// ---")
        self.assertIn('hub().publish(bot, "turn.idle"', helper)
        # The browser composer's turn and a compaction both hold the shared slot; neither may end
        # silently, because an app watching the bot stream has no other terminal frame.
        self.assertIn("crate::harness_turn::publish_turn_idle(&bot, &turn.id);", WEB_TURN)
        self.assertIn("crate::harness_turn::publish_turn_idle(&self.bot, &self.turn_id);",
                      CONVERSATION)


class TheClientsFollowTheTurnRoute(unittest.TestCase):
    def test_appmodel_asks_turn_and_clears_the_spinner(self):
        refresh = block(MODEL,
                        "private func refreshHarnessTurnState(_ bot: BotID, evenWhileSending: Bool = false) async {",
                        "/// Retry a dropped connection")
        self.assertIn("await events.turnStatus(bot: bot)", refresh)
        self.assertIn("if status.running {", refresh,
                      "a running turn is answered, not ignored")
        self.assertIn("isStreaming = true", refresh,
                      "coming back to a live turn must restore the badge the ring cannot replay")
        self.assertIn("status.text", refresh,
                      "and the words it has said, which the host keeps outside the ring")
        self.assertIn("isStreaming = false", refresh,
                      "only the host's idle answer clears the flag")
        self.assertNotIn("!status.running", refresh,
                         "the old guard returned before a running turn could be drawn")
        self.assertIn("runningSessions.remove(sid)", refresh)
        self.assertIn("refreshHarnessTranscript(bot)", refresh,
                      "the host's rows replace what the stream built")

    def test_foreground_resume_asks_turn_before_the_transcript_read(self):
        open_ = block(MODEL, "public func refreshOpenConversation(_ reason: String) async {",
                      "/// Ask the host whether this harness bot is still answering")
        self.assertIn("await refreshHarnessTurnState(bot)", open_,
                      "the transcript read is skipped while isStreaming; the turn route is not")
        self.assertLess(open_.index("refreshHarnessTurnState"),
                        open_.index("await reconcileOpenChatWithHost(reason)"))

    def test_any_gap_or_reconnect_triggers_the_refetch(self):
        unknown = block(MODEL, "        case .unknown:", "    /// Whether a frame may be applied")
        self.assertIn('type == "replay.gap"', unknown)
        self.assertIn('type == "stream.reconnected"', unknown)
        self.assertIn("await refreshHarnessTurnState(bot)", unknown)

    def test_a_stream_open_announces_itself_and_settles_its_turn_id(self):
        opened = block(CLIENT, 'hub.yield(.unknown(type: "stream.reconnected"',
                       "let opened = openWaiters")
        self.assertIn("settleTurnIfEnded", opened,
                      "the client's own message.start record must not outlive the turn")
        gap = block(CLIENT, 'if frame.event == "replay.gap", let bot = subscribed {',
                    "guard let events = BotEventDecoder.events")
        self.assertIn("settleTurnIfEnded", gap, "a gap is answered by asking the turn route")
        terminal = block(CLIENT, 'if frame.event == "message.done" || frame.event == "error"',
                         "// A gap means frames this client was owed are gone.")
        self.assertIn('if frame.event == "turn.idle", wasLive', terminal,
                      "turn.idle finishes a bubble whose message.done rolled out")
        self.assertIn('.messageComplete(session: attribution, text: "")', terminal)

    def test_a_send_that_already_ended_does_not_wait_for_a_frame(self):
        submit = block(MODEL, "private func submitTurn(", "/// Ask the host which path serves")
        self.assertIn("_ = try await events.send(bot: bot, text: text)", submit)
        self.assertIn("await refreshHarnessTurnState(bot, evenWhileSending: true)", submit,
                      "the spinner follows /turn from the accepted send, not a timestamp")

    def test_a_web_stream_that_closed_without_a_terminal_frame_reloads(self):
        closed = block(ASSETS, "if (source.readyState === EventSource.CLOSED) {",
                       "};\n    }\n\n    var composer")
        self.assertIn("window.location.replace(", closed,
                      "the server render is the authority on still-answering")
        self.assertNotIn("Reload to see where it stopped", closed,
                         "a notice left the composer busy; the reload is the fix")


if __name__ == "__main__":
    unittest.main()
