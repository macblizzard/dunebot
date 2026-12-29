import XCTest
@testable import DuneKit

final class RoomCacheTests: XCTestCase {
    private func tempRoot() -> URL {
        URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("dunebot-room-cache-\(UUID().uuidString)", isDirectory: true)
    }

    private func room(_ id: String) -> RoomSummary {
        RoomSummary(id: id, name: "Group \(id)",
                    members: [RoomMemberSummary(profile: "a", handle: "a", displayName: "A"),
                              RoomMemberSummary(profile: "b", handle: "b", displayName: "B")],
                    latestSeq: 2, lastFromOwner: true, lastText: "hello",
                    supportsAttachments: false, disbanded: false)
    }

    private func message(_ seq: Int, system: Bool = false) -> RoomMessage {
        RoomMessage(seq: seq, eventID: "e-\(seq)", speaker: system ? "System" : "you",
                    isOwner: !system, actorKind: system ? .system : .owner, text: "line \(seq)")
    }

    func test_rooms_and_transcript_are_cached_per_host_and_scope() async {
        let root = tempRoot(); defer { try? FileManager.default.removeItem(at: root) }
        let a = DuneCacheStore(host: "origin-a", root: root)
        let b = DuneCacheStore(host: "origin-b", root: root)
        let storedRooms = await a.storeRooms([room("r1")])
        let storedMessages = await a.storeRoomMessages("r1", messages: [message(1), message(2)], latestSeq: 2)
        XCTAssertTrue(storedRooms)
        XCTAssertTrue(storedMessages)
        let roomsA = await a.rooms()
        let messagesA = await a.roomMessages("r1")
        XCTAssertEqual(roomsA?.first?.name, "Group r1")
        XCTAssertEqual(messagesA?.messages.map(\.seq), [1, 2])
        let roomsB = await b.rooms()
        let messagesB = await b.roomMessages("r1")
        XCTAssertNil(roomsB, "another host scope sees nothing")
        XCTAssertNil(messagesB)
    }

    func test_disabling_messages_cache_removes_room_transcripts_but_keeps_roster_policy_apart() async {
        let root = tempRoot(); defer { try? FileManager.default.removeItem(at: root) }
        let store = DuneCacheStore(host: "origin", root: root)
        _ = await store.storeRooms([room("r1")])
        _ = await store.storeRoomMessages("r1", messages: [message(1)], latestSeq: 1)
        _ = await store.setSection(.messages, enabled: false)
        let transcriptAfterOff = await store.roomMessages("r1")
        XCTAssertNil(transcriptAfterOff)
        let roomsAfterMessagesOff = await store.rooms()
        XCTAssertEqual(roomsAfterMessagesOff?.count, 1)
        _ = await store.setSection(.chatList, enabled: false)
        let roomsAfterChatOff = await store.rooms()
        XCTAssertNil(roomsAfterChatOff)
        let wroteDisabled = await store.storeRooms([room("r2")])
        XCTAssertFalse(wroteDisabled, "disabled chat list stays off")
    }

    func test_room_transcript_is_bounded_to_recent_200() async {
        let root = tempRoot(); defer { try? FileManager.default.removeItem(at: root) }
        let store = DuneCacheStore(host: "origin", root: root)
        let many = (1 ... 450).map { message($0) }
        _ = await store.storeRoomMessages("r1", messages: many, latestSeq: 450)
        let cached = await store.roomMessages("r1")
        XCTAssertEqual(cached?.messages.count, 200)
        XCTAssertEqual(cached?.messages.first?.seq, 251)
    }
}

final class RoomModelDecodeTests: XCTestCase {
    func test_system_actor_kind_is_separate_from_bot_and_owner() {
        let system = RoomMessage(seq: 1, eventID: "e1", speaker: "System", isOwner: false,
                                 actorKind: .system, text: "a bot failed")
        let bot = RoomMessage(seq: 2, eventID: "e2", speaker: "a", isOwner: false, text: "hi")
        XCTAssertTrue(system.isSystem)
        XCTAssertFalse(system.isBot)
        XCTAssertFalse(system.isOwner)
        XCTAssertTrue(bot.isBot)
        XCTAssertFalse(bot.isSystem)
    }

    func test_delivery_classification_distinguishes_rejection_from_ambiguity() {
        XCTAssertEqual(RoomDeliveryClass.classify(RoomFailure.unsupportedAttachments), .rejected)
        XCTAssertEqual(RoomDeliveryClass.classify(RoomFailure.emptyText), .rejected)
        XCTAssertEqual(RoomDeliveryClass.classify(URLError(.timedOut)), .ambiguous)
        XCTAssertEqual(RoomDeliveryClass.classify(URLError(.networkConnectionLost)), .ambiguous)
        XCTAssertEqual(RoomDeliveryClass.classify(URLError(.cannotConnectToHost)), .rejected)
    }

    func test_outbox_item_round_trips_with_status_and_identity() throws {
        let item = RoomOutboxItem(id: "ios-123", text: "hello", status: .ambiguous, detail: "timeout")
        let data = try JSONEncoder().encode([item])
        let decoded = try JSONDecoder().decode([RoomOutboxItem].self, from: data)
        XCTAssertEqual(decoded, [item])
    }
}
