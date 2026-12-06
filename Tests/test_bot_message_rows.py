"""One bot speaking to another is its own row, in both chats.

Reported: Aria → Cody was carried out over the API and neither chat drew a row — the only trace was
the labelled sentence inside the transcript (`Assistant (cody) → Ops: …`), so the owner had to ask a
bot whether anything had arrived.

The host stores the exchange on **both** sides (`bot_message.rs` → `Store::append_bot_message`) and
answers it on the transcript route and the event stream; the clients draw it from the participants
rather than by parsing the label. This file pins the wiring. The storage itself is held by the Rust
tests beside it (`an_exchange_is_a_row_in_both_transcripts`, `an_owner_message_carries_no_participants`
in `duned/src/bot_message.rs`).
"""

from __future__ import annotations

import unittest
from pathlib import Path

from _daemon import DAEMON

ROOT = Path(__file__).resolve().parents[1]
STORE = (DAEMON / "src" / "store.rs").read_text(encoding="utf-8")
MESSAGE = (DAEMON / "src" / "bot_message.rs").read_text(encoding="utf-8")
TURN = (DAEMON / "src" / "harness_turn.rs").read_text(encoding="utf-8")
WEB = (DAEMON / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
CSS = (DAEMON / "assets" / "web" / "app.css").read_text(encoding="utf-8")

KIT_CLIENT = (ROOT / "Sources" / "DuneKit" / "ClientModels.swift").read_text(encoding="utf-8")
KIT_EVENTS = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
KIT_CACHE = (ROOT / "Sources" / "DuneKit" / "CacheModels.swift").read_text(encoding="utf-8")
KIT_LABEL = (ROOT / "Sources" / "DuneKit" / "BotSearch.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
SHARED = (ROOT / "Sources" / "DuneUI" / "BotMessageRow.swift").read_text(encoding="utf-8")
MAC_ROW = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptRowView.swift").read_text(encoding="utf-8")
IOS_ROW = (ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    return source.split(start, 1)[1].split(end, 1)[0]


class TheHostStoresBothSides(unittest.TestCase):
    def test_a_transcript_row_can_be_a_bot_message(self) -> None:
        self.assertIn('pub const KIND_BOT_MESSAGE: &str = "bot-message"', STORE)
        self.assertIn('pub const KIND_CHAT: &str = "chat"', STORE)
        for column in ("kind", "bot_from", "bot_to", "bot_direction", "bot_text", "bot_reply"):
            self.assertIn(column, STORE, f"the row carries `{column}`")
        # Additive: the column's default keeps every older row an ordinary chat row.
        self.assertIn("ADD COLUMN kind TEXT NOT NULL DEFAULT 'chat'", STORE)

    def test_the_exchange_is_written_to_both_transcripts(self) -> None:
        outgoing = block(MESSAGE, "fn write_outgoing_exchange(", "/// `POST /v1/bots/{profile}/message`")
        self.assertIn('"out"', outgoing, "the sender's row")
        self.assertIn("sender_bot", outgoing)
        self.assertIn("reply", outgoing, "the reply rides on the sender's row")
        # Two profiles or nothing: a cron job has no chat to draw an exchange in.
        self.assertIn("let Some(sender_bot) = sender_profile else { return };", outgoing)
        # The receiver's row is written by the harness branch, before the turn.
        self.assertIn('"in"', block(MESSAGE, "async fn run_harness_message", "let forwarded ="))
        # Both deliveries call it.
        self.assertIn("write_outgoing_exchange(", block(MESSAGE, "async fn run_harness_message", "/// The ask route"))
        self.assertIn("write_outgoing_exchange(", block(MESSAGE, "async fn run_harness_ask", "/// The sender's copy"))

    def test_the_label_stays_inside_the_agent_visible_payload(self) -> None:
        # The receiver's agent still reads a normal user row: the label is the content, and the bare
        # words are the `bot_text` beside it.
        body = block(MESSAGE, "fn write_outgoing_exchange(", "/// `POST /v1/bots/{profile}/message`")
        self.assertIn("label(sender, target, text, Some(sender_bot))", body)
        self.assertIn("text", body)
        plan = block(MESSAGE, "let mut message =", "Ok(MessagePlan {")
        self.assertIn("label(sender, profile, text, sender_profile.as_deref())", plan,
                      "the submitted message is unchanged: the harness reads the label")

    def test_the_routes_answer_the_participants(self) -> None:
        answer = block(TURN, "pub(crate) fn message_json(", "/// Publish a stored bot-message row")
        self.assertIn('"kind": row.kind', answer)
        self.assertIn('out["bot_message"]', answer)
        for field in ('"from"', '"to"', '"direction"', '"text"', '"reply"'):
            self.assertIn(field, answer)
        # The event stream draws it too, so an open chat needs no re-read.
        self.assertIn('hub().publish(bot, "bot.message"', TURN)
        self.assertIn("fn publish_bot_message(", TURN)


class TheWebDrawsTheRow(unittest.TestCase):
    def test_the_conversation_renderer_branches_on_the_kind(self) -> None:
        self.assertIn("row.kind == crate::store::KIND_BOT_MESSAGE", WEB)
        self.assertIn("(bot_message_markup(&row, &faces))", WEB)

    def test_the_row_draws_the_other_bot_and_the_direction(self) -> None:
        markup = block(WEB, "fn bot_message_markup(", "/// One message, as the Mac draws it.")
        self.assertIn("face::markup(&other", markup, "the other bot's avatar")
        self.assertIn('" → "', markup, "one line naming the direction")
        self.assertIn("markdown::render(&text)", markup, "the bare words, not the label")
        self.assertIn("bot_reply", markup, "the answer, on the sender's copy")
        # Not a card, and not the owner's bubble: its own class, on the reading column.
        self.assertIn('class="body bot-body"', markup)
        self.assertNotIn("bubble", markup)

    def test_it_looks_like_its_own_row(self) -> None:
        self.assertIn(".msg.bot-msg", CSS)
        self.assertIn(".bot-route", CSS)


class TheClientsDrawTheRow(unittest.TestCase):
    def test_the_entry_carries_the_participants(self) -> None:
        self.assertIn("public struct BotMessage: Hashable, Sendable", KIT_CLIENT)
        self.assertIn("public let botMessage: BotMessage?", KIT_CLIENT)
        for field in ("let from: String", "let to: String", "let direction: String",
                      "let reply: String?"):
            self.assertIn(field, KIT_CLIENT)

    def test_the_transcript_route_is_decoded(self) -> None:
        self.assertIn("botMessage: Self.botMessage(row[", KIT_EVENTS)
        self.assertIn("static func botMessage(_ value: Any?)", KIT_EVENTS)
        # And the live frame, so an open chat draws the row it just stored.
        self.assertIn('case "bot.message"', KIT_EVENTS)
        self.assertIn("case botMessage(session: SessionID, entry: TranscriptEntry)", KIT_CLIENT)

    def test_the_row_is_drawn_from_the_participants_not_the_label(self) -> None:
        # `harnessEntry` draws the bare words and carries the participants.
        entry = block(MODEL, "static func harnessEntry(_ row: HarnessTranscriptRow)", "/// Say what the host did")
        self.assertIn("if let bot = row.botMessage {", entry)
        self.assertIn("text: bot.text", entry)
        self.assertIn("botMessage: bot", entry)

    def test_both_shells_use_the_shared_row(self) -> None:
        for name, source in (("macOS", MAC_ROW), ("iOS", IOS_ROW)):
            with self.subTest(platform=name):
                self.assertIn("BotMessageRow(", source)
                self.assertIn("label: label", source)
                self.assertIn("peer:", source)
                self.assertIn("reply: replyBody(of: label)", source)
                self.assertIn("words: AnyView(", source)
        # The shared view is the one that knows the drawing, and it is shared, not per shell.
        for token in ("public struct BotMessageRow: View", "BotAvatarView(identity: peer",
                      "Text(label.route)", "label.targetLabel) answered"):
            self.assertIn(token, SHARED)

    def test_the_sender_copy_is_drawn_rather_than_parsed_only(self) -> None:
        # An outgoing row is an `assistant` row, so it must be recognised before the role switch —
        # otherwise the sender's chat draws it as this bot's answer.
        for name, source in (("macOS", MAC_ROW), ("iOS", IOS_ROW)):
            with self.subTest(platform=name):
                self.assertLess(source.index("if let bot = entry.botMessage"),
                                source.index("switch entry.role"))

    def test_the_cache_keeps_the_participants(self) -> None:
        self.assertIn("public struct CachedBotMessage", KIT_CACHE)
        self.assertIn("botMessage: bot?.message", KIT_CACHE)


if __name__ == "__main__":
    unittest.main()
