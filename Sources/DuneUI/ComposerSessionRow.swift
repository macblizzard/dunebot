import Foundation
import SwiftUI

/// The composer's session row: the model pill at the leading edge, the context gauge at the trailing
/// one.
///
/// Both halves in one row rather than one inside the other, which is what Mohammad asked for after
/// seeing the count truncate the model name: the pill is as wide as its model needs, the count is as
/// wide as its number needs, and the space between them is the gap — so neither can squeeze the other
/// on a narrow phone. It is still chrome, still outside the text field, and still one line.
///
/// ## The number is the context gauge, and only that
///
/// Asked 2026-12-01, from the shipped 0.1.715 build: the row read `2.0M Tokens`, the conversation's
/// lifetime sum. The owner's other client shows the context gauge — `500k/1M`, how much of the model's
/// window this conversation occupies — and that is what he asked for: **used of window**, the window
/// being the model's own.
///
/// The next pass put the turn that just landed beside it (`· +150k`), meaning "this turn's own
/// tokens". Asked again from the shipped 0.1.718 build, with the row reading `263k/1M · +150k`: that
/// tail is the frame's `input_tokens + output_tokens`, and a cached prompt re-reads the whole
/// conversation, so the tail is dominated by the cache and reads as if the context had grown by half a
/// million. A gauge is one number. **The row prints `used/limit` and nothing else.**
///
/// Nothing is lost, only moved: the conversation's lifetime total and the last turn's own tokens are
/// in the tooltip and in the accessibility label, where a cost belongs — available, not in the way.
public struct ComposerSessionRow: View, Equatable {
    private let provider: String?
    private let model: String?
    private let used: Int?
    private let limit: Int?
    /// The conversation's running total, as the host sums it (`GET /v1/bots/{bot}/usage` and the
    /// `usage` block on a turn's final frame). Not printed: it is the tooltip and the spoken label,
    /// because a lifetime total is not a gauge and `2.0M Tokens` in this spot was the complaint.
    private let session: Int?
    /// The turn that just landed. **Never printed on the row** — a `+150k` there is mostly the
    /// prompt's cache re-read and reads as growth. It is named in the tooltip and the label.
    private let turn: Int?
    private let isEnabled: Bool
    /// Opening the picker belongs to the caller — the Mac opens the sheet its bot panel does, the
    /// phone the sheet its drawer does. This row knows none of that.
    private let onOpen: () -> Void

    /// The width reserved for the gauge, scaled with the text style so accessibility sizes do not
    /// clip or shrink the open-window figure. Trailing-aligned so a changing digit does not move
    /// the row's outer edge.
    @ScaledMetric(relativeTo: .caption) private var gaugeWidth: CGFloat = 68

    public init(provider: String?,
                model: String?,
                used: Int?,
                limit: Int?,
                session: Int? = nil,
                turn: Int? = nil,
                isEnabled: Bool = true,
                onOpen: @escaping () -> Void) {
        self.provider = provider
        self.model = model
        self.used = used
        self.limit = limit
        self.session = session
        self.turn = turn
        self.isEnabled = isEnabled
        self.onOpen = onOpen
    }

    /// The seven values that decide what is drawn; the closure is left out because it is rebuilt on
    /// every parent body pass and comparing it would defeat `.equatable()` entirely.
    public static func == (lhs: ComposerSessionRow, rhs: ComposerSessionRow) -> Bool {
        lhs.provider == rhs.provider
            && lhs.model == rhs.model
            && lhs.used == rhs.used
            && lhs.limit == rhs.limit
            && lhs.session == rhs.session
            && lhs.turn == rhs.turn
            && lhs.isEnabled == rhs.isEnabled
    }

    public var body: some View {
        HStack(spacing: 8) {
            ComposerModelPill(provider: provider,
                              model: model,
                              isEnabled: isEnabled,
                              onOpen: onOpen)
            Spacer(minLength: 8)
            // The gauge is *always* drawn, and always the same element. Both numbers come from the
            // host: `used` from the newest turn's usage, `limit` from the model's context window
            // (`GET /v1/models`'s `context_window`, which the usage route also folds into `context`).
            // Before any turn the host answers `0` for the numerator and still knows the window, so a
            // fresh chat reads `0/1M` — an answer, drawn from the first paint, rather than a blank
            // that fills in and nudges the row when the first turn lands.
            //
            // `monospacedDigit` keeps a digit a digit; the fixed frame keeps the element the same
            // size whatever it says, so the right edge never moves.
            Text(gauge)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(used == nil ? Tokens.textDim : Tokens.textMuted)
                .monospacedDigit()
                .lineLimit(1)
                .frame(width: gaugeWidth, alignment: .trailing)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityLabel(used == nil
                                    ? "Context usage not reported"
                                    : Self.accessibility(gauge: gauge, used: used, limit: limit,
                                                         total: session, turn: turn))
                #if os(macOS)
                .help(tooltip)
                #endif
        }
    }

    /// `123k/1M` — the conversation's occupancy of the model's window. Never the session total, and
    /// never the turn's delta: one number, from `SessionLine.context`, which is the same pair the
    /// iPhone and the web page print. With no window from the host it is `123k` alone — a made-up
    /// `1M` would be a number a reader would trust.
    private var gauge: String {
        SessionLine.context(used: used, limit: limit) ?? SessionLine.unknownCount
    }

    /// What the pointer learns on hover: the gauge spelled out, this turn's own tokens, and the
    /// conversation's sum — the two numbers this row used to print, kept where they answer a question
    /// instead of replacing one.
    private var tooltip: String {
        var parts: [String] = []
        if let used, let limit, limit > 0 {
            parts.append("\(used) of \(limit) tokens of context in this conversation")
        } else if let used {
            parts.append("\(used) tokens of context in this conversation")
        }
        if let turn, turn > 0 {
            parts.append("\(TokenCount.short(turn)) tokens in the last turn")
        }
        if let total = SessionLine.tokens(session: session, turn: nil) {
            parts.append("\(total) spent since it started")
        }
        return parts.isEmpty ? "Context usage" : parts.joined(separator: " · ")
    }

    /// VoiceOver hears the gauge, the turn and the total, all named: "Context 123k of 1M, plus 150k
    /// this turn. 2.0M tokens spent in this conversation."
    private static func accessibility(gauge: String, used: Int?, limit: Int?,
                                      total: Int?, turn: Int?) -> String {
        var said: String
        if used == 0, let limit, limit > 0 {
            said = "Context 0 of \(limit) tokens, an empty conversation"
        } else {
            said = "Context \(gauge)"
        }
        if let turn, turn > 0 { said += ", plus \(TokenCount.short(turn)) this turn" }
        if let total, total >= 0 { said += ". \(total) tokens spent in this conversation" }
        return said
    }
}
