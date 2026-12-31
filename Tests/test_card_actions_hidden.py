"""A card tap is a control, not a chat message.

The chosen option's text (``APPROVE c-…``) reaches the bot as the turn's prompt, so the bot acts
on it, but it is never drawn as a user bubble: not optimistically by the app, and not from the
host transcript afterwards (the daemon stores that row with kind ``card``, which every shown
transcript filter leaves out, the same way a routine prompt is hidden).
"""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class CardActionsStayOutOfTheChatTests(unittest.TestCase):
    def test_both_transcripts_mark_a_card_tap_silent(self) -> None:
        for rel in ("Apps/DuneMobile/Views/MobileTranscript.swift",
                    "Apps/DuneMac/Conversation/TranscriptRowView.swift"):
            source = read(rel)
            choose = source[source.index("private func choose(_ action: Card.Action"):]
            self.assertIn("NotificationCenter.default.post(name: .genUICardSend", choose, rel)
            self.assertIn('userInfo: ["text": action.send, "silent": true, "bot"', choose, rel)

    def test_both_apps_send_a_silent_card_action_through_the_model_path(self) -> None:
        phone = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        self.assertIn('note.userInfo?["silent"] as? Bool == true', phone)
        self.assertIn("await model.sendCardAction(text)", phone)
        mac = read("Apps/DuneMac/Workspace/WorkspaceRoot.swift")
        self.assertIn('note.userInfo?["silent"] as? Bool == true', mac)
        self.assertIn("await store.model.sendCardAction(text)", mac)
        # Genui board buttons still send ordinary visible messages.
        self.assertIn("for: .genUICardSend", phone)
        self.assertIn("for: .genUICardSend", mac)

    def test_the_model_draws_no_optimistic_bubble_for_a_card_action(self) -> None:
        model = read("Sources/DuneAppKit/AppModel.swift")
        self.assertIn("let cardAction = sendingCardAction", model)
        self.assertIn("if !cardAction {", model)
        self.assertIn("transcript.append(TranscriptEntry(id: optimisticID, role: .user, text: bubbleText,", model)
        # A failed card action never puts its words into the composer.
        self.assertIn("guard !cardAction, !text.isEmpty, storageScope == originScope", model)
        self.assertIn("public func sendCardAction(_ text: String) async", model)
        submit = model[model.index("private func submitTurn(sid: SessionID, text: String) async throws"):]
        self.assertIn("let card = sendingCardAction", submit)
        self.assertIn('_ = try await events.send(bot: bot, text: text, card: true)', submit)
        self.assertIn("_ = try await events.send(bot: bot, text: text)", submit)

    def test_the_client_sends_the_card_flag_on_the_wire(self) -> None:
        wire = read("Sources/DuneKit/BotEventsClient.swift")
        self.assertIn("public func send(bot: String, text: String, card: Bool = false)", wire)
        self.assertIn('if card { body["card"] = true }', wire)
        self.assertIn("public func steerCard(bot: String, turnID: String, text: String) async throws -> HostSteerAck", wire)
        self.assertIn('body: ["text": body, "card": true]', wire)

    def test_the_host_stores_a_card_action_as_a_hidden_kind(self) -> None:
        store = read("duned/src/store.rs")
        self.assertIn('pub const KIND_CARD: &str = "card";', store)
        self.assertNotIn("m.kind != '{KIND_ROUTINE}'", store)
        self.assertEqual(store.count("m.kind NOT IN ('{KIND_ROUTINE}', '{KIND_CARD}')"), 4)
        turn = read("duned/src/harness_turn.rs")
        self.assertIn('let card = value.get("card").and_then(Value::as_bool).unwrap_or(false);', turn)
        self.assertIn("} else if input.card {\n            crate::store::KIND_CARD", turn)
        self.assertIn("a_card_action_is_tagged_and_left_out_of_the_transcript", turn)
        self.assertIn("card: bool,", turn)


if __name__ == "__main__":
    unittest.main()
