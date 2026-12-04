import Foundation

/// When a growing transcript may be pulled down to its newest row: once in flight, never once per
/// chunk.
///
/// The Mac's transcript grows from the bottom while a reply is being written: every chunk adds a
/// line, the scroll view's document gets taller, and something has to follow it or the answer walks
/// under the fold. The old answer followed *every* height change immediately, with a four-pass jump
/// that re-measured the document between passes — so a reply arriving at tens of tokens a second
/// asked the scroll view to re-lay itself out tens of times a second, and the reader watched the
/// transcript jump and settle, over and over, until the turn ended. That is the flicker.
///
/// The rule here is the one every chat that streams has arrived at: one follow in flight, and a
/// chunk that arrives while a follow is running is *swallowed* — it does not queue a second jump.
/// When the follow lands, one more is owed if (and only if) the content moved underneath it, and
/// that second jump lands on the final height. So a burst of any length costs two scrolls, not two
/// hundred.
///
/// A value on purpose — no clock, no view, no main actor — so the rule can be held still by a test
/// rather than judged by eye on a machine with a streaming model attached.
public struct TranscriptTailFollow: Equatable, Sendable {
    /// A jump is in flight: its own layout changes are not new growth.
    public private(set) var isFollowing = false
    /// Content arrived while a jump was in flight, so one more is owed when it lands.
    private var catchUp = false
    /// The height this follower last acted on, so a frame that changed nothing is not followed.
    private var followedHeight: CGFloat?

    public init() {}

    /// The document changed height. `true` means: jump to the bottom now, once.
    ///
    /// While a jump is in flight this always answers `false`: the chunk is recorded as a catch-up
    /// and the jump already running will land after it. That is the whole fix — a streaming row
    /// cannot ask for a scroll correction per token.
    public mutating func grew(to height: CGFloat) -> Bool {
        if isFollowing {
            catchUp = true
            return false
        }
        guard followedHeight != height else { return false }
        followedHeight = height
        isFollowing = true
        catchUp = false
        return true
    }

    /// The jump landed. `true` means another is owed, because content arrived while it was running.
    public mutating func followed(at height: CGFloat) -> Bool {
        isFollowing = false
        followedHeight = height
        guard catchUp else { return false }
        catchUp = false
        isFollowing = true
        return true
    }

    /// The reader took the position back, or a different conversation opened: forget everything.
    ///
    /// Forgetting the followed height matters — a conversation that opens at the same document
    /// height as the one before it must still be allowed to follow its first new row.
    public mutating func reset() {
        isFollowing = false
        catchUp = false
        followedHeight = nil
    }
}
