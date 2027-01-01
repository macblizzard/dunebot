import Foundation
import SwiftUI

#if os(iOS) && canImport(ActivityKit) && canImport(WidgetKit)
import ActivityKit
import WidgetKit

/// The one colour this feature owns: `Theme.carbon`'s accent — `0xCC6543` — restated as a literal
/// because this file must not depend on `DuneUI`: the widget extension is its own process and its
/// own target, and linking the design system (and the package stack behind it) into it to read one
/// integer is how an extension becomes slow to launch.
///
/// It is an **accent and nothing else**: the working/done glyph, keyline and system action tint. The
/// Lock Screen card is intentionally black to match the reference, with white text for contrast.
private enum DuneTurnAccent {
    static let amber = Color(.sRGB, red: 204 / 255, green: 101 / 255, blue: 67 / 255, opacity: 1)

    /// The working word on the Lock Screen card. A clear blue, so an active turn reads at a glance
    /// as "running" rather than as the amber attention the waiting state uses. The island keeps the
    /// amber keyline and word; this accent belongs to the card.
    static let working = Color(.sRGB, red: 0.16, green: 0.49, blue: 1.0, opacity: 1)
}

/// Room the words get inside the system's black Lock Screen card and Dynamic Island.
private enum DuneTurnSpacing {
    /// Card content margins, horizontal and vertical.
    static let cardHorizontal: CGFloat = 8
    static let cardVertical: CGFloat = 8
    /// The island's leading/trailing regions, off the pill's rounded edge.
    static let islandInset: CGFloat = 8
}

/// Where a piece is being drawn.
///
/// Both the Lock Screen card and Dynamic Island use a fixed black background, so both use white ink.
/// The accent is the one colour that works on either.
private enum DuneTurnTone {
    case card
    case island

    var primary: Color {
        switch self {
        case .card: return Color.white
        case .island: return Color.white
        }
    }

    var secondary: Color {
        switch self {
        case .card: return Color.white.opacity(0.72)
        case .island: return Color.white.opacity(0.72)
        }
    }
}

/// The extension's only widget. One turn, drawn in five places: the Lock Screen, and the Dynamic
/// Island's expanded, compact-leading, compact-trailing and minimal presentations.
///
/// Everything here is text and SF Symbols — no images, no remote assets, no measured layout.
///
/// **A compact region owns no width.** The island sizes itself from what its compact slots
/// *report*, so anything there that accepts the proposal widens the pill until it runs under the
/// status bar's clock and battery. The rule is now enforced twice: every compact piece is
/// `.fixedSize()` at the outermost view of the region closure, and **no clock is a live timer**.
/// `Text(date, style: .timer)` is the one view that cannot be pinned — a timer has to be able to
/// render any elapsed value, so it takes the width it is offered and `.fixedSize(horizontal:)` pins
/// nothing. That was the 0.1.639 pill: three-quarters of the screen of black, the mark and the
/// bot's name packed at the leading edge, and the timer's claimed width filling the rest.
/// `DuneTurnElapsed` formats the number instead, so the label's width is its digits.
///
/// **The compact pill says one word, not a number.** `compactLeading` is the mark and the bot's
/// name; `compactTrailing` is the phase word — `Working`, `Needs you`, `Finished` — so a glance at
/// the island answers "what is happening" without expanding it. The elapsed time moved to the
/// expanded trailing, where there is room for digits that grow every minute. Both compact pieces are
/// short strings with an intrinsic width, so the pill is as wide as the mark, the name and the word
/// and cannot grow — the timer that widened it to 82% of the screen was the *live* one.
///
/// **The card is black.** The reference uses an opaque black card and white text in every appearance.
@main
struct DuneTurnLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: DuneTurnAttributes.self) { context in
            DuneTurnLockScreen(state: context.state,
                                 botName: context.attributes.botName,
                                 face: context.state.face ?? context.attributes.face,
                                 isStale: context.isStale)
                // Match the reference's black lock-screen card in both light and dark appearance.
                .activityBackgroundTint(Color.black)
                .activitySystemActionForegroundColor(DuneTurnAccent.amber)
                // A tap on the retained card opens the exact conversation that produced it.
                .widgetURL(context.attributes.deepLink.flatMap { URL(string: $0) })
        } dynamicIsland: { context in
            DynamicIsland {
                // Leading: the bot's own face, so the island says *which* bot before it says
                // anything else — and wears that bot's state while it does. A bot with no drawn
                // avatar falls back to the app's mark inside `DuneTurnAvatar`.
                DynamicIslandExpandedRegion(.leading) {
                    DuneTurnAvatar(state: context.state,
                                     face: context.state.face ?? context.attributes.face,
                                     isStale: context.isStale,
                                     size: 28)
                        .padding(.leading, DuneTurnSpacing.islandInset)
                }
                // Centre: which bot has the message, the status word, and what it is doing — the
                // step line belongs here rather than in `.bottom`. The expanded island's floor is
                // 84 pt, which fits this one row; a second *region* while a turn merely runs is what
                // collapsed the pill into an empty black bar.
                DynamicIslandExpandedRegion(.center) {
                    DuneTurnExpandedCenter(state: context.state,
                                             botName: context.attributes.botName,
                                             isStale: context.isStale)
                }
                // Trailing: the elapsed number, balanced against the mark on the left.
                DynamicIslandExpandedRegion(.trailing) {
                    DuneTurnElapsedLabel(state: context.state, tone: .island)
                        .padding(.trailing, DuneTurnSpacing.islandInset)
                }
                // Bottom: the reply's first lines once there is one, and the earlier tool calls
                // behind the running one — the same trail the Lock Screen card carries.
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 3) {
                        if context.state.phase == .done {
                            DuneTurnSnippet(state: context.state, tone: .island)
                        }
                        DuneTurnTrail(state: context.state, tone: .island)
                    }
                    .padding(.top, 2)
                }
            } compactLeading: {
                // The bot's own face and a handful of letters: enough to answer "which bot" at a
                // glance, small enough that the island keeps the status bar to itself. The face is
                // drawn at 16 pt — the same renderer as the card, so the compact pill and the
                // expanded island cannot show two different bots.
                DuneTurnCompactLead(state: context.state,
                                      face: context.state.face ?? context.attributes.face,
                                      isStale: context.isStale,
                                      botName: context.attributes.botName)
                    .fixedSize()
            } compactTrailing: {
                // The phase word — "Working", "Needs you", "Finished" — and nothing else. Pinned at
                // the region's outermost view so the slot reports its own text's width and no more:
                // a short string with an intrinsic size, which is what the old live timer was not.
                DuneTurnWord(phase: context.state.phase)
                    .fixedSize()
            } minimal: {
                // Minimal is the bot's face when it has one, so the smallest presentation still
                // says *which* bot; a bot with no drawn avatar keeps the phase's symbol, which is
                // the only thing that fits the sensor housing on its own.
                DuneTurnAvatar(state: context.state,
                                 face: context.state.face ?? context.attributes.face,
                                 isStale: context.isStale,
                                 size: 15)
                    .fixedSize()
            }
            .keylineTint(DuneTurnAccent.amber)
        }
    }
}

// MARK: - Pieces

/// The names the card is allowed to print.
///
/// `botName` is a display string the owner chose, and it can be a sentence ("Research assistant, EU
/// policy"). The island's compact slot is roughly the width of a clock face, so the name is cut to
/// `compactLimit` characters *here*, in code, rather than left to `lineLimit`, which would still ask
/// the layout for the whole string's width before truncating what it draws.
private enum DuneTurnNames {
    static let compactLimit = 8

    static func compact(_ name: String) -> String {
        let tidy = name.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard !tidy.isEmpty else { return "" }
        guard tidy.count > compactLimit else { return tidy }
        return String(tidy.prefix(compactLimit)) + "…"
    }
}

/// The app's mark for a turn: an "in progress" bubble while the bot works, a question bubble when
/// it is blocked on the owner, a tick when it is finished.
///
/// It is the mark the card falls back to: a bot with a drawn avatar wears its own face instead (see
/// `DuneTurnAvatar`), and a bot without one keeps exactly the card it always had. The compact pill
/// and `minimal` still draw it whatever the bot has, because a face below `OpenBotAvatarView`'s own
/// animation floor is mud and its width would widen the pill.
///
/// All three symbol names have shipped since iOS 13/15, so none can resolve to the blank box a
/// missing SF Symbol draws. `questionmark.bubble` is the distinguishable one: it has to be obvious
/// at a glance, in the compact pill's leading slot and in `minimal`, that the turn is not moving
/// until he answers — without turning the amber accent into an error colour.
private struct DuneTurnMark: View {
    let phase: DuneTurnAttributes.ContentState.Phase
    var size: CGFloat = 17

    var body: some View {
        Image(systemName: Self.symbol(phase))
            .font(.system(size: size, weight: .semibold))
            .foregroundStyle(DuneTurnAccent.amber)
            .fixedSize()
            .accessibilityHidden(true)
    }

    /// The glyph for a phase. One function, so the mark, the minimal slot and the status line's
    /// symbol cannot disagree about what the island is drawing.
    static func symbol(_ phase: DuneTurnAttributes.ContentState.Phase) -> String {
        switch phase {
        case .working: return "ellipsis.bubble"
        case .needsYou: return "questionmark.bubble"
        case .done: return "checkmark.circle"
        }
    }
}

/// The Lock Screen's status: the phase word with a phase mark, in the card's own ink.
///
/// The card's working state is deliberately blue and carries a sparkle — the owner's reference for
/// the working card — while waiting and finished keep the product's amber accent. The island does
/// not draw this view; it keeps `DuneTurnWord` and `DuneTurnStatusLine` exactly as they were, so
/// the Lock Screen can gain a clearer status without changing the island's width or layout.
private struct DuneTurnCardStatus: View {
    let state: DuneTurnAttributes.ContentState
    let botName: String
    let isStale: Bool

    var body: some View {
        let word = state.outcomeLabel ?? DuneTurnAttributes.ContentState.word(state.phase)
        HStack(spacing: 5) {
            Image(systemName: symbol)
                .font(.caption2)
                .fontWeight(.semibold)
                .foregroundStyle(tint)
            Text(word)
                .font(.caption)
                .fontWeight(.semibold)
                .foregroundStyle(tint)
                .lineLimit(1)
            if !isStale, state.phase == .done, let count = state.stepsText {
                Text("· \(count)")
                    .font(.caption2)
                    .foregroundStyle(DuneTurnTone.card.secondary)
                    .lineLimit(1)
            }
            if !isStale, state.step != word {
                Text("· \(state.step)")
                    .font(.caption2)
                    .foregroundStyle(DuneTurnTone.card.secondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
                    .truncationMode(.tail)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(accessibilityLine)
    }

    private var symbol: String {
        if isStale { return "clock" }
        switch state.phase {
        case .working: return "sparkles"
        case .needsYou: return "questionmark.circle.fill"
        case .done: return "checkmark.circle.fill"
        }
    }

    private var tint: Color {
        if isStale { return DuneTurnTone.card.secondary }
        switch state.phase {
        case .working: return DuneTurnAccent.working
        case .needsYou, .done: return DuneTurnAccent.amber
        }
    }

    private var accessibilityLine: String {
        if isStale { return "Updates unavailable; open to refresh." }
        let word = state.outcomeLabel ?? DuneTurnAttributes.ContentState.word(state.phase)
        let step = state.step == word ? "" : ", \(state.step)"
        return "\(word)\(step)"
    }
}

/// Where the card draws the bot: its own face when it has one, the phase's mark when it does not.
///
/// This is the one branch that decides between the drawn avatar and the glyph, so the Lock Screen
/// card and the expanded island cannot disagree about it — and a bot that never chose an avatar
/// keeps exactly the card it had, down to the symbol's size (0.65 of the slot is the 22 pt the card
/// has always drawn its mark at, so the row's height is the face's, not the glyph's).
///
/// The face itself is `DuneTurnFace`, which draws with the app's renderer and the app's motion;
/// this view only asks the store to resolve one, and the store answers nil for "no face to draw".
private struct DuneTurnAvatar: View {
    let state: DuneTurnAttributes.ContentState
    let face: DuneTurnAttributes.Face?
    let isStale: Bool
    var size: CGFloat = 34

    var body: some View {
        if let prepared = DuneTurnFaceStore.prepare(face) {
            DuneTurnFace(face: prepared,
                           state: OpenBotAvatarState(turn: state),
                           size: size,
                           isStale: isStale)
        } else if let color = face?.classicColor, let shape = face?.classicShape {
            // The family most bots actually wear: the card used to fall through to the symbol here
            // because only a drawn definition counted as a face.
            DuneTurnClassicFace(colorHex: color, shapeIndex: shape, size: size)
        } else {
            DuneTurnMark(phase: state.phase, size: size * 0.65)
        }
    }
}

/// The phase in one word: `Working`, `Needs you`, `Finished`.
///
/// The string comes from `ContentState.word(_:)` — the one place the three words exist — so this
/// view can never be the third vocabulary in a three-process feature. It is drawn in the accent
/// amber in every presentation: the word is the accent's job on this card (the glass underneath is
/// the system's), and `needsYou` therefore reads as *attention*, not as an error.
///
/// Sized for the compact trailing slot: caption2 semibold, one line, and pinned — the widest of the
/// three is "Needs you", and the slot reports exactly that.
private struct DuneTurnWord: View {
    let phase: DuneTurnAttributes.ContentState.Phase

    var body: some View {
        Text(DuneTurnAttributes.ContentState.word(phase))
            .font(.caption2)
            .fontWeight(.semibold)
            .lineLimit(1)
            .foregroundStyle(DuneTurnAccent.amber)
            .fixedSize()
            .accessibilityLabel(DuneTurnAttributes.ContentState.word(phase))
    }
}

/// What the island's compact leading slot shows: the mark, then as much of the bot's name as fits.
///
/// It is `.fixedSize()` on the `HStack` and not just on the pieces: a compact slot is offered the
/// full compact width, and a stack that accepts it is a stack that stretches the pill. Pinning the
/// stack to its ideal size is what keeps the island at the width of its notch plus a few letters —
/// about 60–70 pt for a four-letter name at caption size.
private struct DuneTurnCompactLead: View {
    let state: DuneTurnAttributes.ContentState
    let face: DuneTurnAttributes.Face?
    let isStale: Bool
    let botName: String

    var body: some View {
        HStack(spacing: 4) {
            // The bot's own face at the size the pill can afford. `DuneTurnAvatar` falls back to
            // the phase's mark for a bot with no drawn avatar, so this slot never regresses to a
            // blank disc; the 16 pt frame is the intrinsic width the compact region reports.
            DuneTurnAvatar(state: state, face: face, isStale: isStale, size: 16)
            let label = DuneTurnNames.compact(botName)
            if !label.isEmpty {
                Text(label)
                    .font(.caption2)
                    .fontWeight(.semibold)
                    .lineLimit(1)
                    .foregroundStyle(Color.white)
            }
        }
        .fixedSize()
        .accessibilityElement(children: .combine)
        .accessibilityLabel(botName)
    }
}

/// How long the turn has run, as a formatted string: `1:06`, or `1:02:03` past the hour.
///
/// **Not `Text(_, style: .timer)`.** That style is the one view in this feature that cannot be told
/// its width: it must be able to render any elapsed value, so the layout gives it the width it was
/// offered, and `.fixedSize(horizontal:)` cannot pin a size the text does not have. In the compact
/// trailing slot it therefore widened the island to about 82% of the screen (the mark and the name
/// sat at the leading edge of a mostly empty pill), and on the Lock Screen the same view took the
/// row's whole width and squeezed the name and the step line to nothing — which is why the card was
/// a blank panel until the turn ended and a plain string was drawn in its place.
///
/// A formatted string has real digits, so its ideal width is its content. The app updates the card
/// when the step changes (thinking, a tool, streaming) and at the end, so the number is as fresh as
/// the last snapshot — and the *finished* card freezes at `finishedAt`, which is the honest total.
private struct DuneTurnElapsedLabel: View {
    let state: DuneTurnAttributes.ContentState
    var tone: DuneTurnTone = .card

    var body: some View {
        if let finishedAt = state.finishedAt {
            // A finished card freezes at the honest total in words ("45 s", "2 min"), the HQ
            // shape, instead of a bare clock that looks stopped.
            Text(DuneTurnElapsed.total(from: state.startedAt, to: finishedAt))
                .monospacedDigit()
                .font(.caption2)
                .fontWeight(.medium)
                .foregroundStyle(tone.primary)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .accessibilityLabel("Took \(DuneTurnElapsed.short(from: state.startedAt, to: finishedAt))")
        } else {
            // Running: a real ticking timer. Its width is a hidden all-digits twin, so it ticks
            // without asking the card or the expanded island for more room than the digits need.
            DuneTurnLiveTimer(startedAt: state.startedAt, tone: tone)
                .monospacedDigit()
                .font(.caption2)
                .fontWeight(.medium)
                .fixedSize(horizontal: true, vertical: false)
                .accessibilityLabel("Elapsed \(DuneTurnElapsed.short(from: state.startedAt, to: Date()))")
        }
    }
}

/// A ticking elapsed timer for the Lock Screen card and the expanded island.
///
/// A bare `Text(timerInterval:)` reports the whole proposal it is offered, which is what widened
/// the island and the card in the earlier builds. Here a hidden twin with the widest digits the
/// range can ever produce sets the width; the live timer is an overlay and cannot change layout.
/// Never used in a compact slot — compact trailing stays the status word.
private struct DuneTurnLiveTimer: View {
    let startedAt: Date
    var tone: DuneTurnTone = .card

    var body: some View {
        let now = Date()
        Text(DuneTurnTimerSpan.widest(startedAt: startedAt, now: now))
            .monospacedDigit()
            .fixedSize(horizontal: true, vertical: false)
            .hidden()
            .overlay(alignment: .trailing) {
                Text(timerInterval: startedAt...DuneTurnTimerSpan.end(startedAt: startedAt, now: now),
                     countsDown: false)
                    .monospacedDigit()
                    .lineLimit(1)
            }
            .foregroundStyle(tone.primary)
    }
}

/// The widest digits a running timer can show, so its hidden twin sets a stable width.
private enum DuneTurnTimerSpan {
    /// The activity's own stale ceiling: a timer never runs past it on a card that is still live.
    static let reach: TimeInterval = 8 * 60 * 60
    static let limits: [TimeInterval] = [3_599, 35_999, 359_999, 3_599_999]

    static func end(startedAt: Date, now: Date, reach: TimeInterval = DuneTurnTimerSpan.reach) -> Date {
        let farthest = max(0, now.timeIntervalSince(startedAt)) + reach
        return startedAt.addingTimeInterval(limits.first { farthest < $0 } ?? 3_599_999)
    }

    static func widest(startedAt: Date, now: Date, reach: TimeInterval = DuneTurnTimerSpan.reach) -> String {
        switch end(startedAt: startedAt, now: now, reach: reach).timeIntervalSince(startedAt) {
        case ..<3_600: return "00:00"
        case ..<36_000: return "0:00:00"
        case ..<360_000: return "00:00:00"
        default: return "000:00:00"
        }
    }
}

/// A duration as a clock: `1:06`, or `1:02:03` past the hour (used for accessibility labels).
private enum DuneTurnElapsed {
    static func short(from start: Date, to end: Date) -> String {
        let seconds = max(0, Int(end.timeIntervalSince(start).rounded(.down)))
        if seconds >= 3600 {
            return String(format: "%d:%02d:%02d", seconds / 3600, (seconds % 3600) / 60, seconds % 60)
        }
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }

    /// How long the turn took in words, the HQ shape: "45 s", "2 min", "1 h 5 min".
    static func total(from start: Date, to end: Date) -> String {
        let whole = max(0, Int(end.timeIntervalSince(start).rounded()))
        if whole < 60 { return "\(whole) s" }
        let minutes = whole / 60
        if minutes < 60 { return "\(minutes) min" }
        let hours = minutes / 60
        let rest = minutes % 60
        return rest == 0 ? "\(hours) h" : "\(hours) h \(rest) min"
    }
}

/// The expanded island's centre: the bot's name, the phase word, and the line saying what it is
/// doing.
///
/// The step lives here, next to the name, rather than in `.bottom`, because a *region* added while
/// a turn runs is what collapsed the expanded pill in 0.1.620 (the floor is 84 pt, one row). All
/// three pieces fit one row inside this one region.
private struct DuneTurnExpandedCenter: View {
    let state: DuneTurnAttributes.ContentState
    let botName: String
    let isStale: Bool

    var body: some View {
        let word = DuneTurnAttributes.ContentState.word(state.phase)
        // One line: the bot's name, the word, and what it is doing, side by side. Stacked, the
        // shorter status line hung off the name's left edge and read as a misalignment rather than
        // a subtitle.
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            // No explicit colour: the island's own primary (white) is the legible one.
            Text(botName)
                .font(.subheadline)
                .fontWeight(.semibold)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
            // The word is drawn here, beside the name, so the status line is asked for the step
            // only — one row cannot say "Needs you" twice.
            DuneTurnWord(phase: state.phase)
            // …and the step is drawn only when it adds something. A finished turn's step *is* the
            // word (`doneWords`), so drawing both would read "Finished Finished"; every running
            // turn has a real step and keeps this line.
            if state.step != word {
                DuneTurnStatusLine(state: state,
                                     botName: botName,
                                     isStale: isStale,
                                     tone: .island,
                                     leadsWithWord: false)
                    .layoutPriority(1)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// The state in words: the phase word, then what the bot is doing, from the state the app last sent.
///
/// This used to be a literal — `"Working on your message"` while running, `"Replied"` when done —
/// which is why the card could describe a turn it knew nothing about and still have nothing to say
/// about *this* one. `state.step` is the line the coordinator fills from the model, and it is never
/// empty (`ContentState.stepLine` ends at a neutral word), so the sentence now varies with the turn
/// **and exists from the first frame of it**.
///
/// On the Lock Screen the word leads the line — "Needs you · Running read_file" — because the card
/// has a full width and one line, and the word is the part he scans for. The expanded island draws
/// the word as its own view next to the bot's name and passes `leadsWithWord: false`, so the row
/// says name, word, step instead of saying the word twice.
///
/// The literal survives only as the second floor, for a card requested by a build that predates the
/// field: a redraw of that activity decodes a missing `step`, and the word is what it draws instead
/// of a blank line. Staleness is not an error: it means the app has not been able to update the card
/// (it was killed, or the turn is taking longer than the app promised), so the sentence steps back to
/// what is still true instead of claiming work that may have stopped.
private struct DuneTurnStatusLine: View {
    let state: DuneTurnAttributes.ContentState
    let botName: String
    let isStale: Bool
    var tone: DuneTurnTone = .card
    /// Whether this line prints the phase word itself. False in the expanded island, where the word
    /// is drawn beside the bot's name.
    var leadsWithWord: Bool = true
    /// Whether the line leads with its phase symbol.
    ///
    /// True in the island, where the symbol is the only phase mark in the region. **False on the
    /// Lock Screen card**, which draws `DuneTurnMark` beside the column: a leading glyph there
    /// pushed "Working…" one symbol-width right of `DUNEBOT`, giving the card two left edges.
    var showsSymbol: Bool = true

    var body: some View {
        HStack(spacing: 5) {
            if showsSymbol {
                Image(systemName: symbol)
                    .font(.caption2)
                    .foregroundStyle(isStale ? tone.secondary : DuneTurnAccent.amber)
            }
            Text(line)
                .font(.caption2)
                .foregroundStyle(tone.secondary)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                // Tail, explicitly: the step is the end of the sentence, and a mid-word truncation
                // would read as a second, shorter sentence.
                .truncationMode(.tail)
                // The line the card exists for: it keeps its height even when the row is tight, so
                // a running turn can never render as a panel with no words on it.
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    private var symbol: String {
        switch state.phase {
        case .working: return isStale ? "clock" : "circle.dotted"
        case .needsYou: return "questionmark.circle.fill"
        case .done: return "checkmark.circle.fill"
        }
    }

    /// The word, then the step — or just the step where the word is drawn separately.
    ///
    /// `step == word` is the floor rather than a real step (only a card from a build with no `step`
    /// decodes to it), and printing "Working · Working" would be worse than saying it once.
    private var line: String {
        let word = state.outcomeLabel ?? DuneTurnAttributes.ContentState.word(state.phase)
        if isStale { return "Updates unavailable; open to refresh." }
        let step = state.step
        let doing = (step.isEmpty || step == word) ? "" : step
        guard leadsWithWord else { return doing.isEmpty ? word : doing }
        return doing.isEmpty ? word : "\(word) · \(doing)"
    }
}

/// The calls that ran before the one running now: a small tick, the call's own phrase, and the
/// count while the turn is still working. Same white ink as every other island piece.
private struct DuneTurnTrail: View {
    let state: DuneTurnAttributes.ContentState
    var tone: DuneTurnTone = .card

    var body: some View {
        let recent = state.recent
        if !recent.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(Array(recent.enumerated()), id: \.offset) { _, words in
                    HStack(spacing: 4) {
                        Image(systemName: "checkmark")
                            .font(.system(size: 8, weight: .semibold))
                        Text(DuneStepTrail.finished(words))
                            .font(.caption2)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    .foregroundStyle(tone.secondary)
                }
                if state.phase == .working, state.steps > 0 {
                    Text(DuneStepTrail.count(state.steps))
                        .font(.caption2)
                        .fontWeight(.medium)
                        .foregroundStyle(tone.secondary)
                }
            }
            .accessibilityElement(children: .combine)
        }
    }
}

/// The first line or two of the reply, when there is one.
///
/// It draws *nothing* while the turn runs or when the coordinator had no text: an empty snippet is
/// an honest "no reply yet", while a placeholder ("Working…") would be a second status line saying
/// what the one above it already says. `state.replySnippet` is already flattened and capped by the
/// attributes type, so the only job here is the two-line limit.
private struct DuneTurnSnippet: View {
    let state: DuneTurnAttributes.ContentState
    var tone: DuneTurnTone = .card

    var body: some View {
        let snippet = state.replySnippet
        if state.phase == .done, !snippet.isEmpty {
            Text(snippet)
                .font(.caption2)
                .foregroundStyle(tone.secondary)
                .lineLimit(2)
                .truncationMode(.tail)
                .multilineTextAlignment(.leading)
                .accessibilityLabel("Reply: \(snippet)")
        }
    }
}

/// The Lock Screen row: the bot's face and name, the brand, the request it is answering, and how far
/// through the agent's own task list it is.
///
/// The working card is the owner's reference: a clear blue status with a sparkle, `Dunebot` at the
/// top right, then the bot, the message actually sent, and `Step 3 of 4` from the real `TodoBoard`.
/// Those details are card-only — the island keeps its existing compact and expanded layout — and
/// every one of them is conditional: no request row without a user row, no progress line without a
/// board. Nothing here invents a sentence to fill a gap.
///
/// **One hard left edge.** The owner's screenshot (2026-11-24) showed two left edges inside one
/// card: `DUNEBOT` started at the column's edge and `Working · …` started one glyph-width right of
/// it, because the status line led with its phase symbol. The card is now one leading column, and
/// the status mark sits beside the blue word rather than indenting a second line.
///
/// **The elapsed number stays.** It is the same `DuneTurnElapsedLabel` the card always drew, moved
/// under the brand at the top right so the message and progress have the full width below.
private struct DuneTurnLockScreen: View {
    let state: DuneTurnAttributes.ContentState
    let botName: String
    let face: DuneTurnAttributes.Face?
    let isStale: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 10) {
                DuneTurnAvatar(state: state, face: face, isStale: isStale)
                VStack(alignment: .leading, spacing: 2) {
                    Text(botName)
                        .font(.subheadline)
                        .fontWeight(.semibold)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .foregroundStyle(DuneTurnTone.card.primary)
                    DuneTurnCardStatus(state: state, botName: botName, isStale: isStale)
                    DuneTurnTrail(state: state, tone: .card)
                }
                .fixedSize(horizontal: false, vertical: true)
                .layoutPriority(1)
                Spacer(minLength: 8)
                VStack(alignment: .trailing, spacing: 3) {
                    Text("Dunebot")
                        .font(.caption2)
                        .fontWeight(.semibold)
                        .lineLimit(1)
                        .foregroundStyle(DuneTurnTone.card.secondary)
                    DuneTurnElapsedLabel(state: state, tone: .card)
                }
            }

            if !state.requestSnippet.isEmpty {
                Text(state.requestSnippet)
                    .font(.caption)
                    .foregroundStyle(DuneTurnTone.card.primary)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityLabel("Request: \(state.requestSnippet)")
            }

            if let progress = state.taskProgressText {
                Text(progress)
                    .font(.caption2)
                    .fontWeight(.medium)
                    .monospacedDigit()
                    .foregroundStyle(DuneTurnTone.card.secondary)
                    .lineLimit(1)
                    .accessibilityLabel(progress)
            }

            DuneTurnSnippet(state: state, tone: .card)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, DuneTurnSpacing.cardVertical)
        .padding(.horizontal, DuneTurnSpacing.cardHorizontal)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(accessibilityLine)
    }

    /// The snippet is read after the sentence rather than as a separate element: VoiceOver announces
    /// the card as one thing, and the words of the reply are the reason the owner raised his phone.
    /// The request and the board position are read when the card has them, because they are the two
    /// new pieces the Lock Screen shows.
    private var accessibilityLine: String {
        let snippet = state.replySnippet
        let said = snippet.isEmpty ? "" : " \(snippet)"
        let request = state.requestSnippet.isEmpty ? "" : " Request: \(state.requestSnippet)."
        let progress = state.taskProgressText.map { " \($0)." } ?? ""
        if isStale {
            return "Dunebot. Updates unavailable; open to refresh.\(request)\(progress)"
        }
        let word = state.outcomeLabel ?? DuneTurnAttributes.ContentState.word(state.phase)
        switch state.phase {
        case .done:
            return "Dunebot. \(word). \(botName): \(state.step).\(request)\(progress)\(said)"
        // The word is its own sentence because it is the reason he is looking at the phone; the
        // step follows it. `needsYou` and `working` read the same, and stay explicit so a fourth
        // phase cannot be added without this line being considered.
        case .needsYou, .working:
            return "Dunebot. \(word). \(botName): \(state.step).\(request)\(progress)"
        }
    }
}
#endif
