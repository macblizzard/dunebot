#if canImport(Combine)
import Combine
import Foundation
import XCTest
import DuneKit
@testable import DuneAppKit

@MainActor
final class QueueActionTests: XCTestCase {
    private func makeModel() -> (AppModel, ScriptedHost) {
        let client = ScriptedHost(session: "s1")
        let model = AppModel(client: client,
                             hostName: "queue-test-\(UUID().uuidString)",
                             cache: DuneCacheStore(host: "queue-test-\(UUID().uuidString)"))
        return (model, client)
    }

    private func entry(row: Int64 = 7, text: String = "follow up") -> TranscriptEntry {
        TranscriptEntry(id: "u\(row)", rowID: row, role: .user, text: text, at: Date(), queued: 1)
    }

    private func page(rows: [HarnessTranscriptRow]) -> HarnessTranscript {
        HarnessTranscript(bot: "assistant", sessionID: "harness-assistant", total: rows.count,
                          cursor: nil, rows: rows)
    }

    func testEditConflictKeepsDraftAndRetryNeverSends() async {
        let (model, client) = makeModel()
        let queued = entry()
        model.installQueueFixtureForTesting(bot: "assistant", session: "harness-assistant",
                                            entries: [queued])
        model.draft = "follow up"
        client.queueDeleteError = BotEventsError.hostRefused(status: 409, detail: "that message is no longer queued")
        model.queueTranscriptReader = { _, _ in
            self.page(rows: [HarnessTranscriptRow(id: 7, role: "user", text: "follow up", queued: 1)])
        }
        await model.editQueuedMessage(queued)
        XCTAssertEqual(model.draft, "follow up", "a failed removal must not touch the composer")
        XCTAssertNil(model.queuedEditedText, "text is only handed over after a definitive removal")
        XCTAssertEqual(model.queuedEntries.count, 1)
        XCTAssertNil(model.lastSendError, "queue failures never use the generic send error slot")
        let failure = model.queueActionFailure
        XCTAssertNotNil(failure)
        XCTAssertTrue(failure?.message.contains("still queued") == true)
        XCTAssertEqual(failure?.retryLabel, "Retry removal")
        XCTAssertEqual(client.queueDeletes.map(\.row), [7])
        XCTAssertTrue(client.queuePromotes.isEmpty)

        client.queueDeleteError = nil
        model.queueTranscriptReader = { _, _ in self.page(rows: []) }
        await model.retryQueueAction()
        XCTAssertNil(model.queueActionFailure)
        XCTAssertEqual(client.queueDeletes.map(\.row), [7, 7])
        XCTAssertTrue(client.queuePromotes.isEmpty)
        XCTAssertNil(model.lastSendError)
        XCTAssertEqual(model.draft, "follow up")
        XCTAssertEqual(model.queuedEditedText, "follow up")
        XCTAssertTrue(model.transcript.isEmpty)
    }

    func testEditRefusesBeforeRemovingWhenDraftDiffers() async {
        let (model, client) = makeModel()
        let queued = entry()
        model.installQueueFixtureForTesting(bot: "assistant", session: "harness-assistant",
                                            entries: [queued])
        model.draft = "keep my draft"
        await model.editQueuedMessage(queued)
        XCTAssertEqual(model.draft, "keep my draft", "the differing draft is never replaced")
        XCTAssertEqual(model.queuedEntries.count, 1, "the queued host row is not removed first")
        XCTAssertTrue(client.queueDeletes.isEmpty, "no delete is sent when the composer holds other text")
        XCTAssertEqual(model.queueActionFailure?.kind, .edit)
        XCTAssertTrue(model.queueActionFailure?.message.contains("Send or clear your draft") == true)
    }

    func testEditConflictWhereRowWasPromotedOffersExplicitCopyOnly() async {
        let (model, client) = makeModel()
        let queued = entry()
        model.installQueueFixtureForTesting(bot: "assistant", session: "harness-assistant",
                                            entries: [queued])
        client.queueDeleteError = BotEventsError.hostRefused(status: 409, detail: "that message is no longer queued")
        model.queueTranscriptReader = { _, _ in
            self.page(rows: [HarnessTranscriptRow(id: 7, role: "user", text: "follow up", queued: nil)])
        }
        await model.editQueuedMessage(queued)
        let failure = model.queueActionFailure
        XCTAssertEqual(failure?.message, "This message is no longer queued.")
        XCTAssertEqual(failure?.copyText, "follow up")
        XCTAssertNil(failure?.retryLabel)
        XCTAssertNil(model.queuedEditedText, "never auto-copy; the person taps Copy as new message")
        XCTAssertTrue(model.queuedEntries.isEmpty, "authoritative reconcile removed the stale queued row")
        XCTAssertEqual(client.queueDeletes.count, 1)
    }

    func testDeleteConflictWhereRowWasAlreadyRemovedIsNotAFailureAndDoesNotRetry() async {
        let (model, client) = makeModel()
        let queued = entry()
        model.installQueueFixtureForTesting(bot: "assistant", session: "harness-assistant",
                                            entries: [queued])
        client.queueDeleteError = BotEventsError.hostRefused(status: 409, detail: "that message is no longer queued")
        model.queueTranscriptReader = { _, _ in self.page(rows: []) }
        await model.cancelQueued(queued)
        XCTAssertNil(model.queueActionFailure)
        XCTAssertNil(model.lastSendError)
        XCTAssertTrue(model.transcript.isEmpty)
        XCTAssertEqual(client.queueDeletes.count, 1)
        XCTAssertTrue(client.queuePromotes.isEmpty)
    }

    func testPromoteConflictStillQueuedRetriesOnlyPromote() async {
        let (model, client) = makeModel()
        let queued = entry()
        model.installQueueFixtureForTesting(bot: "assistant", session: "harness-assistant",
                                            entries: [queued])
        client.queuePromoteError = BotEventsError.hostRefused(status: 409, detail: "that message is no longer queued")
        model.queueTranscriptReader = { _, _ in
            self.page(rows: [HarnessTranscriptRow(id: 7, role: "user", text: "follow up", queued: 1)])
        }
        await model.sendQueuedNow(queued)
        XCTAssertEqual(model.queueActionFailure?.retryLabel, "Try send now again")
        XCTAssertEqual(client.queuePromotes.map(\.row), [7])
        client.queuePromoteError = nil
        model.queueTranscriptReader = { _, _ in self.page(rows: []) }
        await model.retryQueueAction()
        XCTAssertEqual(client.queuePromotes.map(\.row), [7, 7])
        XCTAssertTrue(client.queueDeletes.isEmpty)
        XCTAssertNil(model.lastSendError)
    }

    func testReconcileFailureLeavesFailureUnknownWithRefreshOnly() async {
        let (model, client) = makeModel()
        let queued = entry()
        model.installQueueFixtureForTesting(bot: "assistant", session: "harness-assistant",
                                            entries: [queued])
        client.queueDeleteError = BotEventsError.hostRefused(status: 409, detail: "that message is no longer queued")
        model.queueTranscriptReader = { _, _ in throw BotEventsError.notHTTP }
        await model.cancelQueued(queued)
        let failure = model.queueActionFailure
        XCTAssertTrue(failure?.message.contains("Could not confirm") == true)
        XCTAssertNil(failure?.retryLabel)
        XCTAssertEqual(failure?.canRefresh, true)
        XCTAssertEqual(model.queuedEntries.count, 1, "unknown state leaves the readable queue row in place")

        // A second delete during refresh would be undone locally by this older page.
        client.queueDeleteError = nil
        model.queueTranscriptReader = { _, _ in
            XCTAssertNotNil(model.queueOperationInFlight)
            await model.cancelQueued(queued)
            return self.page(rows: [HarnessTranscriptRow(id: 7, role: "user", text: "follow up", queued: 1)])
        }
        await model.refreshQueueAction()
        model.queueTranscriptReader = nil
        XCTAssertEqual(client.queueDeletes.count, 1)
        XCTAssertNil(model.queueOperationInFlight)
        await model.cancelQueued(queued)
        XCTAssertEqual(client.queueDeletes.count, 2)
        XCTAssertTrue(model.queuedEntries.isEmpty)
    }
}
#endif
