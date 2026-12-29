"""The owner's own message never badges, banners or shows on the Live Activity as news."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text(encoding="utf-8")
IOS_NOTIFY = (ROOT / "Apps/DuneMobile/App/ReplyNotifications.swift").read_text(encoding="utf-8")
COORDINATOR = (ROOT / "Apps/DuneMobile/Views/LiveActivityCoordinator.swift").read_text(encoding="utf-8")


class OwnMessagesAreNotNewsTests(unittest.TestCase):
    def test_roster_and_bridge_only_notify_for_assistant_rows(self) -> None:
        self.assertIn('if row.lastRole == "assistant", !pendingOld {\n                    noteRemoteActivity(for: row.id, at: at)', MODEL)
        self.assertIn('if preview.role == "assistant", !pendingOld {\n                        noteRemoteActivity(for: bot, at: at)', MODEL)
        self.assertIn('else if row.id == visibleBotID {\n                    markRead(row.id, at: at)', MODEL)
        self.assertIn('else if bot == visibleBotID {\n                        markRead(bot, at: at)', MODEL)

    def test_background_refresh_skips_user_role_previews(self) -> None:
        self.assertIn('guard preview.role == "assistant" else { continue }', IOS_NOTIFY)

    def test_live_activity_does_not_show_the_owner_request(self) -> None:
        self.assertIn('private func requestPreview() -> String {\n        ""\n    }', COORDINATOR)
        self.assertNotIn('currentTurnRequest ?? ""', COORDINATOR)


if __name__ == "__main__":
    unittest.main()
