import XCTest
@testable import DuneKit

/// A reply being written must not re-lay-out the transcript it is being written into.
///
/// Reported: the Mac's conversation visibly jumps and flickers while a long reply streams. Every
/// chunk grew the scroll view's document, and the growth follower answered *every* one of those
/// changes immediately, with a jump that re-measured the document between passes — so one reply
/// asked the transcript to re-scroll tens of times a second. The rules that stop it are values
/// (`TranscriptTailFollow`) and a cache (`TranscriptRowCache`), so both can be held still here
/// rather than judged by eye against a live model.
final class TranscriptStreamingStabilityTests: XCTestCase {

    // MARK: The follow is coalesced

    func testAChunkWhileAFollowIsInFlightDoesNotAskForAnother() {
        var follow = TranscriptTailFollow()
        // The first growth starts a jump.
        XCTAssertTrue(follow.grew(to: 1_000), "the first growth is followed")
        // Every chunk that arrives while that jump runs is swallowed — this is the flicker.
        XCTAssertFalse(follow.grew(to: 1_040))
        XCTAssertFalse(follow.grew(to: 1_080))
        XCTAssertFalse(follow.grew(to: 1_120))
        // The jump lands: exactly one catch-up is owed, for the height everything settled on.
        XCTAssertTrue(follow.followed(at: 1_120), "one catch-up, not one per chunk")
        XCTAssertFalse(follow.followed(at: 1_120), "and only one")
    }

    func testAChunkThatChangedNothingIsNotFollowed() {
        var follow = TranscriptTailFollow()
        XCTAssertTrue(follow.grew(to: 900))
        XCTAssertFalse(follow.followed(at: 900))
        // The same height again is a frame change that moved nothing (a width-only layout).
        XCTAssertFalse(follow.grew(to: 900))
    }

    func testASettledGrowthCanBeFollowedAgain() {
        var follow = TranscriptTailFollow()
        XCTAssertTrue(follow.grew(to: 500))
        XCTAssertFalse(follow.followed(at: 500))
        XCTAssertFalse(follow.grew(to: 500), "the height it already acted on is not new content")
        XCTAssertTrue(follow.grew(to: 560), "a later chunk is followed once the last one landed")
    }

    func testOpeningAConversationAtTheSameHeightStillFollows() {
        var follow = TranscriptTailFollow()
        XCTAssertTrue(follow.grew(to: 700))
        _ = follow.followed(at: 700)
        // A different conversation can open at exactly the same document height; forgetting the
        // followed height is what lets it follow its own first new row.
        follow.reset()
        XCTAssertTrue(follow.grew(to: 700))
    }

    // MARK: The rows keep their identity

    private func entry(_ id: String, _ role: TranscriptEntry.Role, _ text: String) -> TranscriptEntry {
        TranscriptEntry(id: id, role: role, text: text)
    }

    /// The transcript's rows are keyed by the entry's id, so a chunk that appends one row leaves
    /// every row above it exactly as it was — SwiftUI has nothing to rebuild.
    func testAStreamedChunkDoesNotRekeyTheRowsAboveIt() {
        let cache = TranscriptRowCache()
        let head = [entry("r1", .user, "hello"), entry("r2", .assistant, "hi")]
        let first = cache.rows(head, generation: 1)
        XCTAssertEqual(first.map(\.id), ["r1", "r2"])

        // A commentary row is sealed mid-turn, and the live tool cards come with it: one append,
        // exactly as a streaming turn lands its next row.
        let grown = head + [entry("r3", .assistant, "checking the vault first")]
        let live = [entry("tool-1", .tool, "bash · rsync")]
        let second = cache.rows(grown, generation: 1, appending: live, running: ["tool-1"])

        XCTAssertEqual(Array(second.map(\.id).prefix(2)), ["r1", "r2"],
                       "the rows above the new one must keep the identity SwiftUI diffs on")
        XCTAssertEqual(second.count, 4,
                       "three message rows, and the live card is a row of its own")
        XCTAssertTrue(second.map(\.id).contains("tool-1"))
    }

    /// The live bubble is not an entry: its identity is a constant the transcript passes, so growing
    /// text inside it cannot change which row is on screen.
    func testTheStreamingBubbleIsNotAKeyedRow() {
        let cache = TranscriptRowCache()
        let entries = [entry("r1", .user, "hello")]
        XCTAssertEqual(cache.rows(entries, generation: 1).map(\.id), ["r1"])
        // Growing the streamed text changes no entry, so the cache has nothing to rebuild at all.
        XCTAssertEqual(cache.rows(entries, generation: 1).map(\.id), ["r1"])
    }
}
