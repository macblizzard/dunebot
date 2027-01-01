import XCTest
@testable import DuneKit

/// The host's relay stamp is a header, not part of the message. Parsing it is what lets both apps draw
/// the attribution above the bubble instead of carrying it inside the text.
final class BotMessageLabelRelayStampTests: XCTestCase {
    func testTheLiveSenderStampIsRecognised() {
        let text = "Message from 🤖 atlas (@atlas): [no reply needed] Standing change for every bot."
        let label = BotMessageLabel.parse(text)
        XCTAssertNotNil(label)
        XCTAssertEqual(label?.senderLabel, "atlas")
        XCTAssertEqual(label?.senderProfile, "atlas")
        XCTAssertEqual(label?.body, "[no reply needed] Standing change for every bot.")
        XCTAssertEqual(label?.headerTitle, "Message from Atlas")
        XCTAssertFalse(label?.isOutgoing ?? true)
    }

    func testAMessageToStampKeepsItsDirection() {
        let label = BotMessageLabel.parse("Message to 🤖 atlas (@atlas): please verify the link")
        XCTAssertNotNil(label)
        XCTAssertEqual(label?.body, "please verify the link")
        XCTAssertEqual(label?.headerTitle, "Message to atlas")
        XCTAssertTrue(label?.isOutgoing ?? false)
    }

    func testAFriendlyDisplayNameIsKeptAndTheHandleIsTheProfile() {
        let label = BotMessageLabel.parse("Message from 🤖 Atlas Ops (@atlas): hello")
        XCTAssertEqual(label?.senderLabel, "Atlas Ops")
        XCTAssertEqual(label?.senderProfile, "atlas")
        XCTAssertEqual(label?.headerTitle, "Message from Atlas")
    }

    func testTheLegacyArrowStampStillParses() {
        let label = BotMessageLabel.parse("Assistant (cody) → Ops: do the thing")
        XCTAssertEqual(label?.senderProfile, "cody")
        XCTAssertEqual(label?.body, "do the thing")
        XCTAssertEqual(label?.headerTitle, "Message from Cody")
    }

    func testAnOrdinaryMessageIsNotMisread() {
        XCTAssertNil(BotMessageLabel.parse("Message from my boss: see you at nine"))
    }

    /// A structured row — the host's `bot_message` block, written by
    /// `POST /v1/bots/{profile}/message` — needs no parsing to draw the sender: the face is the
    /// sender on the receiver's side, and the header is "Message from <Name>".
    func testAStructuredIncomingRowCarriesTheSenderFaceAndHeader() {
        let message = TranscriptEntry.BotMessage(from: "atlas", to: "cody",
                                                 direction: "in",
                                                 text: "standing change: bounded waits only",
                                                 reply: nil)
        let label = message.label
        XCTAssertEqual(label.headerTitle, "Message from Atlas")
        XCTAssertEqual(label.senderProfile, "atlas")
        XCTAssertEqual(label.peerProfile, "atlas", "the face belongs to the sender, not the receiver")
        XCTAssertEqual(label.route, "Atlas → Cody")
        XCTAssertEqual(label.body, "standing change: bounded waits only")
    }

    /// The sender's copy is an `out` row: the face and the opener are the *other* bot's, so the
    /// exchange never reads as the owner's own message — and the header names the recipient, not
    /// the sender it came from.
    func testAStructuredOutgoingRowPointsAtTheTarget() {
        let message = TranscriptEntry.BotMessage(from: "atlas", to: "cody",
                                                 direction: "out",
                                                 text: "standing change",
                                                 reply: "ack")
        XCTAssertEqual(message.label.peerProfile, "cody")
        XCTAssertEqual(message.label.reply, "ack")
        XCTAssertEqual(message.label.headerTitle, "Message to Cody")
        XCTAssertEqual(message.label.route, "Atlas → Cody")
    }

    func testCleanupSummaryIsAtlasProseNotAForwardedMessage() {
        let text = """
        Cleaned lab-host: `/` went from **94G → 79G** (15G reclaimed).
        Services: lab-host-gateway and dune-live healthy. Left Cody's state.db untouched.
        """
        XCTAssertNil(BotMessageLabel.parse(text),
                     "an arrow and later colon must not invent a sender from reply content")
    }

    func testOrdinaryArrowProseAndQuotedExamplesStayOrdinary() {
        for text in [
            "Disk: 94G → 79G. Services: healthy.",
            "Plan → Result: complete",
            "A → B: migration succeeded",
            "Atlas (atlas) → Ops: ordinary prose without a host stamp",
            "Quoted example: Assistant (cody) → Ops: hello",
            "Earlier paragraph\nAssistant (cody) → Ops: hello"
        ] {
            XCTAssertNil(BotMessageLabel.parse(text), text)
        }
    }

    func testLegacyEnvelopeMustHaveACompleteValidSenderAndOneLineHeader() {
        for text in [
            "Assistant () → Ops: hello",
            "Assistant (cody) extra → Ops: hello",
            "Assistant (co dy) → Ops: hello",
            "Assistant (cody\nadmin) → Ops: hello",
            "Assistant (cody) → Ops\nStatus: hello"
        ] {
            XCTAssertNil(BotMessageLabel.parse(text), text)
        }
        let withoutProfile = BotMessageLabel.parse("Assistant → Ops: legacy body")
        XCTAssertEqual(withoutProfile?.senderLabel, "Assistant")
        XCTAssertNil(withoutProfile?.senderProfile)
        XCTAssertEqual(withoutProfile?.body, "legacy body")
        let stamped = BotMessageLabel.parse("Assistant (nb-one-094_maint) → Atlas: result")
        XCTAssertEqual(stamped?.senderProfile, "nb-one-094_maint")
    }
}
