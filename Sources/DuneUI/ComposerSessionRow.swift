import Foundation
import SwiftUI

/// The composer's session row: the model pill at the leading edge, the context count at the trailing
/// one.
///
/// Both halves in one row rather than one inside the other, which is what Mohammad asked for after
/// seeing the count truncate the model name: the pill is as wide as its model needs, the count is as
/// wide as its number needs, and the space between them is the gap — so neither can squeeze the other
/// on a narrow phone. It is still chrome, still outside the text field, and still one line.
public struct ComposerSessionRow: View, Equatable {
    private let provider: String?
    private let model: String?
    private let used: Int?
    private let limit: Int?
    /// The conversation's running total, as the host sums it (`GET /v1/bots/{bot}/usage` and the
    /// `usage` block on a turn's final frame). When it is known it is the number the row prints, and
    /// `used`/`limit` become the fallback for a host that reports a window instead of a sum.
    private let session: Int?
    /// The turn that just landed, drawn as `+1.2k` beside the total. Nil before any turn has
    /// reported, and nil again once the next send starts.
    private let turn: Int?
    private let isEnabled: Bool
    /// Opening the picker belongs to the caller — the Mac opens the sheet its bot panel does, the
    /// phone the sheet its drawer does. This row knows none of that.
    private let onOpen: () -> Void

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
            // The count is *always* drawn, and always the same element. The host's own sum when it
            // has one — the session total, with the turn that just landed beside it — else the
            // window pair it reported (`540k/1M Tokens`), else `0 Tokens`: a fresh host answers
            // `GET /v1/bots/{bot}/usage` with zeros, and a zero is an answer. One line either way,
            // and `fixedSize` plus tabular digits mean a number landing changes the digits, not the
            // row: the text is the right-hand end of the HStack, so it grows leftwards and its
            // right edge — the edge the eye tracks — never moves.
            Text(count)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .monospacedDigit()
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .accessibilityLabel(Self.accessibility(for: count, turn: turn))
        }
    }

    /// The one number the row prints. Three sources, most measured first, and never nil — the
    /// element exists from the first paint, which is what stops it from appearing and jumping.
    private var count: String {
        if let sum = SessionLine.tokens(session: session, turn: turn) { return sum }
        if let window = SessionLine.context(used: used, limit: limit) { return window }
        return SessionLine.noCountYet
    }

    /// VoiceOver hears the same two numbers the eye does, named: "1.2k tokens, plus 150 this turn".
    private static func accessibility(for tokens: String, turn: Int?) -> String {
        guard let turn, turn > 0 else { return "Tokens used, \(tokens)" }
        return "Tokens used this conversation, \(tokens), plus \(turn) this turn"
    }
}
