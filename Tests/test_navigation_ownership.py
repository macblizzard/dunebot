"""Navigation ownership is established before suspension, not after a stale answer."""
from pathlib import Path
import unittest

MODEL = (Path(__file__).resolve().parents[1] / "Sources/DuneAppKit/AppModel.swift").read_text()


def member(signature):
    start = MODEL.index(signature)
    return MODEL[start:MODEL.index("\n    }", start)]


class NavigationOwnershipTests(unittest.TestCase):
    def test_cached_paint_captures_owner_and_epoch_before_disk_reads(self):
        body = member("private func paintCachedConversation(")
        self.assertLess(body.index("let owner = botID ?? selectedBotID"), body.index("await diskCache.messages"))
        self.assertLess(body.index("let epoch = navigationEpoch"), body.index("await diskCache.messages"))
        for await_ in ("await diskCache.links", "await SentAttachmentVault.decorated"):
            self.assertIn("guard navigationIsCurrent(epoch, bot: owner), transcript.isEmpty",
                          body[body.index(await_):body.index("selectedSessionID = id")])

    def test_select_bot_restores_cache_before_the_label_wait(self):
        body = member("public func selectBot(")
        self.assertLess(body.index("restoreConversation(for: resolved)"), body.index("await loadModelLabel()"))
        after = body.split("await loadModelLabel()", 1)[1]
        self.assertEqual(after.count("guard navigationIsCurrent(epoch, bot: resolved) else { return }"), 3)

    def test_open_guards_success_failure_and_cleanup(self):
        body = member("private func openHarnessConversation(")
        guard = "navigationIsCurrent(epoch, bot: botID), generation == openGeneration"
        self.assertIn(guard.replace("navigationIsCurrent", "navigationOwns"),
                      body.split("defer {", 1)[1].split("await syncTurnStream", 1)[0])
        self.assertIn(guard, body.split("await events.transcript", 1)[1].split("transcript = page.rows", 1)[0])
        self.assertIn(guard, body.split("} catch {", 1)[1].split("lastSendError =", 1)[0])

    def test_stream_and_status_are_checked_when_they_return(self):
        sync = member("private func syncTurnStream(")
        self.assertIn("guard navigationIsCurrent(epoch, bot: bot)", sync.split("await events.start", 1)[1])
        turn = member("private func refreshHarnessTurnState(")
        self.assertIn("guard navigationIsCurrent(epoch, bot: bot)", turn.split("await events.turnStatus", 1)[1])
        refresh = member("private func refreshHarnessTranscript(")
        self.assertIn("guard navigationIsCurrent(epoch, bot: botID)", refresh.split("await events.transcript", 1)[1])

    def test_direct_bot_switch_invalidates_even_a_timed_out_open(self):
        body = MODEL.split("var selectedBotID:", 1)[1].split("var transcriptOwner:", 1)[0]
        invalidation = body.split("if openingBotID == nil || openingBotID != selectedBotID", 1)[1]
        self.assertIn("openGeneration &+= 1", invalidation)
        self.assertIn("openTask?.cancel()", invalidation)
        self.assertIn("openFailure = nil", invalidation)

    def test_every_bot_and_session_visit_advances_epoch(self):
        self.assertIn("botEpoch &+= 1\n            navigationEpoch &+= 1", MODEL)
        self.assertIn("if oldValue != selectedSessionID { navigationEpoch &+= 1 }", MODEL)
        self.assertIn("epoch == navigationEpoch && bot == selectedBotID", MODEL)


if __name__ == "__main__":
    unittest.main()
