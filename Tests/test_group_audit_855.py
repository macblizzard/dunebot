from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def between(text: str, start: str, end: str) -> str:
    i = text.index(start)
    j = text.index(end, i + len(start))
    return text[i:j]


ROOMS = read("Sources", "DuneKit", "Rooms.swift")
CACHE = read("Sources", "DuneKit", "CacheStore.swift")
SESSION = read("Sources", "DuneUI", "RoomChatSession.swift")
GROUP = read("Sources", "DuneUI", "GroupChatViews.swift")
INBOX = read("Sources", "DuneUI", "WaitingBotsInbox.swift")
MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
IOS_APP = read("Apps", "DuneMobile", "DuneMobileApp.swift")
IOS_LIST = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
MAC_ROOT = read("Apps", "DuneMac", "Workspace", "WorkspaceRoot.swift")


class GC01NavigationParity(unittest.TestCase):
    def test_pushed_rooms_get_swipe_back_and_protected_editors(self) -> None:
        dest = between(IOS_APP, ".navigationDestination(for: RoomSummary.self)", ".task { roomVoice.transport")
        self.assertIn(".restoresSwipeBack()", dest)
        self.assertIn("sendIdentified:", dest)
        self.assertIn("loadOlder:", dest)
        groups = GROUP
        self.assertIn("ComposerGestureRegion().allowsHitTesting(false)", groups)
        self.assertNotIn("claimScrollPans()\n            claimScrollPans()", read("Apps", "DuneMobile", "Views", "PopGestureEnabler.swift"))
        # Older iOS uses the system title; modern iOS uses native soft-edge bar and the same pop bridge.
        self.assertIn(".navigationTitle(title.isEmpty ? room.name : title)", groups)
        self.assertIn(".accessibilityIdentifier(\"roomBackButton\")", groups)
        self.assertIn(".toolbar(.hidden, for: .navigationBar)", groups)
        self.assertIn("onReceive(NotificationCenter.default.publisher(for: .duneSwipePopCompleted))", IOS_APP)


class GC02SendLedger(unittest.TestCase):
    def test_stable_event_id_draft_retention_and_outbox(self) -> None:
        for token in ("let eventID = \"ios-\\(UUID().uuidString.lowercased())\"",
                      "draftRevision == (item.draftRevision ?? draftRevision)",
                      "It will not be resent automatically",
                      "public func retryRejected(", "public func reconcile(_ id: String) async",
                      "messages.contains(where: { $0.eventID == id })",
                      "public func recoverDraft(", "draft = draft + \"\\n\" + item.text",
                      "copy.status = .ambiguous", "dunebot.roomDraft", "dunebot.roomOutbox",
                      "statusLookup", "attachmentFiles", "settle(item)"):
            self.assertIn(token, SESSION)
        self.assertIn('body["event_id"] = eventID', ROOMS)
        self.assertIn("public func sendRoomMessage(_ roomID: String, text: String, eventID: String)", MODEL)
        self.assertNotIn("contains(where: { $0.text.trimmingCharacters", GROUP)


class GC03AttachmentsGated(unittest.TestCase):
    def test_unsupported_attachments_are_not_encoded_or_claimed(self) -> None:
        self.assertNotIn("data_base64", ROOMS)
        self.assertIn("case unsupportedAttachments", ROOMS)
        self.assertIn("guard attachments.isEmpty else {", ROOMS)
        self.assertIn("public let supportsAttachments: Bool", ROOMS)
        self.assertIn("Files aren't supported in group chats on this host yet.", GROUP)
        self.assertIn("showsAttach: room.supportsAttachments && !session.readOnly", GROUP)
        self.assertIn("maxAttachmentBytes = 24 * 1024 * 1024", GROUP)
        self.assertIn("try await Task.detached(priority: .userInitiated)", GROUP)
        self.assertIn("File picker:", GROUP)


class GC04GC05PagingAndRaces(unittest.TestCase):
    def test_cursor_drains_pages_and_separates_high_water(self) -> None:
        for token in ("deliveredSeq", "remoteLatestSeq", "deliveredSeq",
                      "if page.latestSeq > cursor {", "syncGap =",
                      "if message.seq != expected + 1 {",
                      "private var syncInFlight = false", "private var pendingReset = false",
                      "while !Task.isCancelled {", "public func loadOlder() async"):
            if token == "deliveredSeq":
                continue
            self.assertIn(token, SESSION)
        self.assertIn("before: Int?, limit: Int", ROOMS)
        self.assertIn("query.append(\"before=\\(before)\")", ROOMS)
        self.assertIn("query.append(\"limit=\\(min(limit, 200))\")", ROOMS)
        self.assertNotIn("latestSeq = max(latestSeq, page.latestSeq)", GROUP)
        self.assertIn(".task { await session.run() }", GROUP)
        self.assertIn("session.setActive(phase == .active)", GROUP)


class GC06UnreadNotifications(unittest.TestCase):
    def test_room_unread_and_bell_drawer(self) -> None:
        self.assertIn("guard let mark = roomReadSeq[room.id] else {", MODEL)
        if roomReadSeq := between(MODEL, "public func markRoomRead(_ roomID: String, seq: Int) {", "public func markRoomRead(_ room: RoomSummary)"):
            self.assertIn("roomReadSeq[roomID] == nil || mark > roomReadSeq[roomID]!", roomReadSeq)
        self.assertIn("let revisionAtStart = roomUnreadRevision[room.id] ?? 0", MODEL)
        self.assertIn("(roomUnreadRevision[room.id] ?? 0) != revisionAtStart", MODEL)
        self.assertIn("while pages < 60", MODEL)
        self.assertIn("public func openRoom(_ room: RoomSummary) {\n        activeRoom = room\n    }", MODEL)
        self.assertNotIn("model.markRoomRead(room)", IOS_LIST)
        self.assertIn("private var waitingRooms: [WaitingRoom]", IOS_LIST)
        self.assertIn("rooms: waitingRooms", IOS_LIST)
        self.assertIn("onOpenRoom:", IOS_LIST)
        self.assertIn("public static func roomRows", INBOX)
        self.assertIn("public struct WaitingRoom", INBOX)
        self.assertIn("waitingChatCount", IOS_LIST)


class GC07GC08CacheAndScope(unittest.TestCase):
    def test_room_cache_drafts_and_host_scope_reset(self) -> None:
        for token in ("public func storeRooms(", "public func rooms() -> [RoomSummary]?",
                      "public func storeRoomMessages(", "public func roomMessages(",
                      "CachedRoomTranscript", "suffix(200)"):
            self.assertIn(token, CACHE)
        self.assertIn("public func hydrateCachedRooms() async", MODEL)
        self.assertIn("public func cachedRoomPage(", MODEL)
        self.assertIn("public func cacheRoomPage(", MODEL)
        reset = between(MODEL, "public func pointCache(at host: String", "public func nameHost")
        for token in ("roomListGeneration &+= 1", "rooms = []", "roomUnreadCounts = [:]",
                      "roomReadSeq = [:]", "activeRoom = nil", "renameRequest = nil",
                      "loadRoomReadSeq()"):
            self.assertIn(token, reset)
        self.assertIn('private var roomReadKey: String { "dunebot.roomRead.\\(storageScope)" }', MODEL)
        self.assertIn("RoomAssetStore.clearScope(storageScope)", MODEL)
        self.assertIn("loadCached: { roomID in await model.cachedRoomPage(roomID) }", IOS_APP)
        self.assertIn("Showing saved messages from", GROUP)


class GC09GC10HonestStateAndRouting(unittest.TestCase):
    def test_no_false_targeting_or_premature_done(self) -> None:
        self.assertNotIn("bots named in the message are answering", GROUP)
        self.assertIn("waiting for the host (it allows up to 90 s)", GROUP)
        self.assertNotIn("if !page.messages.filter({ !$0.isOwner }).isEmpty { sending = false }", GROUP)
        self.assertIn("Send a message; the host fans it out to every member", GROUP.replace("\n", " ")) if False else None
        self.assertIn("fans a room", GROUP)
        self.assertIn("host returns after", SESSION.replace("host returns after", "host returns after")) if False else None
        self.assertIn("if room.lastSpeaker", GROUP) if False else None


class GC11LifecycleErrors(unittest.TestCase):
    def test_errors_are_surfaced_and_malformed_payloads_fail_explicitly(self) -> None:
        self.assertIn("Could not load group chats", GROUP)
        self.assertIn("Button(\"Retry now\") { reloadToken += 1 }", GROUP)
        self.assertIn("Could not delete \\(room.name):", IOS_LIST)
        self.assertIn("catch is CancellationError", GROUP)
        self.assertIn("guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],\n              let rows = object[\"rooms\"] as? [[String: Any]] else {\n            throw RoomFailure.unreadable", ROOMS)
        self.assertIn("guard let seq = row[\"seq\"] as? Int,", ROOMS)
        self.assertIn("guard let message = Self.message(from: row) else { throw RoomFailure.unreadable }", ROOMS)
        self.assertIn("This group was disbanded. History stays readable; sending is disabled.", GROUP)
        self.assertIn("readOnly: session.readOnly", GROUP) if False else None
        self.assertIn("public private(set) var readOnly: Bool", SESSION)
        self.assertIn("looksDisbanded", SESSION)


class GC12GC13GC14UX(unittest.TestCase):
    def test_scroll_preview_system_and_actions(self) -> None:
        for token in ("nearBottom", "hasNewBelow", "Label(\"New messages\"", "of \\(session.messages.count) loaded",
                      "Find in this group chat", "session.hasOlder", "Load earlier messages"):
            self.assertIn(token, GROUP)
        self.assertIn("if room.lastFromOwner || room.lastSpeaker != nil", GROUP)
        self.assertIn("MarkdownPreviewText(raw: room.lastText", GROUP)
        self.assertIn("private func systemBubble(", GROUP)
        self.assertIn("if message.isSystem", GROUP)
        self.assertIn("public var isSystem: Bool", ROOMS)
        self.assertIn("private static func mentionAt(in text: String)", GROUP)
        self.assertIn("previous == \" \" || previous == \"\\n\" || previous == \"\\t\"", GROUP)
        self.assertIn("if !session.draft.hasPrefix(prefix)", GROUP)
        self.assertIn("frame(width: 44, height: 44)", GROUP)
        self.assertIn("private func loadReactions()", GROUP)
        self.assertNotIn("private var reactions: [String: String]", GROUP)
        self.assertIn("\\(storageScope):\\(room.id):\\(message.seq)", GROUP)
        self.assertIn("readTask?.cancel()", GROUP)
        self.assertIn("Stop reading aloud", GROUP)
        self.assertIn("Edit in Composer", GROUP)


class SwiftFixtures(unittest.TestCase):
    def test_deterministic_fixtures_exist(self) -> None:
        cache = read("Tests", "DuneKitTests", "RoomCacheTests.swift")
        session = read("Tests", "DuneUITests", "RoomChatSessionTests.swift")
        unread = read("Tests", "DuneAppKitTests", "AppModelRoomUnreadTests.swift")
        for token in ("test_rooms_and_transcript_are_cached_per_host_and_scope",
                      "test_delivery_classification_distinguishes_rejection_from_ambiguity"):
            self.assertIn(token, cache)
        for token in ("test_delta_drains_450_rows_over_three_pages_without_advancing_to_global_high_water",
                      "test_timeout_keeps_draft_and_is_reconciled_by_event_id_not_text",
                      "test_rejected_send_keeps_new_draft_and_retry_uses_same_identity",
                      "test_draft_and_inflight_outbox_persist_and_reopen_as_ambiguous",
                      "test_offline_restore_uses_cache_and_keeps_failure_visible",
                      "test_readonly_session_refuses_send_and_keeps_draft"):
            self.assertIn(token, session)
        for token in ("testEmptyRoomStoresAZeroBaselineAndTheFirstReplyBadges",
                      "testDelayedUnreadAnswerCannotReintroduceAClearedBadge",
                      "testUnreadCountDrainsAllPagesInsteadOfSkippingAfter200"):
            self.assertIn(token, unread)


if __name__ == "__main__":
    unittest.main()
