import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text()
STORE = (ROOT / "Sources/DuneAppKit/BotActivityStore.swift").read_text()
COORDINATOR = (ROOT / "Apps/DuneMobile/Views/LiveActivityCoordinator.swift").read_text()
PETS = (ROOT / "Apps/DuneMac/Pets/DesktopPetController.swift").read_text()

UI_FILES = {
    "iPhone conversation": "Apps/DuneMobile/Views/ConversationScreen.swift",
    "iPhone bot list": "Apps/DuneMobile/Views/BotListScreen.swift",
    "iPhone transcript row": "Apps/DuneMobile/Chat/ChatRowView.swift",
    "Mac transcript": "Apps/DuneMac/Conversation/TranscriptScroll.swift",
    "Mac sidebar": "Apps/DuneMac/Sidebar/SidebarBotList.swift",
    "Mac bot panel": "Apps/DuneMac/Workspace/MacBotPanel.swift",
    "Mac header": "Apps/DuneMac/Conversation/ConversationHeader.swift",
    "Mac bot settings": "Apps/DuneMac/Views/MacBotSettingsSheet.swift",
}


class BotActivityIsolation(unittest.TestCase):
    def test_failed_send_rolls_back_only_its_own_running_marker(self) -> None:
        send = APP.split("public func send() async {", 1)[1].split("public func sendCardAction", 1)[0]
        start, failure = send.split("try await submitTurn(sid: sid, text: outgoing)")
        self.assertIn("markedRunning = runningSessions.insert(sid).inserted", start)
        rollback = failure.split("await steer(text, turnID: turn)", 1)[1].split("lastSendError =", 1)[0]
        self.assertIn("if markedRunning { runningSessions.remove(sid) }", rollback)
        self.assertIn("if !isMidTurn, selectedSessionID == sid { isStreaming = false }", rollback)


    def test_activity_is_not_published_through_app_model(self) -> None:
        self.assertNotIn("@Published public private(set) var botActivityTracker", APP)
        self.assertIn("public let botActivityStore = BotActivityStore()", APP)
        self.assertIn("private func updateActivity(for bot: BotID, _ update: (inout BotActivityTracker) -> Void)", APP)
        self.assertIn("botActivityStore.update(for: bot, update)", APP)

    def test_store_compares_full_state_before_publishing(self) -> None:
        self.assertIn("@Published public private(set) var tracker = BotActivityTracker()", STORE)
        self.assertIn("let before = tracker.state(for: botID)", STORE)
        self.assertIn("if next.state(for: botID) != before { tracker = next }", STORE)

    def test_ui_reads_activity_through_small_hosts(self) -> None:
        for name, relative in UI_FILES.items():
            source = (ROOT / relative).read_text()
            self.assertIn("BotActivityHost(store:", source, name)
            self.assertNotIn("model.activity(forBot:", source, name)
            self.assertNotIn("store.activity(for:", source, name)
            self.assertNotIn("model.turnClock(forBot:", source, name)

    def test_live_activity_and_pets_follow_the_store(self) -> None:
        self.assertIn("model.botActivityStore.trackerChanges", COORDINATOR)
        self.assertIn("store.model.botActivityStore.objectWillChange", PETS)
        self.assertIn("watchActivity()", PETS)
        self.assertNotIn("model.$botActivityTracker", COORDINATOR)


if __name__ == "__main__":
    unittest.main()
