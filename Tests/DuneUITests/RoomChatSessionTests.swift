#if canImport(SwiftUI)
import XCTest
import Foundation
@testable import DuneUI
import DuneKit

private final class FakeRoomLog: @unchecked Sendable {
    var events: [RoomMessage] = []
    var latestSeq: Int { events.map(\.seq).max() ?? 0 }
    var reads = 0
    var sends: [(String, String)] = []
    var sendError: Error?
    var appendOnSend = false
    var sendGate: (@Sendable () async -> Void)?
    var pageGate: (@Sendable () async -> Void)?

    func page(since: Int?, before: Int?, limit: Int) -> RoomPage {
        reads += 1
        let sorted = events.sorted { $0.seq < $1.seq }
        if let before {
            return RoomPage(messages: Array(sorted.filter { $0.seq < before }.suffix(limit)), latestSeq: latestSeq)
        }
        if let since {
            return RoomPage(messages: Array(sorted.filter { $0.seq > since }.prefix(limit)), latestSeq: latestSeq)
        }
        return RoomPage(messages: Array(sorted.suffix(limit)), latestSeq: latestSeq)
    }
}

private func owner(_ seq: Int, _ text: String, id: String? = nil) -> RoomMessage {
    RoomMessage(seq: seq, eventID: id ?? "evt-\(seq)", speaker: "you", isOwner: true, text: text)
}

private func bot(_ seq: Int, _ text: String) -> RoomMessage {
    RoomMessage(seq: seq, eventID: "evt-\(seq)", speaker: "assistant", isOwner: false, text: text)
}

@MainActor
final class RoomChatSessionTests: XCTestCase {
    private func suite() -> (UserDefaults, String) {
        let name = "room-session-tests-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: name)!
        defaults.removePersistentDomain(forName: name)
        return (defaults, name)
    }

    private func makeSession(_ log: FakeRoomLog, scope: String, room: String,
                             defaults: UserDefaults,
                             cached: (() async -> (page: RoomPage, savedAt: Date)?)? = nil) -> RoomChatSession {
        RoomChatSession(
            roomID: room,
            scope: scope,
            supportsAttachments: false,
            readOnly: false,
            load: { _, since, before, limit in
                if let gate = log.pageGate { await gate() }
                return log.page(since: since, before: before, limit: limit)
            },
            loadOlder: { _, before in log.page(since: nil, before: before, limit: 200) },
            loadCached: cached,
            storeCache: nil,
            send: { _, text, eventID in
                if let gate = log.sendGate { await gate() }
                if let error = log.sendError { throw error }
                log.sends.append((text, eventID))
                if log.appendOnSend {
                    let next = (log.events.map(\.seq).max() ?? 0) + 1
                    log.events.append(owner(next, text, id: eventID))
                }
            },
            defaults: defaults)
    }

    func test_delta_drains_450_rows_over_three_pages_without_advancing_to_global_high_water() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.events = (1 ... 200).map { bot($0, "line \($0)") }
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        XCTAssertEqual(session.messages.count, 200)
        XCTAssertEqual(session.deliveredSeq, 200)

        // 450 new events land while away; the host's latest_seq alone is never trusted.
        log.events += (201 ... 650).map { bot($0, "line \($0)") }
        let before = log.reads
        await session.sync(reset: false)
        XCTAssertEqual(session.messages.count, 650)
        XCTAssertEqual(session.deliveredSeq, 650)
        XCTAssertEqual(log.reads - before, 3, "200 + 200 + 50 drained with the delivered cursor")
        XCTAssertEqual(session.syncGap, nil)
        XCTAssertEqual(session.messages.map(\.seq), Array(1 ... 650))
    }

    func test_delta_gap_is_reported_and_never_skipped() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.events = (1 ... 200).map { bot($0, "line \($0)") }
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        log.events += [bot(400, "late"), bot(401, "later")]
        await session.sync(reset: false)
        XCTAssertEqual(session.deliveredSeq, 200, "cursor stays before the unknown range")
        XCTAssertNotNil(session.syncGap)
        XCTAssertFalse(session.messages.contains { $0.seq >= 400 })
    }

    func test_load_older_prepends_history_without_moving_forward_cursor() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.events = (251 ... 450).map { bot($0, "line \($0)") }
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        XCTAssertTrue(session.hasOlder)
        XCTAssertEqual(session.deliveredSeq, 450)
        await session.loadOlder()
        XCTAssertEqual(session.messages.count, 400)
        XCTAssertEqual(session.messages.first?.seq, 51)
        XCTAssertEqual(session.deliveredSeq, 450)
    }

    func test_timeout_keeps_draft_and_is_reconciled_by_event_id_not_text() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        // An older identical message already in the log must not conceal the new failure.
        log.events = [owner(1, "same words")]
        log.sendError = URLError(.timedOut)
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        session.draft = "same words"
        await session.post()

        XCTAssertEqual(session.draft, "same words", "failed send never silently loses the draft")
        XCTAssertEqual(session.outbox.count, 1)
        XCTAssertEqual(session.outbox.first?.status, .ambiguous)
        XCTAssertEqual(log.sends.count, 0)
        let eventID = session.outbox.first!.id

        // Identical text is not proof: only the exact event id reconciles it.
        log.sendError = nil
        await session.reconcile(eventID)
        XCTAssertEqual(session.outbox.count, 1, "matching old text must not clear the outbox")

        let next = (log.events.map(\.seq).max() ?? 0) + 1
        log.events.append(owner(next, "same words", id: eventID))
        await session.sync(reset: false)
        XCTAssertTrue(session.outbox.isEmpty, "exact event id reconciled")
        XCTAssertEqual(log.sends.count, 0, "nothing was auto-resent")
    }

    func test_rejected_send_keeps_new_draft_and_retry_uses_same_identity() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.sendError = URLError(.cannotConnectToHost)
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        session.draft = "first words"
        await session.post()
        XCTAssertEqual(session.outbox.first?.status, .rejected)
        let failedID = session.outbox.first!.id

        // Typing a new draft meanwhile is never overwritten by the failure or recovery.
        session.draft = "new draft"
        session.recoverDraft(failedID)
        XCTAssertEqual(session.draft, "new draft\nfirst words")

        // Put the failed item back (recover removed it) and retry explicitly with the same id.
        session.draft = "first words"
        log.sendError = URLError(.cannotConnectToHost)
        await session.post()
        let retryID = session.outbox.first!.id
        log.sendError = nil
        log.appendOnSend = true
        await session.retryRejected(retryID)
        XCTAssertEqual(log.sends.count, 1)
        XCTAssertEqual(log.sends.first?.1, retryID, "retry keeps the original client event id")
        XCTAssertTrue(session.outbox.isEmpty)
    }

    func test_draft_and_inflight_outbox_persist_and_reopen_as_ambiguous() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        let session = makeSession(log, scope: "scope-a", room: "r", defaults: defaults)
        session.draft = "unsent thought"
        // Simulate a process death mid-send by writing a sending item.
        let item = RoomOutboxItem(id: "ios-killed", text: "mid flight", status: .sending)
        defaults.set(try! JSONEncoder().encode([item]),
                     forKey: "dunebot.roomOutbox.scope-a.r")

        let reopened = makeSession(log, scope: "scope-a", room: "r", defaults: defaults)
        XCTAssertEqual(reopened.draft, "unsent thought")
        XCTAssertEqual(reopened.outbox.count, 1)
        XCTAssertEqual(reopened.outbox.first?.status, .ambiguous,
                       "an in-flight send is never presumed delivered on reopen")

        // Another account scope cannot see this scope's draft.
        let other = makeSession(log, scope: "scope-b", room: "r", defaults: defaults)
        XCTAssertEqual(other.draft, "")
    }

    func test_offline_restore_uses_cache_and_keeps_failure_visible() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.sendError = nil
        let cachedPage = RoomPage(messages: [owner(1, "saved"), bot(2, "answer")], latestSeq: 2)
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: false, readOnly: false,
            load: { _, _, _, _ in throw URLError(.notConnectedToInternet) },
            loadOlder: nil,
            loadCached: { (cachedPage, Date(timeIntervalSince1970: 100)) },
            storeCache: nil,
            send: { _, _, _ in },
            defaults: defaults)
        await session.sync(reset: true)
        XCTAssertEqual(session.messages.map(\.seq), [1, 2])
        XCTAssertEqual(session.deliveredSeq, 2)
        XCTAssertNotNil(session.cachedAt)
        XCTAssertNotNil(session.failure)
    }

    func test_readonly_session_refuses_send_and_keeps_draft() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: false, readOnly: true,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in XCTFail("disbanded room must not send") },
            defaults: defaults)
        session.draft = "history only"
        await session.post()
        XCTAssertEqual(session.draft, "history only")
        XCTAssertTrue(session.outbox.isEmpty)
    }
}
#endif
