import DuneKit
import SwiftUI

/// One bot state, drawn as its word.
///
/// This is the badge the roster rows wear while a bot is doing something, and the one the desktop
/// pet shows under its face. **It never writes a word itself**: the text is
/// `BotAvatarActivity.label`, which is `BotStateWord` — the same table the Live Activity reads — so
/// a row, a pet and a lock screen cannot end up with three vocabularies for one bot.
///
/// `.idle` draws nothing: an idle bot is a legend, and a chip saying Idle on every quiet row is
/// noise. Every other state is worth a word.
public struct BotStateBadge: View {
    public var activity: BotAvatarActivity
    /// The word's point size. The roster passes its row metrics; the pet is smaller than a row.
    public var size: CGFloat
    /// The turn behind the word: how long it has been running, or how long it took. `nil` where the
    /// caller has no clock (a preview, or a pet that only knows its own state).
    public var clock: TurnClock?

    public init(activity: BotAvatarActivity, size: CGFloat = 9, clock: TurnClock? = nil) {
        self.activity = activity
        self.size = size
        self.clock = clock
    }

    /// Waiting and blocked are the two states that want the owner; done is history. The tone says
    /// which of those this is without a second badge or a colour map at the call site.
    private var tone: Color {
        switch activity {
        case .waiting: return Tokens.warning
        case .blocked: return Tokens.danger
        case .done: return Tokens.textMuted
        case .idle, .thinking, .reading, .writing, .running, .searching, .analysing,
             .working, .computer: return Tokens.accent
        }
    }

    public var body: some View {
        if activity == .idle {
            EmptyView()
        } else {
            // The word and the run's clock, in that order: the word is what is happening, the clock
            // is how long it has been happening. It is the *run's* clock, so it keeps counting
            // through `working` → `writing` → a tool, and freezes at the turn's end.
            HStack(spacing: 4) {
                Text(activity.label)
                    .font(.system(size: size, weight: .semibold, design: .rounded))
                    .foregroundStyle(tone)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .fixedSize(horizontal: true, vertical: false)
                if let clock {
                    TurnClockLabel(clock: clock)
                        .font(.system(size: size, weight: .medium, design: .rounded))
                        .foregroundStyle(Tokens.textTertiary)
                }
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel(activity.label)
        }
    }
}
