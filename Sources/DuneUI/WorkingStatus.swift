import DuneKit
import SwiftUI

/// The line that stands in for the answer before the first token arrives.
///
/// "Dunebot is working…" is true and says nothing. Dunebot has a voice — a kaomoji and a verb — so the
/// wait is narrated in it, and the phrase moves every few seconds so a slow tool cannot make the
/// app look frozen. The phrase is presentation, not host state: it never claims to know what the
/// host is doing, only that something is.
public struct WorkingStatus: View {
    /// Whose work this is. With a bot the row wears that bot's face, turning in place of the wheel —
    /// a wheel says something is happening, a face says *which bot* is happening. A caller with no
    /// bot (a room, a host with no bots yet) still gets the wheel.
    public var bot: String?
    /// What that bot is doing, as `AppModel.activity(forBot:)` reports it. Defaulted to `working`
    /// because that is what this row exists to say.
    public var activity: BotAvatarActivity
    /// The bot's stored face, so the row and the roster cannot disagree about which body it wears.
    public var color: String?
    /// The turn this row is standing in for: its duration beside the phrase, counting for as long as
    /// the turn runs. `nil` where the caller has no clock.
    public var clock: TurnClock?
    /// The tool call the bot is running this moment, already in words ("running npm test"), from
    /// `AppModel.currentLiveTool?.phrase`. While it is here it replaces the bare state word, so the
    /// line says what the bot is doing rather than only that it is doing something.
    public var step: String?
    /// Identity of the live call the phrase came from. A different call replaces the phrase at
    /// once; the dwell may only coalesce phrase updates from the same still-active call.
    public var stepToken: String? = nil


    /// One line of the phrase, in points.
    ///
    /// SwiftUI lays a line out at ~1.2 × its point size — the same ratio `TypeScale.chatLineSpacing`
    /// subtracts back out — and the phrase is drawn at `TypeScale.font(Tokens.textMD)`, so this is
    /// *that* font's line height at the user's current text step. It is the unit the face is sized
    /// in; before this the face was a bare 16 pt × 1.15 that happened to look small beside a
    /// kaomoji's ascenders and descenders (owner, 2026-11-29).
    public static var lineHeight: CGFloat { TypeScale.pointSize(Tokens.textMD) * 1.2 }

    /// How tall the face stands against that line: 1.2 × the line height.
    ///
    /// A kaomoji is visually about one line tall but reads as *more*, because its brackets and
    /// arms sit above the cap and below the baseline. At 1.2 × the line the face's mass matches the
    /// glyph mass beside it and the two read as one line rather than as a superscript. Stated as a
    /// ratio, not a size, so the pair keeps its proportion when ⌘+ / ⌘- move the text.
    public static let avatarToLineRatio: CGFloat = 1.2

    /// The face on this line, in points — derived, never a literal.
    public static var avatarSide: CGFloat { lineHeight * avatarToLineRatio }

    /// The gap between the face and the phrase, in points.
    ///
    /// Named because both shells draw this row (the Mac's `StreamingAssistantBubble` and the
    /// phone's `MobileStreamingBubble` both call `WorkingStatus`), so one number keeps them from
    /// drifting apart. It is a gap, not a character: the phrase keeps its own leading and 8 pt of
    /// space was wide enough to read as two objects (owner, 2026-11-29).
    public static let avatarGap: CGFloat = 6

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// One sentence, earned from what the bot is doing — never a rotation of moods.
    ///
    /// This row used to cycle eight kaomoji phrases ("untangling…", "pondering…") every few seconds.
    /// The owner read that as decoration standing where a status belongs: he asked for the words to
    /// say what the work is. The vocabulary is `BotStateWord`'s, so the row, the roster badge, the
    /// pet's balloon and the Live Activity cannot drift apart; the trailing ellipsis is added here
    /// because this row is only drawn while something is in flight.
    public static func phrase(for activity: BotAvatarActivity) -> String {
        // One vocabulary: the word comes from `BotStateWord`, the same table the roster badge, the
        // pet's balloon and the Live Activity read. Only the ellipsis is this row's own, because a
        // finished or paused state has nothing pending to trail off.
        let word = BotStateWord(rawValue: activity.rawValue)?.label ?? "Working"
        switch activity {
        case .idle, .waiting, .blocked, .done: return word
        default: return word + "\u{2026}"
        }
    }

    /// What the row says. A live tool call speaks for the bot ("Running npm test…"); with no live
    /// call in flight the bot's current state word is shown ("Working…", "Thinking…",
    /// "Analysing…"), so the row always carries a word beside the face and clock. A stopped,
    /// failed or finished bot still says its word ("Waiting for you", "Blocked", "Done"), and
    /// those always win over a stale running tool.
    public static func line(for activity: BotAvatarActivity, step: String? = nil) -> String {
        switch activity {
        case .waiting, .blocked, .done, .idle:
            return phrase(for: activity)
        default:
            break
        }
        if let step = step?.trimmingCharacters(in: .whitespacesAndNewlines), !step.isEmpty {
            let words = step.prefix(1).uppercased() + step.dropFirst()
            return words.hasSuffix("\u{2026}") ? words : words + "\u{2026}"
        }
        // No live call to name: fall back to the bot's current state word instead of a blank line.
        return phrase(for: activity)
    }

    /// The shortest time a live call stays on the line before another call may replace it. A fast
    /// tool (a read, a glob) can finish in tens of milliseconds; without a floor its phrase would
    /// flash past unreadably between faster calls.
    public static let minimumDwell: TimeInterval = 1.0

    /// Whether this activity ends the turn's working line (and so drops the held tool phrase).
    public static func isTerminal(_ activity: BotAvatarActivity) -> Bool {
        switch activity {
        case .waiting, .blocked, .done, .idle: return true
        default: return false
        }
    }

    @State private var reel = WorkingStepReel()

    public init(bot: String? = nil,
                activity: BotAvatarActivity = .working,
                color: String? = nil,
                clock: TurnClock? = nil,
                step: String? = nil,
                stepToken: String? = nil) {
        self.bot = bot
        self.activity = activity
        self.color = color
        self.clock = clock
        self.step = step
        self.stepToken = stepToken
    }

    public var body: some View {
        // Centred on the *line*, not on its baseline and not on the top of the block.
        //
        // `.firstTextBaseline` was the earlier rule and it is the reason the face read as a
        // superscript: a face is not text, so SwiftUI falls back to the view's **bottom edge** as
        // its first baseline — which pinned the bottom of the avatar to the words' baseline and put
        // its centre level with the top of the kaomoji, with its bottom floating above the descenders
        // (owner's screenshot, 2026-11-29). Baseline alignment is no better: a kaomoji has tall
        // ascenders *and* descenders, so hanging the face off the baseline looks as wrong as this.
        //
        // The phrase is one line by contract (`.lineLimit(1)` below), so the container's centre is
        // the first line's centre — which is also why a wrapping phrase has to revisit this pair of
        // decisions, not just one: `Tests/test_state_row_alignment.py` pins both.
        HStack(alignment: .center, spacing: Self.avatarGap) {
            if let bot {
                BotAvatarView(identity: bot,
                              color: color,
                              activity: activity,
                              size: Self.avatarSide,
                              // This row is only drawn while a turn is in flight, and the face is
                              // the whole status indicator — so it moves even at this size, past the
                              // house floor that keeps list-sized faces cheap.
                              animates: true,
                              animatingFrom: 0)
            } else {
                SpinningRing(color: Tokens.accent, size: 11, lineWidth: 1.5)
            }

            statusText

            if let clock {
                TurnClockLabel(clock: clock)
                    .font(TypeScale.font(Tokens.textMD))
                    .foregroundStyle(Tokens.textTertiary)
            }
        }
        .padding(.vertical, 2)
        // The row's own words are its accessible name: a terminal state announces its real word
        // ("Waiting", "Blocked", "Done") and a live call announces the call, never a stale
        // "Dunebot is working" while the shimmer has stopped.
        .accessibilityLabel(WorkingStatus.line(for: activity, step: reel.shown))
        // A live call is held on the line until the next one can replace it; between calls the
        // last call stays visible instead of falling back to the state word. Ending the turn
        // clears the hold so the next turn starts crisp.
        .task(id: "\(activity.rawValue)|\(step ?? "")|\(stepToken ?? "")") {
            await holdStep(step, token: stepToken)
        }
        .onChange(of: activity) { _, now in
            if WorkingStatus.isTerminal(now) { reel.clear() }
        }
    }

    /// Feed the view's current live call into the hold. The `.task(id: step)` cancellation makes a
    /// newer call supersede a pending swap; the old phrase stays until the dwell has passed.
    @MainActor
    private func holdStep(_ step: String?, token: String? = nil) async {
        guard let next = WorkingStatus.trimmedStep(step) else {
            // No call is running this instant: immediately drop the present-tense phrase and go
            // back to the real phase word. The dwell may only coalesce two *running* call swaps;
            // it must never keep a completed/aborted tool on the line.
            reel.clear()
            return
        }
        let wait = reel.offer(next, token: token, at: Date())
        guard wait > 0 else { return }
        try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
        guard !Task.isCancelled else { return }
        reel.accept(next, token: token, at: Date())
    }

    /// The step with its edges cut, or nil when there is nothing to say.
    public static func trimmedStep(_ step: String?) -> String? {
        guard let value = step?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty else {
            return nil
        }
        return value
    }

    /// The line itself. When it changes (one tool gives way to the next) the old line reels up and
    /// the new one comes in from below — 0.24 s, fast-out curve, no fade — the way the reference's
    /// activity line turns over. Reduce Motion swaps the words in place.
    @ViewBuilder
    private var statusText: some View {
        let text = WorkingStatus.line(for: activity, step: reel.shown)
        if text.isEmpty {
            // Defensive only: every activity has a word, but an unexpectedly empty line stays
            // empty rather than drawing a blank shimmer.
            EmptyView()
        } else if reduceMotion {
            styledLine(text)
        } else {
            ZStack(alignment: .leading) {
                styledLine(text)
                    .id(text)
                    .transition(.asymmetric(insertion: .move(edge: .bottom),
                                            removal: .move(edge: .top)))
            }
            .clipped()
            .animation(.timingCurve(0.22, 1, 0.36, 1, duration: 0.24), value: text)
        }
    }

    private func styledLine(_ text: String) -> some View {
        // The live shimmer runs across this text while the bot is working; a waiting, failed,
        // finished or resting word holds still. One line by contract: the phrases are short, and
        // a single line is what lets the stack's centre be the *first* line's centre.
        StatusShimmerText(text: text,
                          fontSize: Tokens.textMD,
                          color: Tokens.textMuted,
                          active: shimmering)
            .lineLimit(1)
    }

    /// Whether the row is in a working state (so the shimmer band sweeps the words).
    private var shimmering: Bool {
        switch activity {
        case .waiting, .blocked, .done, .idle: return false
        default: return true
        }
    }
}


/// The live-call line's hold: a call stays visible for at least `minimumDwell`, and the last call
/// kept through the gap until the next one arrives (the row never drops back to the state word
/// between calls). Cleared at the end of the turn.
public struct WorkingStepReel: Equatable, Sendable {
    public private(set) var shown: String?
    private var shownAt: Date?
    private var shownToken: String?

    public init() {}

    /// Offer the current live call. When `token` identifies a *different* call than the one on
    /// the line, the new phrase is accepted at once: dwell is only allowed between updates of
    /// the same genuinely active call. `nil` candidate clears, because no tool is running.
    @discardableResult
    public mutating func offer(_ candidate: String?, token: String? = nil, at now: Date) -> TimeInterval {
        guard let candidate, !candidate.isEmpty else {
            clear()
            return 0
        }
        if candidate == shown {
            if let token { shownToken = token }
            return 0
        }
        if let token, let shownToken, token != shownToken {
            // The representative tool changed: the previous call is no longer current.
            shown = candidate
            shownAt = now
            self.shownToken = token
            return 0
        }
        if token == nil, shownToken != nil {
            shown = candidate
            shownAt = now
            self.shownToken = nil
            return 0
        }
        if shown != nil, let shownAt {
            let elapsed = max(0, now.timeIntervalSince(shownAt))
            if elapsed < WorkingStatus.minimumDwell {
                return WorkingStatus.minimumDwell - elapsed
            }
        }
        shown = candidate
        shownAt = now
        shownToken = token
        return 0
    }

    /// Take the pending candidate once the dwell has passed.
    public mutating func accept(_ candidate: String, token: String? = nil, at now: Date) {
        shown = candidate
        shownAt = now
        shownToken = token
    }

    public mutating func clear() {
        shown = nil
        shownAt = nil
        shownToken = nil
    }
}
