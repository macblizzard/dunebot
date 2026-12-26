"""Two complaints, two source-level guarantees.

1. The Compact button did nothing on both platforms. It sent a **stored** session id; the host
   addresses a session by the **runtime** id and only hands that out on a resume. A session restored
   from the last launch had no mapping, so the host answered `4001 session not found` — and that error
   went to `lastSendError`, which no view renders. Dead button, no explanation.
2. Opening a long chat showed an empty pane for seconds, because the host takes seconds to resume it.
"""
from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
SELECT_AT = APP.index("public func select(_ id: SessionID) async")


def between(start: str, end: str) -> str:
    head = APP.index(start)
    return APP[head:APP.index(end, head)]


class CompactionIsTheHostsJob(unittest.TestCase):
    """There is no client-side auto-compact: the host already does it, at its own threshold.

    A threshold here was a second opinion — it could compact a thread the host was about to, and it
    shipped a setting nobody asked for. "Compact now" is the only path the app owns.
    """

    def test_the_threshold_and_its_trigger_are_gone(self) -> None:
        for gone in ("autoCompactTokens", "defaultAutoCompactTokens", "autoCompactIfNeeded",
                     "dunebot.autoCompactTokens", "reactToContextUsage"):
            self.assertNotIn(gone, APP, gone)
        self.assertNotIn("autoCompact", CLIENT)

    def test_manual_compaction_is_still_here(self) -> None:
        # The verb, the daemon's own route, and the notice are untouched.
        self.assertIn("public func compressNow() async", APP)
        self.assertIn("events.compressConversation(bot: bot)", APP)
        self.assertIn('compactionNotice = "conversation compacted"', APP)
        self.assertIn("private func finishCompaction()", APP)

    def test_a_failure_is_visible_in_the_header(self) -> None:
        body = between("private func compressHostConversation(_ bot: BotID) async {",
                       "/// The running turn a second send")
        self.assertIn('compactionNotice = "could not compact', body,
                      "`lastSendError` is rendered nowhere; the notice is")

    def test_neither_settings_screen_offers_a_threshold(self) -> None:
        phone = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
        mac = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(encoding="utf-8")
        for source, name in ((phone, "phone"), (mac, "mac")):
            self.assertNotIn("autoCompact", source, name)
            self.assertNotIn("Auto-compact", source, name)
            self.assertNotIn("syncThreshold", source, name)
        # And the rest of both screens is still there.
        self.assertIn("Devices", phone)
        self.assertIn("Show reasoning", phone)
        self.assertIn("BotsSettingsTab", mac)
        self.assertIn("Show reasoning", mac)

    def test_the_doc_describes_the_host_as_the_compactor(self) -> None:
        doc = (ROOT / "docs" / "ENDLESS-CHAT.md").read_text(encoding="utf-8")
        # The doc may say the host owns it; it may not present a client threshold as a setting.
        self.assertNotIn("default 200_000", doc)
        self.assertIn("The host owns it.", doc)
        self.assertIn("no client-side threshold", doc)
        self.assertIn("Compact now", doc)


class AChatPaintsBeforeTheHostAnswers(unittest.TestCase):
    def test_the_cache_is_read_before_the_host(self) -> None:
        body = APP[SELECT_AT:APP.index("/// Re-derive state after the app comes back", SELECT_AT)]
        self.assertLess(body.index("recentTranscripts[id]"), body.index("refreshHarnessTranscript"),
                        "the cached rows must be on screen before the host read starts")

    def test_the_host_still_wins(self) -> None:
        body = APP[SELECT_AT:APP.index("/// Re-derive state after the app comes back", SELECT_AT)]
        # The host's page replaces the cached paint when it arrives; it is not skipped.
        self.assertIn("_ = await refreshHarnessTranscript(bot)", body)
        self.assertIn("transcript = rows + pending", APP)

    def test_a_finished_turn_updates_the_cache(self) -> None:
        body = between("case .messageComplete(let session, let text):", "case .contextUsage(let session,")
        self.assertIn("remember(session, entries: transcript", body)
        self.assertIn("cacheTranscriptSoon(session)", body)

    def test_the_cache_is_memory_only(self) -> None:
        body = between("private var recentTranscripts", "/// Rows kept per session")
        for forbidden in ("UserDefaults", "FileManager", "defaults.set"):
            self.assertNotIn(forbidden, body,
                             "a stale transcript must not outlive the process — the host is the authority")

    def test_an_empty_transcript_is_not_cached_over_a_real_one(self) -> None:
        body = between("private func remember(", "\n    }")
        self.assertIn("guard !entries.isEmpty", body)


MAC_PANEL = (ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotPanel.swift").read_text(encoding="utf-8")
MAC_HEADER = (ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift").read_text(encoding="utf-8")
IOS_SCREEN = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(encoding="utf-8")
# The chat's verbs are a page swiped in from the trailing edge now, not a bar menu.
IOS_VERBS = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift").read_text(encoding="utf-8")
CLIENT = ((ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
          + (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8"))


class ACompactionSaysItIsRunning(unittest.TestCase):
    """The verb works — it is the *silence* that made it a dead button.

    Measured on the live bridge: `session.compress` answered `ok` after **74 s** and **163 s** on two
    real runs, and for every one of those seconds neither app drew anything at all. The button was
    reported broken twice; the requests had reached the host and succeeded both times.
    """

    def test_the_mac_says_it_on_the_bots_face_at_every_width(self) -> None:
        # The face is inside the pill and the pill is never dropped, so a compaction shows at any
        # width — as `working`, which is what a compaction is: a turn the host is running.
        self.assertIn("BotActivityHost(store: model.botActivityStore, botID: bot.id)", MAC_HEADER)
        self.assertNotIn('StatusChip("compacting', MAC_HEADER)
        # The one place that turns `isCompressing` into a face: the model's own resync, so both
        # shells get it and neither re-derives it.
        sync = APP.split("private func syncActivityWithRunState", 1)[1].split("\n    }", 1)[0]
        self.assertIn("isCompressing", sync)
        self.assertIn("setStreaming(", sync)

    def test_the_outcome_is_not_hidden_behind_a_breakpoint(self) -> None:
        self.assertNotIn("width >= ChipBreakpoint.notice", MAC_HEADER,
                         "the compaction note is evidence the verb ran; it must not be width-gated")

    def test_the_phone_says_so_in_the_strip_that_stays_on_screen(self) -> None:
        self.assertIn('StatusChip("compacting…"', IOS_SCREEN)
        self.assertIn("compactingChip", IOS_SCREEN)

    def test_both_surfaces_keep_the_verb_and_disable_it_while_it_runs(self) -> None:
        self.assertIn('model.isCompressing ? "Compacting…"', MAC_PANEL,
                      "mac: the row must not vanish mid-compaction")
        self.assertIn("model.isCompressing)", MAC_PANEL, "mac: it must not be tappable twice")
        # The phone's page no longer carries the verb at all: compaction is automatic there, and a
        # row for it on a page of things you do to a chat read as one more thing to press.
        self.assertNotIn('"Compact"', IOS_VERBS)
        self.assertIn("isCompressing: model.isCompressing", IOS_SCREEN,
                      "the page still receives the running state, for its own quiet reporting")

    def test_the_phone_verb_is_not_gated_on_a_session_id_it_learns_late(self) -> None:
        # Nothing on the page is gated on the session id the chat learns late.
        self.assertNotIn("sessionID", IOS_VERBS,
                         "the drawer must not be gated on an id the chat learns late")


if __name__ == "__main__":
    unittest.main()
