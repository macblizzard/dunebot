import XCTest
@testable import DuneKit

/// Turning tool calls off must remove the cards from the chat — that was the bug: the switch used to
/// hide only a card's body, so the cards stayed and the setting looked broken.
final class TranscriptVisibilityTests: XCTestCase {

    private func entry(_ id: String, _ role: TranscriptEntry.Role, _ text: String = "") -> TranscriptEntry {
        TranscriptEntry(id: id, role: role, text: text,
                        tool: role == .tool ? .init(name: "terminal", context: "ls") : nil)
    }

    private var conversation: [TranscriptEntry] {
        [entry("u1", .user, "book me a flight"),
         entry("t1", .tool),
         entry("a1", .assistant, "checking"),
         entry("t2", .tool),
         entry("r1", .reasoning, "the bot thought"),
         entry("a2", .assistant, "done")]
    }

    func testToolRowsAreHiddenWhenToolCallsAreOff() {
        let visible = TranscriptVisibility.rows(conversation, showToolCalls: false)
        XCTAssertEqual(visible.map(\.id), ["u1", "a1", "r1", "a2"])
        XCTAssertFalse(visible.contains { $0.role == .tool })
    }

    func testEveryRowSurvivesWhenToolCallsAreOn() {
        let visible = TranscriptVisibility.rows(conversation, showToolCalls: true)
        XCTAssertEqual(visible.map(\.id), conversation.map(\.id))
    }

    func testHidingCardsNeverDisturbsTheRowsAroundThem() {
        // The user's own message, the commentary and the answer keep their order and content; only
        // the cards leave. A filter that dropped or reordered a neighbour would be a worse bug than
        // the one being fixed.
        let visible = TranscriptVisibility.rows(conversation, showToolCalls: false)
        XCTAssertEqual(visible.first?.role, .user)
        XCTAssertEqual(visible.last?.role, .assistant)
        XCTAssertEqual(visible.first(where: { $0.id == "a1" })?.text, "checking")
    }

    func testTheRunningTurnsCardsFollowTheSameSwitch() {
        XCTAssertTrue(TranscriptVisibility.showsLiveCards(showToolCalls: true, hasLiveTools: true))
        XCTAssertFalse(TranscriptVisibility.showsLiveCards(showToolCalls: false, hasLiveTools: true))
        // Nothing running: no card either way, and no empty gap where one would be.
        XCTAssertFalse(TranscriptVisibility.showsLiveCards(showToolCalls: true, hasLiveTools: false))
    }

    func testAMergedCommentaryRowDoesNotReprintItsLaterParagraphs() {
        // One commentary bubble per turn (2026-12-08): the row holds every paragraph the model said
        // before a tool call, so the words that come back in `message.complete` are judged against
        // the whole row — not just its head, which reprinted everything after the first paragraph.
        let first = "Reading the harness code before changing it, so the fix lands in one place."
        let second = "Two compile errors from the same edit, and both are mine."
        let row = first + "\n\n" + second
        XCTAssertEqual(TranscriptVisibility.unsaid(row + "\n\nthe answer", by: [row]), "the answer")
        XCTAssertEqual(TranscriptVisibility.unsaid(second, by: [row]), "",
                       "a paragraph in the middle of the row is already said")
        // A paragraph that merely begins like one of them is still the bubble's to print.
        XCTAssertEqual(TranscriptVisibility.unsaid(second + " And more.", by: [row]),
                       second + " And more.")
        // The bubble's own tail, when the answer starts before the row is sealed.
        XCTAssertEqual(TranscriptVisibility.unsaid(row + "\n\nmore", by: [row]), "more")
    }

    func testTheSameWordsAreOneRowWithinATurn() {
        // The duplicate on screen: a tool call sealed the commentary, then `message.interim`
        // delivered the very same paragraph a minute later as its own row.
        let paragraph = "Two regressions, and I've been guessing. Reading noVNC's actual pointer "
            + "plumbing before changing anything else."
        XCTAssertTrue(TranscriptVisibility.saysTheSame(paragraph, paragraph))
        XCTAssertTrue(TranscriptVisibility.saysTheSame(paragraph, paragraph + "\n"))
        XCTAssertFalse(TranscriptVisibility.saysTheSame(paragraph, "Something else"))
        XCTAssertFalse(TranscriptVisibility.saysTheSame(paragraph, nil))
        XCTAssertFalse(TranscriptVisibility.saysTheSame("   ", "   "))
    }

    func testTheLiveBubbleDoesNotRepeatTheRowAboveIt() {
        // The duplicate the user photographed: the same paragraph twice, the lower copy with a
        // caret, collapsing into one when the turn settled.
        let paragraph = "Two clear causes. The mouse freeze is my pinch swallowing noVNC's touchend, "
            + "so its gesture handler stays stuck with a finger down."
        XCTAssertEqual(TranscriptVisibility.streamingRemainder(paragraph, afterRow: paragraph), "")
        // Same paragraph, then the next sentence starts arriving: only the new part is the bubble's.
        XCTAssertEqual(TranscriptVisibility.streamingRemainder(paragraph + " And more.", afterRow: paragraph),
                       "And more.")
        // A previous reply is not a header for this one.
        XCTAssertEqual(TranscriptVisibility.streamingRemainder("Something else entirely",
                                                               afterRow: paragraph),
                       "Something else entirely")
        // A short row like "Done." must never swallow the next reply.
        XCTAssertEqual(TranscriptVisibility.streamingRemainder("Done. All five checks are green now.",
                                                               afterRow: "Done."),
                       "Done. All five checks are green now.")
        XCTAssertEqual(TranscriptVisibility.streamingRemainder("   ", afterRow: paragraph), "")
        XCTAssertEqual(TranscriptVisibility.streamingRemainder("Hello", afterRow: nil), "Hello")
    }

    func testTheBubbleDoesNotRepeatAnyRowOfTheTurnOnlyTheTrailingOne() {
        // Photographed 2026-11-10 (cody, 03:16). The host streamed the whole message of the turn,
        // while two of its paragraphs were already rows with time stamps of their own — so the
        // bubble printed them again, under themselves. The single-row rule stripped nothing,
        // because the stream did NOT start with the trailing row.
        let firstSealed = "Two answers change the plan; the rest I can build as specified."
        let secondSealed = "Chrome 157 is in and the launcher already passes `--no-sandbox` at root, "
            + "so it'll start."
        let newest = "Two of those I can do as asked; auto-unlock is the one where the honest answer "
            + "changes the design, so let me check 1Password on Linux first."
        let stream = [newest, firstSealed, secondSealed].joined(separator: "\n\n")

        XCTAssertEqual(TranscriptVisibility.streamingRemainder(stream, afterRows: [firstSealed, secondSealed]),
                       newest,
                       "only the paragraph no row has written belongs to the bubble")
        // Nothing new at all: the bubble goes away instead of echoing the transcript.
        XCTAssertEqual(TranscriptVisibility.streamingRemainder(stream, afterRows: [newest, firstSealed, secondSealed]),
                       "")
    }

    func testARowStillStreamingIsNotPrintedTwice() {
        let sealed = "Chrome 157 is in and the launcher already passes --no-sandbox at root."
        // The host re-streams the paragraph that already became a row: nothing new has arrived.
        XCTAssertEqual(TranscriptVisibility.streamingRemainder(String(sealed.prefix(30)),
                                                              afterRows: [sealed]),
                       "")
        // …and once it moves past the row, only the continuation shows.
        XCTAssertEqual(TranscriptVisibility.streamingRemainder(sealed + "\n\nNext: 1Password.",
                                                              afterRows: [sealed]),
                       "Next: 1Password.")
    }

    func testUnsaidKeepsNewParagraphsAndDropsSaidOnesAnywhereInTheText() {
        let one = "The first paragraph is long enough to count as a real row of its own."
        let two = "The second paragraph is also long enough to be judged on its own words."
        let three = "A third paragraph nobody has written yet, and it must survive."
        XCTAssertEqual(TranscriptVisibility.unsaid([one, two, three].joined(separator: "\n\n"),
                                                   by: [one, two]),
                       three)
        XCTAssertEqual(TranscriptVisibility.unsaid([one, three].joined(separator: "\n\n"),
                                                   by: [one, two]),
                       three, "the middle paragraph being absent changes nothing")
        XCTAssertEqual(TranscriptVisibility.unsaid(one, by: []), one,
                       "a turn with no rows says everything")
    }

    func testWordlessAssistantRowsAreNotRows() {
        // The host writes an assistant row with no text as a banner for the commands that follow.
        // With the cards hidden it survives as an empty bubble and a lone timestamp — the "blank
        // lines with timestamps" from the report — and with them shown it is an empty bubble above
        // its own cards. It is not a message either way.
        let entries = [entry("u1", .user, "book me a flight"),
                       entry("banner", .assistant, "   \n "),
                       entry("t1", .tool),
                       entry("a1", .assistant, "on it")]
        let hidden = TranscriptVisibility.rows(entries, showToolCalls: false)
        XCTAssertEqual(hidden.map(\.id), ["u1", "a1"])
        let shown = TranscriptVisibility.rows(entries, showToolCalls: true)
        XCTAssertEqual(shown.map(\.id), ["u1", "t1", "a1"])
        XCTAssertFalse(TranscriptVisibility.hasContent(entries[1]))
    }

    func testAMessageWithOnlyAPictureStillHasContent() {
        let picture = TranscriptEntry(id: "img", role: .assistant, text: "  ",
                                      attachments: [SentAttachment(id: "a", name: "shot.png", isImage: true)])
        XCTAssertTrue(TranscriptVisibility.hasContent(picture))
        XCTAssertEqual(TranscriptVisibility.rows([picture], showToolCalls: false).map(\.id), ["img"])
    }

    func testAConversationOfNothingButCardsBecomesEmpty() {
        let onlyCards = [entry("t1", .tool), entry("t2", .tool)]
        XCTAssertTrue(TranscriptVisibility.rows(onlyCards, showToolCalls: false).isEmpty)
    }
}

/// Reasoning is a row like any other, and `showReasoning` is the switch for it.
///
/// The bug it fixes: the flag gated only the *live* reasoning block, so reasoning vanished while it
/// streamed and came back with the answer — the client synthesises a reasoning row when a turn ends,
/// and that row was never filtered.
final class ReasoningVisibilityTests: XCTestCase {

    private func entry(_ id: String, _ role: TranscriptEntry.Role, _ text: String = "") -> TranscriptEntry {
        TranscriptEntry(id: id, role: role, text: text, tool: nil)
    }

    private var conversation: [TranscriptEntry] {
        [entry("u1", .user, "what changed"),
         entry("r1", .reasoning, "the bot thought"),
         entry("a1", .assistant, "everything")]
    }

    func testReasoningRowsAreHiddenWhenReasoningIsOff() {
        let visible = TranscriptVisibility.rows(conversation, showToolCalls: true, showReasoning: false)
        XCTAssertEqual(visible.map(\.id), ["u1", "a1"])
        XCTAssertFalse(visible.contains { $0.role == .reasoning })
    }

    func testReasoningRowsSurviveWhenReasoningIsOn() {
        let visible = TranscriptVisibility.rows(conversation, showToolCalls: true, showReasoning: true)
        XCTAssertEqual(visible.map(\.id), ["u1", "r1", "a1"])
    }

    func testTheTwoSwitchesAreIndependent() {
        let cardsOff = TranscriptVisibility.rows(conversation + [entry("t1", .tool)],
                                                 showToolCalls: false, showReasoning: true)
        XCTAssertEqual(cardsOff.map(\.id), ["u1", "r1", "a1"])
        let bothOff = TranscriptVisibility.rows(conversation + [entry("t1", .tool)],
                                                showToolCalls: false, showReasoning: false)
        XCTAssertEqual(bothOff.map(\.id), ["u1", "a1"])
    }
}
