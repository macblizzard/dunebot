"""A reply that lands on the bot on screen must be on screen, without touching anything.

Reported (again, and old): the owner asked cody "update?", the bot list's preview moved to the new
message, the open pane still showed the previous answer under `(´･_･`) musing…`, and the reply only
appeared after switching to another bot and back.

The two readers disagree by construction, and this time the disagreement is *not* the cache:

* the list's third line is the host's own preview from the roster read, which needs no session;
* the transcript is fed by the bot's event stream (`GET /v1/bots/{bot}/events`) and, when that
  misses a frame, by the host's turn registry (`GET /v1/bots/{bot}/turn`). A completion lost to a
  re-dial, a suspended app or a rolled ring used to leave the pane on the previous answer under a
  `musing…` row for ever, because only the completion frame committed the streamed text and cleared
  the thinking row.

So: the turn registry is the authority on whether a turn is still running. On a foreground, a
reconnect and after a send, `refreshHarnessTurnState` asks it; when it says nothing is running, the
words this client already received are committed as a row, the thinking row is cleared, and the
transcript is read again in place. A read never empties the pane: it merges the host's page with the
rows on screen and tells the shells to land on what arrived.
"""

from __future__ import annotations

import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
APPMODEL = REPO_ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
SCROLL = REPO_ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptScroll.swift"
IOS_SCREEN = REPO_ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"

TURN_STATE = ("private func refreshHarnessTurnState(_ bot: BotID, "
              "evenWhileSending: Bool = false) async {")


def member(text: str, signature: str) -> str:
    """The body of one 4-space-indented Swift member, from its signature to its closing brace."""
    start = text.index(signature)
    rest = text[start:]
    return rest[: rest.index("\n    }\n") + len("\n    }\n")]


class AFinishedTurnLandsWithoutAnInteraction(unittest.TestCase):
    def setUp(self) -> None:
        self.text = APPMODEL.read_text(encoding="utf-8")

    def test_a_read_notices_that_the_host_has_stopped_running_the_turn(self) -> None:
        body = member(self.text, TURN_STATE)
        # The registry is asked first, and the words on screen are read *before* anything clears
        # them: after the await the state may already belong to another turn.
        self.assertIn("let status = try? await events.turnStatus(bot: bot)", body)
        self.assertIn("guard isStreaming || !runningSessions.isEmpty else { return }", body)
        self.assertIn("let finalText = streamedText", body)

    def test_the_finished_turn_commits_what_was_streamed(self) -> None:
        body = member(self.text, TURN_STATE)
        # The host's rows, plus the words only this client received: the host may not have
        # persisted the answer yet when it answered `/turn`.
        self.assertIn('appendAssistantRow(id: "recovered-\\(bot)-\\(UUID().uuidString)"', body)
        self.assertIn("text: finalText", body)
        self.assertIn("flushLiveTurnStep()", body)
        self.assertLess(body.index("flushLiveTurnStep()"), body.index("appendAssistantRow("))
        self.assertIn("_ = await refreshHarnessTranscript(bot)", body)

    def test_the_read_path_replaces_the_retry_that_reported_nothing(self) -> None:
        # A read answers now, so a caller can tell a refused id from an answered one.
        self.assertIn("@discardableResult\n    private func refreshTranscript(_ sid: SessionID) async -> Bool",
                      self.text)
        self.assertIn("guard !draftSessionIDs.contains(sid) else { return false }", self.text)


class TheIndicatorClearsWhenTheTurnEnds(unittest.TestCase):
    def setUp(self) -> None:
        self.body = member(APPMODEL.read_text(encoding="utf-8"), TURN_STATE)

    def test_the_host_s_own_verdict_sets_the_flags(self) -> None:
        # `running: false` from the registry is the one place a finished turn clears the spinner.
        self.assertIn("isStreaming = false", self.body)
        self.assertIn("runningSessions.remove(sid)", self.body)

    def test_the_bubble_and_the_reasoning_go_with_it(self) -> None:
        commit_at = self.body.index("appendAssistantRow(")
        streamed_at = self.body.index('setStreamed("")')
        # The row is written first; the clear of the live bubble has to come after it.
        self.assertLess(commit_at, streamed_at)
        self.assertLess(self.body.index("flushLiveTurnStep()"), commit_at)
        source = APPMODEL.read_text(encoding="utf-8")
        flush = member(source, "private func flushLiveTurnStep()")
        self.assertLess(flush.index("flushPendingReasoning()"), flush.index("for item in liveTurnSteps"))
        self.assertIn("resetLiveReasoning()", flush)
        self.assertIn("func resetLiveReasoning() { liveTurn.resetLiveReasoning() }", source)
        store = (REPO_ROOT / "Sources/DuneAppKit/LiveTurnStore.swift").read_text()
        reset = member(store, "func resetLiveReasoning()")
        self.assertIn('pendingReasoningText = ""', reset)
        self.assertIn('reasoningText = ""', reset)
        self.assertIn("liveTurnSteps = []", reset)
        self.assertIn("sealedInterimKeys.removeAll()", self.body)

    def test_the_pane_is_told_to_land_on_the_new_rows(self) -> None:
        # The read after the registry answer replaces the rows, so the shells need the signal that
        # lands them at the newest message.
        read = member(APPMODEL.read_text(encoding="utf-8"),
                      "private func refreshHarnessTranscript(_ botID: String) async -> Bool")
        self.assertIn("transcriptReloads += 1", read)
        self.assertIn("_ = await refreshHarnessTranscript(bot)", self.body)


class ThePaneLandsOnWhatArrived(unittest.TestCase):
    """The Mac-only half of the same report: rows arrived and stayed below the fold."""

    def setUp(self) -> None:
        self.mac = SCROLL.read_text(encoding="utf-8")
        self.ios = IOS_SCREEN.read_text(encoding="utf-8")

    def test_both_shells_answer_a_re_read_without_moving_the_reader(self) -> None:
        # A re-read keeps the reading position, and only a reader already at the end follows.
        self.assertIn(".onChange(of: model.transcriptReloads)", self.ios)
        ios_body = self.ios.split(".onChange(of: model.transcriptReloads)", 1)[1].split(".onChange(", 1)[0]
        self.assertIn("if followsStream { settleAtBottom() }", ios_body)
        self.assertNotIn("followsStream = true", ios_body)

        self.assertIn(".onChange(of: model.transcriptReloads)", self.mac)
        body = self.mac.split(".onChange(of: model.transcriptReloads)", 1)[1].split(".onChange(", 1)[0]
        self.assertIn("anchorHold.hold(pinnedToBottom: followsBottom", body,
                      "the reader's place is held, not abandoned")
        self.assertNotIn("followsBottom = true", body,
                         "a re-read must not turn into a jump to the newest message")

    def test_it_is_wired_next_to_the_other_follow_doors(self) -> None:
        body = self.mac.split(".onChange(of: model.isStreaming)", 1)[1].split(".onChange(of: search.query)", 1)[0]
        self.assertIn("model.transcriptReloads", body)
        self.assertIn("model.selectedSessionID", body)


if __name__ == "__main__":
    unittest.main()
