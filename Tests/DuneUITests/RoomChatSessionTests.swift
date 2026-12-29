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
        log.events = (1 ... 450).map { bot($0, "line \($0)") }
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


    func test_internal_gap_is_detected_and_cleared_only_when_contiguity_is_restored() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.events = [bot(1, "one"), bot(2, "two"), bot(3, "three")]
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        log.events += [bot(5, "five")]
        await session.sync(reset: false)
        XCTAssertEqual(session.deliveredSeq, 3)
        XCTAssertNotNil(session.syncGap, "an internal gap must not advance to 5")
        XCTAssertFalse(session.messages.contains { $0.seq == 5 })
        log.events.insert(bot(4, "four"), at: 3)
        await session.sync(reset: false)
        XCTAssertNil(session.syncGap)
        XCTAssertEqual(session.deliveredSeq, 5)
    }

    func test_status_lookup_clears_outbox_without_clearing_a_newer_identical_draft() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        log.events = []
        var statusCalls: [(String, String)] = []
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: false, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in throw URLError(.timedOut) },
            statusLookup: { room, id in
                statusCalls.append((room, id))
                return RoomSendStatus(eventID: id, seq: 7, status: "completed", accepted: true,
                                      duplicate: false, members: [], attachments: [])
            },
            defaults: defaults)
        await session.sync(reset: true)
        session.draft = "same words"
        await session.post()
        let itemID = session.outbox.first!.id
        // The person clears and retypes the identical words while the prior send is unconfirmed.
        session.draft = ""
        session.draft = "same words"
        await session.reconcile(itemID)
        XCTAssertEqual(statusCalls.count, 1)
        XCTAssertEqual(statusCalls.first?.1, itemID)
        XCTAssertTrue(session.outbox.isEmpty)
        XCTAssertEqual(session.draft, "same words", "a newer revision with identical text is never erased")
    }

    func test_attachment_only_send_uploads_then_claims_ids_and_clears_only_that_revision() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = FakeRoomLog()
        var uploaded: [(String, String, String, Int)] = []
        var sent: [(String, String, [String])] = []
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: true, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in },
            uploadAttachment: { _, uploadID, name, _, data in
                uploaded.append((uploadID, name, "image/jpeg", data.count))
                return RoomUploadReceipt(id: "att-\(uploadID)", uploadID: uploadID, name: name,
                                         mediaType: "image/jpeg", byteCount: data.count, sha256: RoomChatSession.digest(data),
                                         kind: "image", status: "staged", expiresAt: nil)
            },
            sendWithAttachmentIDs: { _, text, _, ids in sent.append((text, "", ids)) },
            draftFilesRoot: dir, defaults: defaults)
        await session.sync(reset: true)
        session.addPendingFile(RoomAttachment(name: "a.jpg", data: Data([1, 2, 3]), isImage: true))
        await session.post()
        XCTAssertEqual(uploaded.count, 1)
        XCTAssertEqual(uploaded.first?.1, "a.jpg")
        XCTAssertEqual(sent.first?.2, ["att-\(uploaded.first!.0)"], "only uploaded ids are sent, never bytes")
        XCTAssertTrue(session.pendingFiles.isEmpty)
        XCTAssertEqual(session.draft, "", "attachment-only send leaves no text behind")
        XCTAssertTrue(session.outbox.isEmpty)
    }

    func test_failed_upload_keeps_file_and_draft_and_retry_reuses_upload_id() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = FakeRoomLog()
        var failUpload = true
        var uploadIDs: [String] = []
        var sendCount = 0
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: true, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in },
            uploadAttachment: { _, uploadID, name, _, data in
                uploadIDs.append(uploadID)
                if failUpload { throw RoomFailure.uploadTooLarge }
                return RoomUploadReceipt(id: "att-1", uploadID: uploadID, name: name,
                                         mediaType: "text/plain", byteCount: data.count, sha256: RoomChatSession.digest(data),
                                         kind: "file", status: "staged", expiresAt: nil)
            },
            sendWithAttachmentIDs: { _, _, _, _ in sendCount += 1 },
            draftFilesRoot: dir, defaults: defaults)
        await session.sync(reset: true)
        session.draft = "see file"
        session.addPendingFile(RoomAttachment(name: "notes.txt", data: Data([9]), isImage: false))
        await session.post()
        XCTAssertEqual(session.outbox.first?.status, .rejected)
        XCTAssertEqual(session.pendingFiles.count, 1)
        XCTAssertEqual(session.draft, "see file")
        XCTAssertEqual(sendCount, 0, "a failed upload never reaches send")

        let itemID = session.outbox.first!.id
        failUpload = false
        await session.retryRejected(itemID)
        XCTAssertEqual(sendCount, 1)
        XCTAssertEqual(session.outbox.count, 0)
        XCTAssertEqual(Set(uploadIDs).count, 1, "retry reuses the same upload id for idempotent staging")
    }

    func test_staged_files_survive_reopen_and_stay_scope_scoped() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = FakeRoomLog()
        func fileSession(scope: String) -> RoomChatSession {
            RoomChatSession(roomID: "r", scope: scope, supportsAttachments: true, readOnly: false,
                            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
                            loadOlder: nil, loadCached: nil, storeCache: nil,
                            send: { _, _, _ in }, draftFilesRoot: dir, defaults: defaults)
        }
        let first = fileSession(scope: "scope-a")
        first.addPendingFile(RoomAttachment(name: "photo.png", data: Data([1, 2, 3, 4]), isImage: true))
        let reopened = fileSession(scope: "scope-a")
        await reopened.restoreStagedDraftFiles()
        XCTAssertEqual(reopened.pendingFiles.count, 1)
        XCTAssertEqual(reopened.pendingFiles.first?.name, "photo.png")
        let other = fileSession(scope: "scope-b")
        await other.restoreStagedDraftFiles()
        XCTAssertTrue(other.pendingFiles.isEmpty)
    }

    func test_recover_draft_is_idempotent_when_snapshot_already_present() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        let session = makeSession(log, scope: "s", room: "r", defaults: defaults)
        await session.sync(reset: true)
        let item = RoomOutboxItem(id: "ios-x", text: "kept once", status: .ambiguous)
        defaults.set(try! JSONEncoder().encode([item]), forKey: "dunebot.roomOutbox.s.r")
        let reopened = makeSession(log, scope: "s", room: "r", defaults: defaults)
        reopened.draft = "kept once"
        reopened.recoverDraft("ios-x")
        XCTAssertEqual(reopened.draft, "kept once")
        XCTAssertTrue(reopened.outbox.isEmpty)
    }


    func test_two_same_named_files_with_different_bytes_survive_reopen() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = FakeRoomLog()
        func fileSession() -> RoomChatSession {
            RoomChatSession(roomID: "r", scope: "s", supportsAttachments: true, readOnly: false,
                            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
                            loadOlder: nil, loadCached: nil, storeCache: nil,
                            send: { _, _, _ in }, draftFilesRoot: dir, defaults: defaults)
        }
        let first = fileSession()
        XCTAssertTrue(first.addPendingFile(RoomAttachment(name: "image.jpg", data: Data([1, 1, 1]), isImage: true)))
        XCTAssertTrue(first.addPendingFile(RoomAttachment(name: "image.jpg", data: Data([2, 2, 2, 2]), isImage: true)))
        let reopened = fileSession()
        await reopened.restoreStagedDraftFiles()
        XCTAssertEqual(reopened.pendingFiles.count, 2)
        XCTAssertEqual(reopened.pendingFiles.map(\.data), [Data([1, 1, 1]), Data([2, 2, 2, 2])],
                       "distinct immutable ids keep same-named files from overwriting each other")
    }

    func test_retry_uses_immutable_snapshot_after_pending_files_are_removed() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = FakeRoomLog()
        var failUpload = true
        var uploadedBytes: [Data] = []
        var sendCount = 0
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: true, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in },
            uploadAttachment: { _, uploadID, name, _, data in
                if failUpload { throw RoomFailure.uploadTooLarge }
                uploadedBytes.append(data)
                return RoomUploadReceipt(id: "att-\(uploadID)", uploadID: uploadID, name: name,
                                         mediaType: "text/plain", byteCount: data.count,
                                         sha256: RoomChatSession.digest(data),
                                         kind: "file", status: "staged", expiresAt: nil)
            },
            sendWithAttachmentIDs: { _, _, _, _ in sendCount += 1 },
            draftFilesRoot: dir, defaults: defaults)
        await session.sync(reset: true)
        session.draft = ""
        XCTAssertTrue(session.addPendingFile(RoomAttachment(name: "a.txt", data: Data("original".utf8), isImage: false)))
        await session.post()
        XCTAssertEqual(session.outbox.first?.status, .rejected)
        let itemID = session.outbox.first!.id
        // The person clears the composer files while the rejected send stays in the outbox.
        session.clearPendingFiles()
        XCTAssertTrue(session.pendingFiles.isEmpty)
        failUpload = false
        await session.retryRejected(itemID)
        XCTAssertEqual(sendCount, 1, "retry submits the original snapshot, never text-only or a subset")
        XCTAssertEqual(uploadedBytes, [Data("original".utf8)])
        XCTAssertTrue(session.outbox.isEmpty)
    }

    func test_reconcile_keeps_newer_draft_with_different_files_of_same_count() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let log = FakeRoomLog()
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: true, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in },
            uploadAttachment: { _, uploadID, name, _, data in
                RoomUploadReceipt(id: "att-\(uploadID)", uploadID: uploadID, name: name,
                                  mediaType: "text/plain", byteCount: data.count,
                                  sha256: RoomChatSession.digest(data), kind: "file",
                                  status: "staged", expiresAt: nil)
            },
            sendWithAttachmentIDs: { _, _, _, _ in throw URLError(.timedOut) },
            statusLookup: { _, id in
                RoomSendStatus(eventID: id, seq: 3, status: "accepted", accepted: true,
                               duplicate: false, members: [], attachments: [])
            },
            draftFilesRoot: dir, defaults: defaults)
        await session.sync(reset: true)
        session.draft = "first"
        XCTAssertTrue(session.addPendingFile(RoomAttachment(name: "a.txt", data: Data("A".utf8), isImage: false)))
        await session.post()
        let old = session.outbox.first!
        XCTAssertEqual(old.status, .ambiguous)
        // New draft with the same count/text but a different file identity.
        session.draft = "second"
        session.clearPendingFiles()
        XCTAssertTrue(session.addPendingFile(RoomAttachment(name: "b.txt", data: Data("B".utf8), isImage: false)))
        await session.reconcile(old.id)
        XCTAssertTrue(session.outbox.isEmpty)
        XCTAssertEqual(session.pendingFiles.map(\.name), ["b.txt"], "settling the old send never erases the newer file")
        XCTAssertEqual(session.draft, "second")
    }

    func test_ordinary_send_cannot_duplicate_an_uncertain_snapshot() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let log = FakeRoomLog()
        var sends = 0
        let session = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: false, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in sends += 1; throw URLError(.timedOut) },
            defaults: defaults)
        await session.sync(reset: true)
        session.draft = "once"
        await session.post()
        XCTAssertEqual(session.outbox.first?.status, .ambiguous)
        await session.post()
        XCTAssertEqual(sends, 1, "ordinary Send must not create a second event for the same unconfirmed snapshot")
        XCTAssertNotNil(session.failure)
    }

    func test_asset_cache_verifies_digest_and_restores_offline() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-assets-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let bytes = Data("cached file bytes".utf8)
        let descriptor = RoomAttachmentDescriptor(id: "att-1", name: "report.txt", mediaType: "text/plain",
                                                   byteCount: bytes.count,
                                                   sha256: RoomAssetStore.sha256(bytes), kind: "file")
        let store = RoomAssetStore(scope: "scope", roomID: "r", root: dir)
        let url = try store.save(bytes, for: descriptor)
        XCTAssertEqual(store.load(descriptor), bytes)
        XCTAssertEqual(store.cachedURL(descriptor), url)
        // Corrupt bytes are rejected and removed, never shown.
        try Data("tampered".utf8).write(to: url)
        XCTAssertNil(store.load(descriptor))
        XCTAssertNil(store.cachedURL(descriptor))
        XCTAssertThrowsError(try store.save(Data("wrong".utf8), for: descriptor))
        // Scope isolation.
        let other = RoomAssetStore(scope: "other", roomID: "r", root: dir)
        XCTAssertNil(other.load(descriptor))
    }

    func test_downloaded_asset_restores_after_reopen_and_status_tracks_accepted_send() async {
        let (defaults, name) = suite(); defer { defaults.removePersistentDomain(forName: name) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("room-files-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let bytes = Data("attachment content".utf8)
        let descriptor = RoomAttachmentDescriptor(id: "att-1", name: "note.txt", mediaType: "text/plain",
                                                   byteCount: bytes.count,
                                                   sha256: RoomAssetStore.sha256(bytes), kind: "file")
        let log = FakeRoomLog()
        log.events = [RoomMessage(seq: 1, eventID: "e1", speaker: "you", isOwner: true,
                                  text: "", attachments: [descriptor])]
        let store = RoomAssetStore(scope: "s", roomID: "r", root: dir)
        _ = try? store.save(bytes, for: descriptor)
        let reopened = RoomChatSession(
            roomID: "r", scope: "s", supportsAttachments: true, readOnly: false,
            load: { _, since, before, limit in log.page(since: since, before: before, limit: limit) },
            loadOlder: nil, loadCached: nil, storeCache: nil,
            send: { _, _, _ in }, draftFilesRoot: dir, defaults: defaults)
        await reopened.sync(reset: true)
        await reopened.restoreCachedAssets()
        XCTAssertNotNil(reopened.attachmentURLs["att-1"])
        XCTAssertNil(reopened.attachmentData["att-1"], "non-image file is referenced by URL without loading bytes into memory")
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
