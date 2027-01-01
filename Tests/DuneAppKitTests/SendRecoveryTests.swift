#if canImport(Combine)
import Foundation
import XCTest
import DuneKit
@testable import DuneAppKit

@MainActor
final class SendRecoveryTests: XCTestCase {
    private func model() -> AppModel {
        let model = AppModel(client: ScriptedHost(session: "s1"),
                             hostName: "send-recovery-\(UUID().uuidString)")
        model.installQueueFixtureForTesting(bot: "assistant", session: "s1", entries: [])
        return model
    }

    private func file(_ name: String) -> AppModel.PendingAttachment {
        AppModel.PendingAttachment(name: name, isImage: false, data: Data(name.utf8))
    }

    private func uploaded(_ file: AppModel.PendingAttachment, bot: String) -> HarnessAttachment {
        HarnessAttachment(bot: bot, kind: "file", name: file.name, reference: "@file:\(file.name)")
    }

    func testFailedSubmissionKeepsNewTextFilesAndReply() async {
        let model = model()
        let original = file("original.txt")
        let next = file("next.txt")
        model.draft = "original text"
        model.addPendingAttachment(name: original.name, data: original.data, isImage: false)
        model.replyTarget = .init(id: "old", author: "assistant", snippet: "quoted text")
        model.sendAttachmentUploader = { file, bot in self.uploaded(file, bot: bot) }
        model.sendTurnWriter = { _, _ in
            await Task.yield()
            model.draft = "new text"
            model.addPendingAttachment(name: next.name, data: next.data, isImage: false)
            throw URLError(.notConnectedToInternet)
        }
        await model.send()
        XCTAssertEqual(model.draft, "original text\n\nnew text")
        XCTAssertEqual(model.pendingAttachments.map(\.name), [original.name, next.name])
        XCTAssertEqual(model.replyTarget?.id, "old")
        XCTAssertFalse(model.runningSessions.contains("s1"))
        XCTAssertFalse(model.isStreaming)
        XCTAssertTrue(model.transcript.isEmpty)
        await model.stop()
    }

    func testFailedSubmissionCannotClearHostActivityReceivedWhileAwaiting() async {
        let model = model()
        model.draft = "text"
        model.sendTurnWriter = { _, _ in
            await model.applySendEventForTesting(.messageDelta(session: "s1", text: "live answer"))
            throw URLError(.timedOut)
        }
        await model.send()
        XCTAssertTrue(model.runningSessions.contains("s1"))
        XCTAssertTrue(model.isStreaming)
        XCTAssertEqual(model.streamedText, "live answer")
        XCTAssertEqual(model.draft, "text")
        await model.stop()
    }

    func testUploadUsesSnapshotAndAcceptedSendKeepsLaterSelections() async {
        let model = model()
        let original = file("original.txt")
        let next = file("next.txt")
        model.draft = "first"
        model.addPendingAttachment(name: original.name, data: original.data, isImage: false)
        model.replyTarget = .init(id: "old", author: "assistant", snippet: "old quote")
        var uploads: [String] = []
        var sends: [String] = []
        model.sendAttachmentUploader = { attachment, bot in
            await Task.yield()
            uploads.append(attachment.name)
            model.addPendingAttachment(name: next.name, data: next.data, isImage: false)
            model.replyTarget = .init(id: "next", author: "assistant", snippet: "next quote")
            model.draft = "second"
            return self.uploaded(attachment, bot: bot)
        }
        model.sendTurnWriter = { _, text in sends.append(text) }
        await model.send()
        XCTAssertEqual(uploads, ["original.txt"])
        XCTAssertEqual(sends, ["> old quote\n\n@file:original.txt\n\nfirst"])
        XCTAssertEqual(model.pendingAttachments.map(\.name), [next.name])
        XCTAssertEqual(model.replyTarget?.id, "next")
        XCTAssertEqual(model.draft, "second")
        await model.stop()
    }

    func testUploadFailurePreservesBothDraftsAndAllFiles() async {
        let model = model()
        let original = file("original.txt")
        let next = file("next.txt")
        model.draft = "first"
        model.addPendingAttachment(name: original.name, data: original.data, isImage: false)
        model.sendAttachmentUploader = { _, _ in
            await Task.yield()
            model.draft = "second"
            model.addPendingAttachment(name: next.name, data: next.data, isImage: false)
            throw URLError(.networkConnectionLost)
        }
        model.sendTurnWriter = { _, _ in XCTFail("upload failure must not send") }
        await model.send()
        XCTAssertEqual(model.draft, "first\n\nsecond")
        XCTAssertEqual(model.pendingAttachments.map(\.name), [original.name, next.name])
        XCTAssertTrue(model.transcript.isEmpty)
        await model.stop()
    }

    func testSwitchDuringUploadCannotSubmitToAnotherChat() async {
        let model = model()
        model.draft = "for assistant"
        for attachment in [file("one.txt"), file("two.txt")] {
            model.addPendingAttachment(name: attachment.name, data: attachment.data, isImage: false)
        }
        var uploads = 0
        model.sendAttachmentUploader = { attachment, bot in
            await Task.yield()
            uploads += 1
            model.installQueueFixtureForTesting(bot: "other", session: "s2", entries: [])
            model.draft = "for other"
            return self.uploaded(attachment, bot: bot)
        }
        model.sendTurnWriter = { _, _ in XCTFail("a changed route must not send") }
        await model.send()
        XCTAssertEqual(uploads, 1)
        XCTAssertEqual(model.draft, "for other")
        XCTAssertEqual(model.storedDraft(for: "assistant"), "for assistant")
        XCTAssertNil(model.lastSendError, "old errors must not land in the new chat")
        await model.stop()
    }

    func testFallbackChoicesKeepBothDrafts() async {
        let model = model()
        model.draft = "new words"
        model.steerOffer = .init(turnID: "turn", text: "earlier words")
        model.declineSteer()
        XCTAssertEqual(model.draft, "earlier words\n\nnew words")
        model.draft = "new words"
        model.steerOffer = .init(turnID: "turn", text: "earlier words")
        await model.confirmCancelAndSend()
        XCTAssertEqual(model.draft, "earlier words\n\nnew words")
        await model.stop()
    }
}
#endif
