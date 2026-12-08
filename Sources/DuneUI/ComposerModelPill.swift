import Foundation
import SwiftUI

/// What the composer's chrome says about the session: `provider/model`, and how full its context is.
///
/// **One rendering for two apps.** The owner photographed a line reading
/// `Opencode-Go/Deepseek-v4.1-flash   |   540k/1M Tokens` over the compose box and asked for it on
/// both apps, tastefully. The phone already owned one half of the rule — `TokenCount`, the same
/// `540k` / `1M` the header prints — and the Mac owned none of it, so the two would have drifted the
/// moment either was edited. Both now print through these two functions.
public enum SessionLine {
    /// `opencode-go/deepseek-v4.1-flash`.
    ///
    /// The host's catalogue names the running model (`deepseek-v4.1-flash`) and its provider
    /// (`opencode-go`) as two fields, and a name that already carries a slash is left alone rather
    /// than prefixed twice. An empty provider is not invented: the model is printed on its own.
    public static func model(provider: String?, model: String?) -> String? {
        let name = (model ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return nil }
        guard !name.contains("/") else { return name }
        let slug = (provider ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !slug.isEmpty else { return name }
        return "\(slug)/\(name)"
    }

    /// `123k/1M` — the conversation's occupancy of the model's window, `TokenCount`'s rule, so the
    /// composer and every other count in the app cannot disagree.
    ///
    /// This replaced `540k/1M Tokens` and, before it, a bare session total. The owner's other client
    /// shows a context gauge — how much of the window is used — and `2.0M Tokens` was answering a
    /// question nobody asked: the lifetime cost of the chat, printed as if it were its size.
    ///
    /// Both halves come from the host: `used` from the newest turn's usage, `limit` from the model's
    /// own context window in the catalogue. `0` is a measurement (an empty conversation); `nil` is
    /// "the host has not said", and only then is there no line — a made-up `1M` is exactly the kind
    /// of number a reader would trust.
    ///
    /// **This is the only thing the composer's row prints.** The row briefly wrapped it with a
    /// `· +1.2k` tail for the turn that had just landed. That tail was the frame's `input_tokens +
    /// output_tokens`, and on a cached prompt it is dominated by the cache re-read of the whole
    /// conversation — so the row read `263k/1M · +150k` and described a context that had grown by
    /// half a million tokens. It is noise beside a gauge. Asked 2026-12-01, from the shipped 0.1.718
    /// build: gone. The turn's own tokens still answer a question, so they live in the row's tooltip
    /// and its accessibility label, not on the row.
    public static func context(used: Int?, limit: Int?) -> String? {
        // `0` is not worth drawing: an empty window and "this driver never reports usage" look the
        // same on screen, and `0/1M` beside a conversation full of turns reads as a fault. The host
        // now answers `null` for the second case; this guard also covers an older host's `0`.
        guard let used, used > 0 else { return nil }
        guard let limit, limit > 0 else { return TokenCount.short(used) }
        // A figure past the window is at limit, and says so: `9.5M/1M` is not a measurement any
        // window can have, and a row that prints it teaches the reader to stop trusting the row.
        // The true figure is not lost — the composer's tooltip and accessibility label spell out
        // `\(used) of \(limit)`, which is where an exact number belongs.
        guard used <= limit else { return "over \(TokenCount.short(limit))" }
        return "\(TokenCount.short(used))/\(TokenCount.short(limit))"
    }

    /// `12.4k Tokens` — the conversation's running total — and `· +1.2k` when a turn just landed.
    ///
    /// The total is the host's own sum over the conversation's turns (`GET /v1/bots/{bot}/usage`,
    /// and the `usage` block on a turn's final frame); the tail is that frame's own tokens. Both
    /// numbers come from the host. A total the host measured as **0** is printed as `0 Tokens`: it
    /// is an answer (nothing has run in this conversation yet), and printing it from the first
    /// paint is what keeps the count from appearing out of nowhere. `nil` — the host has not said —
    /// is the only value that has no line here, and the row has its own fallbacks for it.
    ///
    /// No longer what the composer's row prints — see `context`. It survives for the tooltip and
    /// the accessibility label, which is where a lifetime total belongs: available, not in the way.
    /// The composer passes `turn: nil` and speaks the turn in words (`tokens in the last turn`), so
    /// the `+N` tail here is for a caller that wants the pair in one string — never the row.
    public static func tokens(session: Int?, turn: Int?) -> String? {
        guard let session, session >= 0 else { return nil }
        let total = "\(TokenCount.short(session)) Tokens"
        guard let turn, turn > 0 else { return total }
        return "\(total) · +\(TokenCount.short(turn))"
    }

    /// What the row prints when the host has said nothing yet and there is no window to print
    /// either: a measured zero, so the first number to land changes the digits and not the element.
    /// The row is never blank, and nothing is invented — this is the zero the host would answer with
    /// anyway (`GET /v1/bots/{bot}/usage` on a fresh bot).
    public static let noCountYet = "0"
}

/// The session's model — and the door to its picker — as a pill in the composer's own control row.
///
/// It began as a line *over* the capsule. Mohammad's sample (2026-11-24) put it where it belongs:
/// **inside** the composer, in the same row as the paperclip and the send arrow, immediately right
/// of the attach control — a dark rounded pill with a small tinted round glyph, the model in
/// semibold, the context count quieter beside it, and a chevron. That makes it part of the control
/// rather than text sitting near it, and the field above keeps its own height and padding exactly:
/// the pill is a *sibling* in the row, never an overlay over the text.
///
/// Four rules survive from the line, because they are what kept it out of the reader's way:
///
/// * **it never wraps or grows.** One line; `ViewThatFits` drops the token count on a narrow window
///   and keeps the model name and the chevron, because the model is the half that identifies the
///   conversation. The name itself truncates at the tail rather than widening the row.
/// * **it cannot repaint while typing.** It reads four values and nothing else — no draft, no
///   geometry — and it is `Equatable` (the action closure is excluded: the four values already
///   identify what is drawn), so `Composer` applies `.equatable()` and a keystroke that changes only
///   the field does not lay the pill out again.
/// * **the whole pill is one button.** The chevron is part of it, not a second control: the glyph,
///   the name, the count and the chevron all open the *existing* model picker for this bot, which
///   the caller supplies. There is no picker in here.
/// * **it is chrome, so it looks like chrome.** The app's own fill (`Tokens.control`), lightened
///   under the pointer on the Mac — and under keyboard focus, where the system would otherwise
///   draw its accent ring — with the shared press feedback (`PressableButtonStyle`) — no
///   underline, no accent text, no link affordance anywhere in it.
public struct ComposerModelPill: View, Equatable {
    private let provider: String?
    private let model: String?
    private let isEnabled: Bool

    /// Why the pill says what it says, when the answer did not come straight from the host's
    /// binding: the reason the binding could not be read, or which fallback spoke. Drawn as the
    /// pill's tooltip — a pill reading `Model` with no reason is what cost builds to chase.
    private let note: String?
    /// Opening the picker is the caller's business: the Mac opens the same sheet the bot panel's
    /// Model row does, the phone the same sheet its drawer does. This view knows none of that.
    private let onOpen: () -> Void

    /// Pointer hover, for the Mac. `@State` inside an `Equatable` view is still invalidated by the
    /// pointer — equality only decides whether the *caller's* re-render reaches this body.
    @State private var isHovered = false

    /// Keyboard focus. The pill is a tab stop, and the system's answer to a focused button is the
    /// accent ring, which this app never wears (`duneFocusQuiet()`); the pill's own answer is the
    /// same one step the pointer gets, so a keyboard user still sees where they are.
    @FocusState private var isFocused: Bool

    public init(provider: String?,
                model: String?,
                isEnabled: Bool = true,
                note: String? = nil,
                onOpen: @escaping () -> Void) {
        self.provider = provider
        self.model = model
        self.isEnabled = isEnabled
        self.note = note
        self.onOpen = onOpen
    }

    /// The four values that decide what is drawn. The closure is deliberately left out: it is
    /// rebuilt on every parent body pass, and comparing it would defeat `.equatable()` entirely.
    public static func == (lhs: ComposerModelPill, rhs: ComposerModelPill) -> Bool {
        lhs.provider == rhs.provider
            && lhs.model == rhs.model
            && lhs.isEnabled == rhs.isEnabled
            && lhs.note == rhs.note
    }

    /// The tinted round glyph's side. The pill's height is the row's own control height, given by
    /// `Composer`, so the lozenge is level with the paperclip and the send arrow.
    private var glyphSide: CGFloat { 16 }

    /// The words a pill with nothing to name still wears. The pill is a *door*, and a door that
    /// vanishes when the host has not answered is a picker nobody can reach — which is exactly what
    /// a fresh host used to do (no pin, so no name, so no pill).
    public static let unnamedPill = "Model"

    public var body: some View {
        // Never absent: `provider`/`model` resolve to the roster's pin, the catalogue's default or
        // the driver's name on the app side (`AppModel.loadModelLabel`), and a host that answered
        // none of the three still gets the door with a plain word on it.
        let name = SessionLine.model(provider: provider, model: model) ?? Self.unnamedPill

        Button(action: onOpen) {
            HStack(spacing: 5) {
                glyph
                // The pill holds the model alone. The context count is its own text at the far
                // right of the same row (`ComposerSessionRow`), so neither half can squeeze the
                // other: the name truncates here, the count keeps its room there.
                modelName(name)
                chevron
            }
            .padding(.horizontal, 12)
            // Fills the row's control height — the row's height is the pill's height.
            .frame(maxHeight: .infinity)
            // Dark lozenge, no border: the fill the bar composer already uses, one step lighter
            // under the pointer — and on keyboard focus, which is why focus needs no rim here
            // and gets none: a rim inside the field would read as a text field inside the field.
            .background(Capsule().fill(isEnabled && (isHovered || isFocused) ? Tokens.controlHover
                                                                            : Tokens.control))
            .contentShape(Capsule())
        }
        .buttonStyle(PressableButtonStyle())
        // Focus lands and draws the pill's own fill; the system's accent ring does not.
        .focused($isFocused)
        .onHoverCompat { isHovered = $0 }
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.55)
        .help(note ?? "")
        .lineLimit(1)
        // One element to VoiceOver. The count is announced by the row that draws it, not here.
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Model \(name)")
        .accessibilityHint("Opens this bot's model picker")
        .accessibilityAddTraits(.isButton)
        .duneFocusQuiet()
        #if os(macOS)
        .help("Model: \(name)")
        #endif
    }

    private func modelName(_ name: String) -> some View {
        Text(name)
            .font(TypeScale.font(TypeScale.label, weight: .semibold))
            .foregroundStyle(Tokens.textPrimary)
            .lineLimit(1)
            .truncationMode(.tail)
    }

    /// A small round tinted glyph, so the pill reads as the session's fact rather than a menu title.
    private var glyph: some View {
        ZStack {
            Circle().fill(Tokens.accentSoft)
            Image(systemName: "cpu")
                .font(.system(size: 8, weight: .semibold))
                .foregroundStyle(Tokens.accentText)
        }
        .frame(width: glyphSide, height: glyphSide)
        .accessibilityHidden(true)
    }

    /// Part of the pill's one button, never a control of its own.
    private var chevron: some View {
        Image(systemName: "chevron.down")
            .font(.system(size: 7, weight: .semibold))
            .foregroundStyle(Tokens.textTertiary)
            .accessibilityHidden(true)
    }

}
