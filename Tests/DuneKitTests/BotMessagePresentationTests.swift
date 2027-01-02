import XCTest
@testable import DuneKit

final class BotMessagePresentationTests: XCTestCase {
    private let bots = [Bot(id: "atlas"), Bot(id: "crony"), Bot(id: "aria")]

    private func label(_ text: String, recipient: String = "atlas") -> BotMessageLabel? {
        BotMessageLabel.presentation(for: TranscriptEntry(id: "row", role: .user, text: text),
                                     aliases: BotMessageLabel.profileAliases(for: bots),
                                     recipient: recipient)
    }

    func testGenericLegacyEnvelopeRecoversKnownCronySenderAndAvatarIdentity() {
        let result = label("Assistant → Atlas: Crony → Atlas: items from my daily brief\n\nAction items")
        XCTAssertEqual(result?.headerTitle, "Message from Crony")
        XCTAssertEqual(result?.senderProfile, "crony")
        XCTAssertEqual(result?.peerProfile, "crony")
        XCTAssertEqual(result?.route, "Crony → Atlas")
        XCTAssertEqual(result?.body, "items from my daily brief\n\nAction items")
    }

    func testUnknownOrMismatchedParticipantsDoNotInventAProfile() {
        for text in ["Assistant → Atlas: Unknown → Atlas: hello",
                     "Assistant → Atlas: Crony → Aria: hello",
                     "Assistant → Aria: Crony → Aria: hello",
                     "Assistant → Atlas: Crony\nnotes → Atlas: hello"] {
            XCTAssertNil(label(text)?.senderProfile, text)
        }
    }

    func testOrdinaryCleanupProseDoesNotBecomeABotMessage() {
        XCTAssertNil(label("Cleaned lab-host: / went from 94G → 79G. Services: healthy."))
        XCTAssertNil(label("Crony → Atlas: a sentence without the host's relay envelope"))
        let body = "Cleaned lab-host: / went from 94G → 79G. Services: healthy."
        let generic = label("Assistant → Atlas: " + body)
        XCTAssertNil(generic?.senderProfile)
        XCTAssertEqual(generic?.body, body)
    }

    func testAnExplicitLegacyProfileIsNotOverriddenByNestedWords() {
        let result = label("Assistant (aria) → Atlas: Crony → Atlas: quoted content")
        XCTAssertEqual(result?.senderProfile, "aria")
        XCTAssertEqual(result?.body, "Crony → Atlas: quoted content")
    }

    func testStructuredParticipantsWinOverEveryTextualLabel() {
        let message = TranscriptEntry.BotMessage(from: "aria", to: "atlas", direction: "in",
                                                 text: "the actual message", reply: nil)
        let entry = TranscriptEntry(id: "row", role: .user,
                                    text: "Assistant → Atlas: Crony → Atlas: misleading text",
                                    botMessage: message)
        let result = BotMessageLabel.presentation(for: entry,
            aliases: BotMessageLabel.profileAliases(for: bots), recipient: "atlas")
        XCTAssertEqual(result?.senderProfile, "aria")
        XCTAssertEqual(result?.peerProfile, "aria")
        XCTAssertEqual(result?.body, "the actual message")
    }

    func testAmbiguousDisplayNamesAreNotUsedAsIdentity() {
        let roster = [Bot(id: "atlas"), Bot(id: "scheduler1", name: "Crony"),
                      Bot(id: "scheduler2", name: "Crony")]
        let aliases = BotMessageLabel.profileAliases(for: roster)
        XCTAssertNil(aliases["crony"])
        let entry = TranscriptEntry(id: "row", role: .user,
                                    text: "Assistant → Atlas: Crony → Atlas: hello")
        XCTAssertNil(BotMessageLabel.presentation(for: entry, aliases: aliases,
                                                  recipient: "atlas")?.senderProfile)
    }

    func testRosterArrivalCanResolveExistingHistoryWithoutChangingStoredText() {
        let entry = TranscriptEntry(id: "row", role: .user,
                                    text: "Assistant → Atlas: Crony → Atlas: hello")
        XCTAssertNil(BotMessageLabel.presentation(for: entry, aliases: [:],
                                                  recipient: "atlas")?.senderProfile)
        XCTAssertEqual(BotMessageLabel.presentation(for: entry,
            aliases: BotMessageLabel.profileAliases(for: bots), recipient: "atlas")?.peerProfile, "crony")
        XCTAssertEqual(entry.text, "Assistant → Atlas: Crony → Atlas: hello")
    }
}
