"""A room turn speaks in a conversation of its own, never in the bot's direct chat.

The owner's report, after group chats started working on a direct host: a line a bot wrote in a
group chat also appeared in that bot's direct chat. `rooms_host::ask_member` called
`harness_turn::fire_routine_turn`, which speaks in `store.conversation_ensure(bot)` — the bot's
chat conversation, the exact transcript the apps open.

The fix is a conversation per `(room, member)`, written archived so the partial unique index on the
current conversation can never let it take that slot, and every transcript reader joins on
`archived = 0` so the room's words never page into the chat.

These guards read the Rust sources (Swift and a live host are not on every machine that runs this
suite) and pin the three things that would silently bring the bug back:

* `ask_member` asks `fire_room_turn`, not `fire_routine_turn`;
* `fire_room_turn` takes its conversation from the caller and never re-resolves one by bot;
* the room's conversation is stored `archived = 1`, and the bot's archive list leaves it out.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ROOMS_HOST = ROOT / "duned" / "src" / "rooms_host.rs"
HARNESS_TURN = ROOT / "duned" / "src" / "harness_turn.rs"
STORE = ROOT / "duned" / "src" / "store.rs"


def body_of(source: str, header: str) -> str:
    """The brace-balanced body of one Rust function, starting at `header`.

    A split on the next `fn` would swallow the following function, which is where the call being
    guarded against usually lives — so the braces are counted instead.
    """
    start = source.index(header)
    brace = source.index("{", start)
    depth = 0
    for index in range(brace, len(source)):
        if source[index] == "{":
            depth += 1
        elif source[index] == "}":
            depth -= 1
            if depth == 0:
                return source[brace : index + 1]
    raise AssertionError(f"unbalanced braces after {header!r}")


class RoomTurnIsolation(unittest.TestCase):
    def setUp(self) -> None:
        self.rooms_host = ROOMS_HOST.read_text(encoding="utf-8")
        self.harness_turn = HARNESS_TURN.read_text(encoding="utf-8")
        self.store = STORE.read_text(encoding="utf-8")

    def test_ask_member_fires_a_room_turn_in_the_rooms_conversation(self) -> None:
        body = body_of(self.rooms_host, "async fn ask_member(")
        self.assertNotIn(
            "fire_routine_turn",
            body,
            "ask_member must not fire a routine turn: that speaks in the bot's chat conversation",
        )
        self.assertIn("fire_room_turn(", body, "a room's line goes through the room turn")
        self.assertIn(
            "room_conversation_ensure(",
            body,
            "the conversation is resolved per (room, member), not per bot",
        )

    def test_the_room_turn_never_resolves_a_conversation_by_bot(self) -> None:
        body = body_of(self.harness_turn, "async fn fire_room_turn(")
        self.assertNotIn(
            "conversation_ensure",
            body,
            "fire_room_turn takes the conversation it was given; asking the store again could "
            "only hand it the bot's current chat",
        )
        self.assertIn(
            "&conversation.id",
            body,
            "the room's conversation id is what the turn is claimed and spawned under",
        )
        self.assertIn("claim_and_spawn(", body, "the same claim/spawn a routine uses, not a copy")

    def test_a_room_conversation_is_never_the_current_one(self) -> None:
        ensure = body_of(self.store, "fn room_conversation_ensure(")
        self.assertIn(
            "VALUES (?1, ?2, NULL, 1, 1, NULL, NULL",
            ensure,
            "the row is inserted hidden and archived: archived is what keeps it out of the "
            "partial unique index on the current conversation",
        )
        self.assertIn("room_conversations", ensure, "the mapping is recorded beside the row")
        schema_start = self.store.index("const SCHEMA_V6")
        schema = self.store[schema_start : self.store.index('";', schema_start)]
        self.assertIn("room_conversations", schema)
        self.assertIn("PRIMARY KEY (room_id, bot)", schema, "one conversation per room and member")

    def test_the_bots_archive_list_leaves_room_conversations_out(self) -> None:
        body = body_of(self.store, "pub fn conversation_archived(")
        self.assertIn(
            "NOT EXISTS (SELECT 1 FROM room_conversations",
            body,
            "a room's context is not one of the owner's archived conversations",
        )


if __name__ == "__main__":
    unittest.main()
