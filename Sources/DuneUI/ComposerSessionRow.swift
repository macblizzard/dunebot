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
/// ## The number is a gauge, not a total
///
/// Asked 2026-12-01, from the shipped 0.1.715 build: the row read `2.0M Tokens`, the conversation's
/// lifetime sum. The owner's other client shows the context gauge — `500k/1M`, how much of the model's
/// window this conversation occupies — and that is what he asked for: **used of window**, the window
/// being the model's own, the `+N` for the turn that just landed still beside it. The sum did not go
/// away; it moved to the tooltip and the accessibility label, where a lifetime cost belongs.
public struct ComposerSessionRow: View, Equatable {
    private let provider: String?
    private let model: String?
    private let used: Int?
    private let limit: Int?
    /// The conversation's running total, as the host sums it (`GET /v1/bots/{bot}/usage` and the
    /// `usage` block on a turn's final frame). Not printed: it is the tooltip and the spoken label,
    /// because a lifetime total is not a gauge and `2.0M Tokens` in this spot was the complaint.
    private let session: Int?
    /// The turn that just landed, drawn as `+1.2k` beside the gauge. Nil before any turn has
    /// reported, and nil again once the next send starts.
    private let turn: Int?
    private let isEnabled: Bool
    /// Opening the picker belongs to the caller — the Mac opens the sheet its bot panel does, the
    /// phone the sheet its drawer does. This row knows none of that.
    private let onOpen: () -> Void

    /// The width reserved for the gauge, in points. Fixed, so `0/1M` and `123k/1M · +1.2k` occupy the
    /// same box and a number landing never moves the row: the text is trailing-aligned inside it and
    /// its right edge — the edge the eye tracks — is the frame's edge. Wide enough for `999k/1M ·
    /// +99k`, which is the widest this row can plausibly print.
    private static let gaugeWidth: CGFloat = 104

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
                .foregroundStyle(Tokens.textMuted)
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.85)
                .frame(width: Self.gaugeWidth, alignment: .trailing)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityLabel(Self.accessibility(gauge: gauge, total: session, turn: turn))
                #if os(macOS)
                .help(tooltip)
                #endif
        }
    }

    /// `123k/1M`, plus the turn that just landed. Never the session total — see `session`.
    private var gauge: String {
        SessionLine.occupancy(used: used, limit: limit, turn: turn)
            ?? SessionLine.occupancy(used: 0, limit: limit, turn: turn)
            ?? SessionLine.noCountYet
    }

    /// What the pointer learns on hover: the same gauge spelled out, and the conversation's own sum
    /// — the number this row used to print, kept where it answers a question instead of replacing one.
    private var tooltip: String {
        var parts: [String] = []
        if let used, let limit, limit > 0 {
            parts.append("\(used) of \(limit) tokens of context in this conversation")
        } else if let used {
            parts.append("\(used) tokens of context in this conversation")
        }
        if let total = SessionLine.tokens(session: session, turn: nil) {
            parts.append("\(total) spent since it started")
        }
        return parts.isEmpty ? "Context usage" : parts.joined(separator: " · ")
    }

    /// VoiceOver hears the gauge and the total, both named: "Context 123k of 1M, plus 150 this turn.
    /// 2.0M tokens spent in this conversation."
    private static func accessibility(gauge: String, total: Int?, turn: Int?) -> String {
        var said = "Context \(gauge)"
        if let turn, turn > 0 { said += ", plus \(turn) this turn" }
        if let total, total >= 0 { said += ". \(total) tokens spent in this conversation" }
        return said
    }
}
