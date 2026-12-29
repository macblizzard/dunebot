"""Mark all as read: one act for the whole list, and a mark the host cannot outrun.

Opening a chat reads it. Nine badged bots and two badged rooms used to mean nine and two openings to
clear dots the person had no intention of reading.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
MAC_SIDEBAR = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift").read_text(encoding="utf-8")
MAC_PANEL = (ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotPanel.swift").read_text(encoding="utf-8")
MAC_HEADER = (ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift").read_text(encoding="utf-8")
IOS_LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")
IOS_CHAT = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(encoding="utf-8")
# The chat's verbs moved from a bar menu into the page swiped in from the trailing edge.
IOS_CHAT_VERBS = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift").read_text(encoding="utf-8")


class MarkAllRead(unittest.TestCase):
    def setUp(self) -> None:
        self.body = MODEL.split("public func markAllRead(at date: Date = Date())", 1)[1].split("\n    }", 1)[0]

    def test_every_badge_is_cleared(self) -> None:
        self.assertIn("unreadBots.remove(id)", self.body)
        self.assertIn("unreadCounts[id] = nil", self.body)
        self.assertIn("harnessUnread[id] = nil", self.body)
        self.assertIn("let coveredRooms = roomCountedSeq", self.body)
        self.assertIn("roomCountedSeq = roomCountedSeq.filter", self.body)

    def test_the_mark_is_written_so_the_dot_cannot_come_back(self) -> None:
        # The mark is the host's newest message for that bot when the sweep knows one: every
        # comparison is against host timestamps, so a device clock running fast would otherwise
        # place the mark in the host's future and silence that bot for good.
        self.assertIn("if let stamp = hostActivityStamp(id)", self.body)
        self.assertIn("markRead(id, at: stamp)", self.body)
        self.assertNotIn("hostActivityStamp(id) ?? date", self.body,
                         "no device-clock fallback: missing host watermark uses a pending-clear intent")
        self.assertIn("pendingClearBots.insert(id)", self.body)
        self.assertIn("savePendingClears()", self.body)

    def test_rooms_are_marked_to_their_own_latest_seq(self) -> None:
        self.assertIn("markRoomRead(room.id, seq: covered)", self.body)
        self.assertNotIn("Int.max", self.body,
                         "a mark past the host's counter would hide the room's next message for good")

    def test_the_item_knows_when_it_would_do_nothing(self) -> None:
        self.assertIn("public var hasAnyUnread: Bool", MODEL)
        body = MODEL.split("public var hasAnyUnread", 1)[1].split("// MARK:", 1)[0]
        self.assertIn("unreadCounts.values.contains(where: { $0 > 0 })", body)
        self.assertIn("roomUnreadCounts.values.contains(where: { $0 > 0 })", body)
        self.assertNotIn("unreadCounts.isEmpty", body, "zero-valued entries must not enable Mark all")

    def test_the_verb_is_in_the_menus_and_phone_notifications_drawer(self) -> None:
        # Not the phone's chat page: it was a row there and it is gone, because the unread sweep
        # runs on the host and a chat is not the place to manage other chats. On the phone the
        # verb lives in the bell/notifications drawer, not the + menu.
        for name, text in (("Mac sidebar", MAC_SIDEBAR), ("Mac bot panel", MAC_PANEL)):
            self.assertIn("Mark all as read", text, f"{name} menu is missing the verb")
            self.assertIn("markAllRead()", text, f"{name} menu does not call the model")
        inbox = (ROOT / "Sources/DuneUI/WaitingBotsInbox.swift").read_text(encoding="utf-8")
        self.assertIn("Mark all as read", inbox, "the shared notifications drawer lost the verb")
        self.assertIn("onMarkAllRead", inbox)
        self.assertIn("canMarkAllRead", inbox)
        self.assertIn(".disabled(!canMarkAllRead)", inbox)
        self.assertIn("onMarkAllRead: { model.markAllRead() }", IOS_LIST)
        self.assertIn("canMarkAllRead: model.hasAnyUnread", IOS_LIST)
        self.assertNotIn("Label(\"Mark all as read\", systemImage: \"checkmark.circle\")", IOS_LIST,
                         "mark-all must not be duplicated in the + menu")
        self.assertNotIn("Mark all as read", IOS_CHAT_VERBS)
        # A disabled state, so the item never promises a no-op. The Mac sidebar is an `NSMenu` item
        # (AppKit has no SwiftUI `.disabled`), so its flag is `isEnabled`.
        self.assertIn("read.isEnabled = hasUnread", MAC_SIDEBAR)
        self.assertIn("menu(showsHidden: showsHiddenBots, hasUnread: store.model.hasAnyUnread)",
                      MAC_SIDEBAR)
        # The Mac's panel row is a `row(...)` with the flag, so the disabled state is a parameter.
        self.assertIn("isDisabled: !model.hasAnyUnread", MAC_PANEL)



if __name__ == "__main__":
    unittest.main()
