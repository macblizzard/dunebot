import DuneKit
import SwiftUI

/// How long the current turn has run, drawn beside the state word it belongs to.
///
/// The clock is a `TurnClock` — a start, an optional end — not a timer of its own. While the turn is
/// running this view re-reads it once a second; once the turn ends the number is frozen, so nothing
/// keeps redrawing a finished turn.
///
/// The same label is what every surface draws, so the roster row, the chat's status line and the
/// phone's list cannot print three different durations for one turn.
public struct TurnClockLabel: View {
    public var clock: TurnClock

    public init(clock: TurnClock) {
        self.clock = clock
    }

    public var body: some View {
        Group {
            if let ended = clock.endedAt {
                Text("(\(clock.stamp(at: ended)))")
            } else {
                // One tick a second: the value changes only at that granularity, and the view is
                // drawn only while a state word is (a handful of rows at most).
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    Text("(\(clock.stamp(at: context.date)))")
                }
            }
        }
        .monospacedDigit()
        .lineLimit(1)
        .fixedSize(horizontal: true, vertical: false)
    }
}

/// The same word and clock, without the face: the line the transcript keeps above a reply that is
/// already streaming.
///
/// `WorkingStatus` is drawn while there is nothing to read yet and carries the bot's moving face. As
/// soon as words arrive the face belongs to the answer, but the *turn* is still running — this line
/// is what keeps "writing… (00:02:41)" visible until the turn really ends, instead of letting the
/// clock vanish with the spinner.
public struct TurnStatusLine: View {
    public var activity: BotAvatarActivity
    public var clock: TurnClock

    public init(activity: BotAvatarActivity, clock: TurnClock) {
        self.activity = activity
        self.clock = clock
    }

    public var body: some View {
        HStack(spacing: 6) {
            Text(WorkingStatus.phrase(for: activity))
            TurnClockLabel(clock: clock)
                .foregroundStyle(Tokens.textTertiary)
        }
        .font(TypeScale.font(TypeScale.sm))
        .foregroundStyle(Tokens.textMuted)
        .lineLimit(1)
        .accessibilityElement(children: .combine)
    }
}
