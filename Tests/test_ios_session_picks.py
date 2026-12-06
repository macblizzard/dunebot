"""The phone's All Sessions sheet opens a conversation through the model, not a bare `select`.

`ConversationScreen.openConversation` asks `endlessSession(for:)`, which resolves the one transcript
the host keeps for the bot. The sheet's row therefore goes through `AppModel.openSession`, the door
that moves the screen and opens the bot's conversation in one step: a view must not switch the bot
itself and then leave the opener to run between the two halves.

The old hand-picked-session pin (`pinnedSessionPicks` written by the sheet and consumed by the
endless opener) belonged to the engine's multi-session All Sessions list; with one endless transcript
per bot there is no second session to pin, so that half is gone.
"""

from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parent.parent
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text()
LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text()


class TheSessionsSheetUsesTheModelsDoor(unittest.TestCase):
    def test_the_model_exposes_open_session_with_a_bot_id(self):
        self.assertRegex(MODEL, r"public func openSession\(_ id: SessionID, for botID: String\) async")

    def test_the_row_opens_through_the_model_not_a_bare_select(self):
        self.assertIn("await model.openSession(session.id, for: bot.id)", LIST)

    def test_the_old_known_gap_note_is_gone(self):
        self.assertNotIn("Known gap: `ConversationScreen.openConversation`", LIST)


if __name__ == "__main__":
    unittest.main()
