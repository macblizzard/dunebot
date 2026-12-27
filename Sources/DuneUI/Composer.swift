import Foundation
import SwiftUI
#if os(macOS)
import AppKit
#endif

/// The composer's one audio control.
///
/// Two gestures, two promises: **tap** opens the hands-free conversation, **hold** dictates into
/// the draft and sends nothing. The caller supplies the appearance and both actions, because only
/// the two controllers know which of them owns the microphone; the composer knows only that there
/// is one control and what each gesture means.
///
/// `onTap` is the whole of the conversation's verb — start it when it is off, end it when it is on
/// — and `onHold` is the whole of dictation's. Neither may run while the other does: the shells
/// close one before opening the other, which is the single rule that keeps two captures off one
/// microphone.
public struct ComposerVoiceButton {
    /// The glyph. The loop's waveform at rest; the recorder's stop square while it records.
    public var systemImage: String
    public var tint: Color?
    /// Names both actions while idle ("Voice conversation; hold to dictate") and the state that is
    /// running while one of them is.
    public var label: String
    public var isEnabled: Bool
    public var onTap: () -> Void
    public var onHold: () -> Void

    public init(systemImage: String,
                tint: Color? = nil,
                label: String,
                isEnabled: Bool = true,
                onTap: @escaping () -> Void,
                onHold: @escaping () -> Void) {
        self.systemImage = systemImage
        self.tint = tint
        self.label = label
        self.isEnabled = isEnabled
        self.onTap = onTap
        self.onHold = onHold
    }
}

/// The message field.
///
/// It owns no state but its focus: the draft is the caller's binding, so a screen can
/// restore it per session and keep a failed send in place. `onSend` fires only when the
/// field has something to send; the screen clears the draft on success. While a turn is
/// running the send control becomes an interrupt, which is the contract the turn client
/// exposes (`submit` / `interrupt`, never both at once).
public struct Composer: View {
    @Binding private var text: String

    private let placeholder: String
    private let isSending: Bool
    private let isDisabled: Bool
    private let queuedCount: Int
    private let hasAttachments: Bool
    private let showsAttach: Bool
    private let hint: String?
    /// The session's model, drawn as a pill in the control row — right of the paperclip, on the
    /// same line as the send arrow.
    ///
    /// It is a row *sibling*, not an overlay and not a strip above the card: the field's own height
    /// and padding are the field's, and a pill that lives beside the text cannot cover a character
    /// of it however long the message gets. The caller supplies the values and the action, so this
    /// view still knows nothing about pickers — and `Composer` applies `.equatable()` for both
    /// apps, so a keystroke cannot re-lay it out.
    private let sessionRow: ComposerSessionRow?
    private let onSend: () -> Void
    private let onAttach: (() -> Void)?
    private let onInterrupt: (() -> Void)?
    /// Files and pictures pasted or dropped into the field. Nil where the caller has no attach
    /// path (the phone takes them through its own picker).
    private let onAttachItems: (([ComposerAttachment]) -> Void)?
    /// A popover the paperclip itself anchors, rather than one hung off the whole card.
    ///
    /// The Mac's attach menu is a two-item popover, and presenting it from the composer's outer
    /// frame put it under the *field* — nowhere near the clip that opened it. Both halves are
    /// optional so the phone, which pushes a sheet, passes neither.
    private let attachPopoverPresented: Binding<Bool>?
    private let attachPopoverContent: AnyView?
    /// A picked slash command. Callers that own a native panel for a command handle it here; without
    /// one, the composer completes the command into the field and lets the user send it.
    private let onCommand: ((DuneCommand) -> Void)?
    /// The actions this shell performs itself, so pressing Return on an exact bare verb runs it
    /// instead of sending the word to the host. The set must name only what `onCommand` really
    /// answers: a bare command the shell cannot act on (`/status`, `/memory`, and on the phone also
    /// `/model` and `/reasoning`) has to fall through and be **sent** — an interception nobody
    /// answers leaves the invocation in the field, the popup re-matches it, and every further
    /// Return re-runs `choose` while the command never completes. Nil keeps the older rule of
    /// intercepting every native action.
    private let nativeActions: Set<DuneCommandAction>?

    /// The one audio control: a tap opens the hands-free conversation, a hold dictates.
    ///
    /// It used to be two — a microphone and a waveform — and the row they shared read as crowded:
    /// two glyphs on the same line as the paperclip, the clear button and the send arrow, one of
    /// which had to be explained. One control, two gestures, one accessibility element. The caller
    /// supplies the glyph and the tint because only the controllers know which one owns the
    /// microphone, so this view still knows nothing about `VoiceController` or
    /// `VoiceLoopController` — only that an audio control exists and what its two gestures mean.
    private let voice: ComposerVoiceButton?
    /// An optional header rendered inside the composer card above the field — the phone's
    /// "Replying to …" strip. Inside the same glass card, so the banner and field read as one
    /// composer instead of a floating label over a separate capsule.
    private let replyHeader: AnyView?

    @FocusState private var focused: Bool
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    /// A screen that wants to drive the caret itself — the phone's conversation, which has to raise
    /// the keyboard the moment a resume lands — passes its own `@FocusState` here. The composer then
    /// reads *and writes* that one, so the screen and the field cannot hold two different answers to
    /// "is the field focused". Nil on the Mac, whose editor reports its own first responder
    /// (`editorFocused` below) because `@FocusState` cannot see an `NSViewRepresentable`.
    private let externalFocus: FocusState<Bool>.Binding?

    /// A tap that arrived while the field was disabled — a conversation still opening, so the field
    /// never became first responder. UIKit records nothing at all in that case, which is why the
    /// first tap after a cold start did nothing and the keyboard only came up on the second one.
    @State private var wantsFocusWhenReady = false

    /// Settings → Chat. Read here by the same key the settings screen writes, so the two cannot
    /// disagree about it.
    @AppStorage(ComposerPreferences.dismissKeyboardOnSendKey)
    private var dismissKeyboardOnSend = ComposerPreferences.defaultDismissKeyboardOnSend

    /// Whether this device has already been told what the voice control's two gestures are.
    ///
    /// Per device, in `UserDefaults`, so it is said once and never again: the gesture is a lesson
    /// worth one line under the first composer that can use it, and a lecture worth none after that.
    @AppStorage(ComposerPreferences.voiceHintSeenKey)
    private var voiceHintSeen = false

    /// True while a finger is down on the voice control, so the press reads as a press. The
    /// long press owns it: it is the only gesture that lives for the whole touch.
    @GestureState private var isVoicePressing = false

    #if os(macOS)
    /// The text view reports its own first-responder state: `@FocusState` cannot see an
    /// `NSViewRepresentable`, and the border colour is driven by focus.
    @State private var editorFocused = false
    /// The height the editor asks for, so the card grows a line at a time.
    @State private var editorHeight: CGFloat = 34
    #endif

    /// True when the field is a capsule floating over content rather than a bar sitting under it:
    /// no stroke, a translucent fill and a shadow, so the text behind it reads as passing
    /// underneath instead of the field reading as a box drawn on top.
    public var floats: Bool

    public init(text: Binding<String>,
                floats: Bool = false,
                placeholder: String = "Ask Dunebot anything",
                isSending: Bool = false,
                isDisabled: Bool = false,
                queuedCount: Int = 0,
                hasAttachments: Bool = false,
                showsAttach: Bool = true,
                voice: ComposerVoiceButton? = nil,
                hint: String? = Composer.defaultHint,
                sessionRow: ComposerSessionRow? = nil,
                onSend: @escaping () -> Void,
                onAttach: (() -> Void)? = nil,
                onInterrupt: (() -> Void)? = nil,
                onAttachItems: (([ComposerAttachment]) -> Void)? = nil,
                attachPopoverPresented: Binding<Bool>? = nil,
                attachPopoverContent: AnyView? = nil,
                onCommand: ((DuneCommand) -> Void)? = nil,
                nativeActions: Set<DuneCommandAction>? = nil,
                focus: FocusState<Bool>.Binding? = nil,
                replyHeader: AnyView? = nil) {
        _text = text
        self.floats = floats
        self.placeholder = placeholder
        self.isSending = isSending
        self.isDisabled = isDisabled
        self.queuedCount = queuedCount
        self.hasAttachments = hasAttachments
        self.showsAttach = showsAttach
        self.voice = voice
        self.hint = hint
        self.sessionRow = sessionRow
        self.onSend = onSend
        self.onAttach = onAttach
        self.onInterrupt = onInterrupt
        self.onAttachItems = onAttachItems
        self.attachPopoverPresented = attachPopoverPresented
        self.attachPopoverContent = attachPopoverContent
        self.onCommand = onCommand
        self.nativeActions = nativeActions
        self.externalFocus = focus
        self.replyHeader = replyHeader
    }

    /// No hint line by default, on either platform.
    ///
    /// The composer said `⏎ send · ⇧⏎ newline · ⌘K commands` under every conversation, forever —
    /// a keyboard reference that costs a line of the reading column and teaches nothing after the
    /// first day. What is left is state, not instruction: a caller passes a hint only while
    /// something is actually happening (recording, transcribing).
    public static let defaultHint: String? = nil

    #if os(iOS)
    /// Every frequent action in the composer is a 44 pt touch target on the phone. The visual
    /// glyph stays compact inside the frame; the row grows to include the real target.
    private var controlSide: CGFloat { Geometry.touchTarget }
    private var glyphSize: CGFloat { 15 }
    #else
    private var controlSide: CGFloat { 26 }
    private var glyphSize: CGFloat { 11 }
    #endif

    /// The gap above the field's first line. The text, both control columns and the card's padding
    /// are all laid out from this one number.
    private var lineInset: CGFloat { 6 }

    /// One line of the field, at the transcript's own rhythm — which `.lineSpacing` below makes
    /// true, and which every `chatLine` number in this file already assumes.
    private var lineBox: CGFloat { lineInset * 2 + TypeScale.chatLine }

    /// A line, not `controlSide + 8`.
    ///
    /// 40 was 7.7 pt taller than the field's own single line, and `minHeight` absorbed that slack by
    /// centring the field — then dropped it the moment a second line made the field taller, which
    /// moved the first line 3.9 pt up while the glyphs beside it stayed put. On one line the text
    /// looked aligned and on two it did not, which is the "geometry goes wrong when the text is
    /// longer" report.
    private var rowHeight: CGFloat { max(lineBox, controlSide) }

    /// How far a control sits above the card's foot so that its centre is the centre of the *last*
    /// line — the line the caret is on.
    ///
    /// Controls anchored to the top put the paperclip beside line one and left it there while the
    /// text grew away from it, which reads as the box filling up underneath a row of buttons that
    /// belong to a different control. They ride the bottom now, the way a keyboard's own controls do.
    private var controlInset: CGFloat { max(0, (lineBox - controlSide) / 2) }

    private func rowCentred<V: View>(_ view: V) -> some View {
        // Nothing that can grow: an unbounded frame inside the row made each control column
        // claim all the vertical space the card could offer, and the card — which is an overlay with
        // no ceiling — offered the whole screen. The row's bottom alignment is what anchors them.
        view.padding(.bottom, controlInset)
    }

    /// The band for the session pill, on its own row UNDER the field.
    ///
    /// It used to share the Mac's control row, between the paperclip and the text, which read as part
    /// of the field and — the report that moved it — sat on the placeholder's own line. One row for
    /// both platforms: the pill is chrome below the text, never beside it.
    @ViewBuilder
    private var sessionPillBand: some View {
        if let sessionRow {
            sessionRow
                .equatable()
                .frame(height: max(28, lineBox))
                // Flush with the card's own inset, under the paperclip rather than under the text:
                // the row's 8 pt. Aligning it to the typed text instead left it looking indented
                // ("why is it stuck there") — the pill is a row of the card, not of the field.
                .padding(.leading, 8)
                // Inside the card, clear of its rounded edge: the field row's own 8 pt plus a little,
                // so the count never crowds the corner or reads as sitting outside the composer.
                .padding(.trailing, 10)
                .padding(.bottom, 8)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var trimmed: String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// A pending attachment is sendable on its own: a file with no comment is a complete message,
    /// and disabling the arrow there made the attach feature look broken.
    /// A command is being typed when the draft is a single leading `/word` with no argument yet.
    /// Once a space appears the user is writing the argument, and the list gets out of the way.
    private var commandQuery: String? {
        guard !isDisabled, text.hasPrefix("/"),
              !text.contains(" "), !text.contains("\n") else { return nil }
        return String(text.dropFirst())
    }

    private var commandMatches: [DuneCommand] {
        guard let query = commandQuery else { return [] }
        // Every match, not a fixed first page: the list scrolls, so `/` reaches all 68 commands and a
        // fragment like `/re` shows the whole family instead of whichever six happened to sort first.
        return DuneCommandCatalogue.all.matching(query)
    }

    /// The popup grows with its matches up to a ceiling, then scrolls. A fixed six-row list meant an
    /// unfiltered `/` silently cut off 62 commands with no way to reach them.
    private var commandRowHeight: CGFloat {
        min(CGFloat(commandMatches.count) * 44, 332)
    }

    private var commandPopupHeight: CGFloat {
        28 + commandRowHeight
    }

    private var canSend: Bool {
        // Sendable mid-turn on purpose: the host's busy policy steers, redirects or queues it, and
        // refusing here made "steer or queue" impossible while the bot was working.
        !isDisabled && (!trimmed.isEmpty || hasAttachments)
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let replyHeader {
                replyHeader
                    .padding(.horizontal, 8)
                    .padding(.top, 8)
            }
            if queuedCount > 0 {
                StatusChip.queued(queuedCount)
                    .padding(.leading, 2)
            }

            // A second line grows the card downwards and the controls stay at the foot of it, so a
            // long message keeps its paperclip and its arrow where the thumb left them.
            HStack(alignment: .bottom, spacing: 8) {
                if showsAttach {
                    rowCentred(attachControl)
                }

                field
                    .frame(minHeight: rowHeight)

                // One tap clears everything typed. Inside the card, right of the text and left of
                // the voice control: it belongs to the field, not to the message's verbs. Dim on
                // purpose — it is an escape hatch, not a control in the row of actions.
                // Reserved, never inserted: a 40 pt control appearing in the row took 40 pt off the
                // field the instant the first character landed, and a long line re-wrapped onto
                // another line because of it — while the reader watched the text move.
                Group {
                    Button {
                        text = ""
                        // Put the caret back in the field: clearing is the start of a new message,
                        // not the end of typing.
                        #if os(macOS)
                        editorFocused = true
                        #else
                        fieldFocus.wrappedValue = true
                        #endif
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: glyphSize + 3))
                            .foregroundStyle(Tokens.textDim.opacity(0.55))
                            .frame(width: controlSide, height: controlSide)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .padding(.bottom, controlInset)
                    .opacity(trimmed.isEmpty ? 0 : 1)
                    .allowsHitTesting(!trimmed.isEmpty)
                    .accessibilityHidden(trimmed.isEmpty)
                    .accessibilityLabel("Clear the message")
                    .duneFocusQuiet()
                    .duneQuietFocusRing(radius: controlSide / 2)
                }

                // The one audio control: tap for the hands-free conversation, hold to dictate.
                // It sits where the microphone sat — immediately left of the send arrow — because
                // the row it shares is the row of verbs, and there is only one voice verb now.
                if voice != nil {
                    rowCentred(voiceControl)
                }

                // One primary button whose face follows the same rule the design reference uses:
                // with text it is Send (a mid-turn send steers into the running turn), empty while a
                // turn runs it is Stop, otherwise Send (disabled until there is something to send).
                // The old pair — Stop beside Send — made the row read as a choice rather than a verb.
                rowCentred(primaryButton)
            }
            .padding(.horizontal, 8)
            .padding(.top, 6)
            .padding(.bottom, hint == nil && !showsVoiceHint ? 8 : 2)

            // The session's model, on its own row under the field, on both platforms.
            sessionPillBand

            // One line, once per device: what the two gestures on the audio control do. Under the
            // first composer that has a session, and gone for good after it is read or used.
            voiceHintRow

            if let hint, !hint.isEmpty {
                Text(hint)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
                    // Under the first character of the message, which is the card's own padding
                    // plus whatever the paperclip occupies.
                    .padding(.leading, showsAttach ? 8 + controlSide + 8 : 10)
                    .padding(.trailing, 10)
                    .padding(.bottom, 7)
                    .accessibilityHidden(true)
            }
        }
        .background {
            // A floating field draws its own surface; a bar keeps its control fill, which is part of
            // the bar rather than something hovering over the text.
            if floats {
                // The platform's glass, in the composer's own shape. Nothing painted over it: no
                // wash, no rim, no shadow — each of those is a drawing of glass rather than glass,
                // and next to the system's own surfaces they read as frosting.
                Color.clear.duneGlass(Self.floatingShape, interactive: true)
            } else {
                RoundedRectangle(cornerRadius: Tokens.radiusComposer, style: .continuous)
                    .fill(Tokens.control)
            }
        }
        .overlay {
            // Floating: nothing at all. The glass carries its own edge, and every line drawn on top
            // of it is a line Apple's glass does not have. A bar still gets its rule, because a bar
            // is a piece of chrome rather than a lens.
            if !floats {
                RoundedRectangle(cornerRadius: Tokens.radiusComposer, style: .continuous)
                    .strokeBorder(isFieldFocused ? Tokens.borderFocus : Tokens.borderStrong,
                                  lineWidth: 1)
            }
        }
        .overlay(alignment: .topLeading, content: {
            // The Dunebot command list, above the field rather than in it: the card must not grow
            // while the list opens or the text being typed would move under the caret. Measured in a
            // GeometryReader so the popup fits the phone and stays a readable column on the Mac.
            GeometryReader { space in
                if !commandMatches.isEmpty {
                    commandList
                        .frame(width: min(460, space.size.width - 16))
                        .offset(x: showsAttach ? controlSide + 16 : 8,
                                y: -(commandPopupHeight + 8))
                        .zIndex(50)
                }
            }
        })
        .opacity(isDisabled ? 0.6 : 1)
        // The empty parts of the card are the field too — the padding above the first line, the
        // margins beside the paperclip. A *background* tap-catcher rather than a gesture on the whole
        // card: a simultaneous tap here fired in the same event as the field's own focus handling and
        // mutated `@FocusState` underneath it, which is what crashed the app on some taps. A shape
        // behind the field cannot compete with the field's own hit test, and it cannot take a tap
        // from a button drawn on top of it.
        //
        // Drawn whether or not the field is enabled: a tap that lands while the conversation is
        // still opening is a request the user meant, and dropping it is why the keyboard only came
        // up on a second tap after a cold start.
        .background {
            RoundedRectangle(cornerRadius: Tokens.radiusComposer, style: .continuous)
                .fill(Color.clear)
                .contentShape(RoundedRectangle(cornerRadius: Tokens.radiusComposer,
                                            style: .continuous))
                .onTapGesture { tapFieldBackground() }
        }
        // The remembered tap is honoured on the update that enables the field, never inside the
        // touch that asked for it (same rule as `requestFocus`).
        .onChange(of: isDisabled) { _, disabled in
            guard !disabled, wantsFocusWhenReady else { return }
            wantsFocusWhenReady = false
            Task { @MainActor in focusField() }
        }
    }

    /// A tap on the card's own padding.
    ///
    /// While the field is disabled the tap is a *request*, not a miss: the conversation is still
    /// opening, so nothing took first responder and UIKit has nothing to remember. Hold it until the
    /// field accepts one, instead of making the user ask twice.
    private func tapFieldBackground() {
        guard isDisabled else {
            requestFocus()
            return
        }
        wantsFocusWhenReady = true
    }

    private var commandList: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Image(systemName: "slash.circle")
                    .font(.system(size: 10, weight: .semibold))
                Text("DUNEBOT COMMANDS")
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                Spacer(minLength: 8)
                Text(commandMatches.count == DuneCommandCatalogue.all.count
                     ? "\(commandMatches.count) commands · scroll for more"
                     : "\(commandMatches.count) of \(DuneCommandCatalogue.all.count)")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
            }
            .foregroundStyle(Tokens.textMuted)
            .padding(.horizontal, 10)
            .frame(height: 28)

            // The height belongs to the scroll view, NOT to the outer VStack. A frame on the VStack
            // squeezed the scroll view below its intrinsic size and every row landed on the same
            // baseline — the list looked painted over itself with a large empty card underneath.
            ScrollView(.vertical, showsIndicators: true) {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(commandMatches) { command in
                        commandRow(command)
                    }
                }
            }
            .frame(height: commandRowHeight)
        }
        .background(
            Color.clear
                .duneGlass(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .shadow(color: .black.opacity(0.22), radius: 12, y: 4)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func commandRow(_ command: DuneCommand) -> some View {
        Button { choose(command) } label: {
            HStack(spacing: 9) {
                Image(systemName: command.systemImage)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Tokens.accentText)
                    .frame(width: 18)
                VStack(alignment: .leading, spacing: 1) {
                    HStack(spacing: 5) {
                        Text("/" + command.name)
                            .font(TypeScale.font(TypeScale.sm, weight: .medium))
                            .foregroundStyle(Tokens.textPrimary)
                        if command.isHostCommand {
                            Text("host")
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textTertiary)
                        }
                    }
                    Text(command.detail)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                }
                Spacer(minLength: 4)
                if let argument = command.argument {
                    Text(argument)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textTertiary)
                }
            }
            .frame(height: 44)
            .padding(.horizontal, 10)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
    }

    /// Complete the command in the field first: a caller that owns a native panel can clear it when
    /// it acts, but a caller that does not can simply send the filled-in command as typed.
    private func choose(_ command: DuneCommand) {
        text = command.invocation
        onCommand?(command)
        Task { @MainActor in focusField() }
    }

    /// Ask for the caret from a tap on the card's padding.
    ///
    /// Off the gesture's own stack on purpose: setting `@FocusState` while SwiftUI is still handling
    /// that touch is what made the app fall over. One runloop turn later is the same thing to the
    /// reader and a different thing to the framework.
    private func requestFocus() {
        guard !isDisabled, !isFieldFocused else { return }
        Task { @MainActor in focusField() }
    }

    /// Put the caret in the field, wherever the tap landed.
    private func focusField() {
        guard !isDisabled else { return }
        #if os(macOS)
        editorFocused = true
        #else
        fieldFocus.wrappedValue = true
        #endif
    }

    /// The one focus binding this composer writes to: the screen's when it supplied one, its own
    /// otherwise. Two writable copies would drift the moment either side re-asserts.
    private var fieldFocus: FocusState<Bool>.Binding {
        externalFocus ?? $focused
    }

    /// One line is a capsule; a paragraph is not.
    ///
    /// `Capsule()` makes the radius half the height, so a field that has grown to eight lines turns
    /// into a lozenge with semicircular ends — a shape that says "button", not "text field". The
    /// radius is capped at the single-line half-height instead, which is the same circle on one line
    /// and a sane rounded rectangle on eight.
    static let floatingRadius: CGFloat = 26

    static var floatingShape: RoundedRectangle {
        RoundedRectangle(cornerRadius: floatingRadius, style: .continuous)
    }

    /// The border's focus state. The Mac's editor is an `NSTextView` and reports its own first
    /// responder; the phone keeps `@FocusState`.
    private var isFieldFocused: Bool {
        #if os(macOS)
        editorFocused
        #else
        fieldFocus.wrappedValue
        #endif
    }

    // MARK: Field

    private var baseField: some View {
        TextField("",
                  text: $text,
                  prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder),
                  axis: .vertical)
            .textFieldStyle(.plain)
            .font(TypeScale.font(TypeScale.chatBody))
            .foregroundStyle(Tokens.textPrimary)
            .tint(Tokens.accent)
            .lineLimit(1...8)
            .focused(fieldFocus)
            // The transcript's rhythm, so a message is the same shape in the field as on the page.
            .lineSpacing(TypeScale.chatLineSpacing)
            .padding(.vertical, lineInset)
            .submitLabel(.send)
            .accessibilityLabel(placeholder)
            .disabled(isDisabled)
    }

    /// On the Mac the field is a real text view (see `ComposerTextView`), so Return sends and
    /// Shift+Return breaks the line *at the caret* — the platform's own insert, not an append.
    private var field: some View {
        #if os(macOS)
        // No SwiftUI placeholder: the text view draws its own, so the prompt and the caret share
        // one origin and one font. A `Text` on top positioned the string by its ascent while the
        // caret took a whole line fragment, which is why the caret sat above the first letter.
        ComposerTextView(text: $text,
                         isFocused: $editorFocused,
                         fontSize: TypeScale.chatBody,
                         minHeight: rowHeight,
                         // The design system's cap: past about eight lines the field scrolls
                         // inside itself instead of eating the conversation.
                         // Fourteen lines, then the field scrolls inside itself. Seven was about
                         // eleven lines of ordinary prose at this point size, and past that the
                         // caret could not be seen while typing.
                         maxHeight: rowHeight + TypeScale.chatLine * 14,
                         isEditable: !isDisabled,
                         onSend: { send() },
                         onHeightChange: { height in
                             if abs(height - editorHeight) > 0.5 { editorHeight = height }
                         },
                         onAttachItems: onAttachItems,
                         placeholder: placeholder,
                         placeholderColor: NSColor(Tokens.textPlaceholder))
            .frame(height: editorHeight)
            .frame(minHeight: rowHeight, alignment: .topLeading)
            .duneAnimation(Motion.sandEase(Motion.Duration.pane), value: editorHeight)
        #else
        baseField
            .onChange(of: text) { previous, current in
                // The model clears the draft on send. A focused multi-line field can keep drawing the
                // old string on some iOS builds, which is the "text stays in the box after sending"
                // report: the field is made to read the binding again. `ComposerFocusRule` decides,
                // so this cannot fire mid-typing and never fights the dismiss preference.
                guard ComposerFocusRule.shouldReassertFocus(previousDraft: previous,
                                                            currentDraft: current,
                                                            isFocused: fieldFocus.wrappedValue,
                                                            dismissKeyboardOnSend: dismissKeyboardOnSend)
                else { return }
                // Off the update's own stack: flipping `@FocusState` while SwiftUI is mid-change is
                // the same trap the slash popup hit.
                fieldFocus.wrappedValue = false
                Task { @MainActor in fieldFocus.wrappedValue = true }
            }
            .onSubmit { send() }
            .duneAnimation(Motion.sandEase(Motion.Duration.pane), value: estimatedLines)
        #endif
    }

    // MARK: Controls

    /// The attach button. A **plus**, not a paperclip: it opens a menu of things to add, and a
    /// plus says "add" without promising that everything behind it is a file.
    ///
    /// It wears a ring, the way the shell's does: an unstroked glyph in a floating capsule read as
    /// loose punctuation rather than a button, and the ring is what says "this is pressable" before
    /// the cursor arrives. Hover fills it brighter; the ring stays.
    @ViewBuilder
    private var attachControl: some View {
        let button = ComposerRingButton(glyph: "plus",
                                        label: "Attach a file",
                                        side: controlSide,
                                        glyphSize: glyphSize,
                                        isDisabled: isDisabled) { onAttach?() }
        if let presented = attachPopoverPresented, let content = attachPopoverContent {
            button.popover(isPresented: presented, arrowEdge: .top) { content }
        } else {
            button
        }
    }

    /// How long a press must last before it is a dictation rather than a tap.
    static let voiceHoldSeconds: Double = 0.45

    /// The one audio control. **Tap** opens the hands-free conversation; **hold** dictates.
    ///
    /// A `Button` cannot carry both: its action fires on touch-up even after a long press has
    /// begun, so the press would be read twice. The gesture is explicit and *exclusive* instead —
    /// whichever of the two succeeds first takes the touch, and the other never sees it. That is
    /// also what keeps the two promises from crossing: one control, one capture, at any moment.
    @ViewBuilder
    private var voiceControl: some View {
        if let voice {
            Image(systemName: voice.systemImage)
                .font(.system(size: glyphSize, weight: .semibold))
                .foregroundStyle(voice.tint ?? Tokens.textSecondary)
                .frame(width: controlSide, height: controlSide)
                .contentShape(Circle())
                .scaleEffect(isVoicePressing ? 0.94 : 1)
                .animation(Motion.press, value: isVoicePressing)
                .opacity(voice.isEnabled ? 1 : 0.5)
                .gesture(
                    TapGesture()
                        .exclusively(before: LongPressGesture(minimumDuration: Self.voiceHoldSeconds)
                            .updating($isVoicePressing) { _, pressing, _ in pressing = true })
                        .onEnded { result in
                            guard voice.isEnabled else { return }
                            // The lesson has landed the moment it is used, whatever it was.
                            voiceHintSeen = true
                            switch result {
                            case .first: voice.onTap()
                            case .second: voice.onHold()
                            }
                        }
                )
                // A disabled control is not a button that fails; it is not there to be pressed.
                .allowsHitTesting(voice.isEnabled)
                .duneFocusQuiet()
                #if os(macOS)
                .help(voice.label)
                #endif
                // One element, not two glyphs: it names both actions while idle, and the state
                // that is actually running while either one is.
                .accessibilityElement()
                .accessibilityAddTraits(.isButton)
                .accessibilityLabel(voice.label)
                // A hold cannot be timed under VoiceOver, so dictation is also a named action on
                // this same element — the rotor's way of doing what the finger does by waiting.
                // Default assistive activation is the same tap a finger makes: hands-free.
                .accessibilityAction {
                    guard voice.isEnabled else { return }
                    voiceHintSeen = true
                    voice.onTap()
                }
                .accessibilityAction(named: Text(ComposerPreferences.dictationActionName)) {
                    guard voice.isEnabled else { return }
                    voiceHintSeen = true
                    voice.onHold()
                }
                .accessibilityValue(voice.isEnabled ? "Ready" : "Unavailable")
                .accessibilityIdentifier("composer.voice")
        }
    }

    /// The one-time line under the composer.
    ///
    /// It waits for a session, because until the shell has one the control is dim and a lesson
    /// about a gesture that does nothing is noise. It yields to the state line while something is
    /// recording, and it is dismissed by either being read-and-closed or by simply being used.
    private var showsVoiceHint: Bool {
        guard voice != nil, !voiceHintSeen, !isDisabled else { return false }
        return hint?.isEmpty ?? true
    }

    @ViewBuilder
    private var voiceHintRow: some View {
        if showsVoiceHint {
            HStack(spacing: 5) {
                Image(systemName: "hand.tap")
                    .font(.system(size: 9, weight: .medium))
                Text(ComposerPreferences.voiceHintText)
                    .font(TypeScale.font(TypeScale.caption))
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 2)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 6)
                Button { voiceHintSeen = true } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 10, weight: .semibold))
                        .frame(width: Geometry.touchTarget, height: Geometry.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss the voice hint")
                .duneFocusQuiet()
                .duneQuietFocusRing(radius: Geometry.touchTarget / 2)
            }
            .foregroundStyle(Tokens.textTertiary)
            // Under the first character of the message, like the state line beside it.
            .padding(.leading, showsAttach ? 8 + controlSide + 8 : 10)
            .padding(.trailing, 10)
            .padding(.bottom, 7)
        }
    }

    /// How many lines the draft is likely to occupy, used only as the trigger for the field's
    /// grow/shrink animation so it lands on the `pane` curve instead of snapping a line at a time.
    /// The text system still decides the real height.
    private var estimatedLines: Int {
        #if os(macOS)
        return min(14, max(1, Int((editorHeight - rowHeight) / TypeScale.chatLine) + 1))
        #else
        let charsPerLine = 34
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
            .map { max(1, ($0.count + charsPerLine - 1) / charsPerLine) }
            .reduce(0, +)
        return min(8, max(1, lines))
        #endif
    }

    /// The single primary button: Stop while a turn runs with an empty field, Send otherwise.
    private var primaryButton: some View {
        ZStack {
            if isSending, !canSend, let onInterrupt {
                interruptButton(onInterrupt)
                    .transition(.scale(scale: 0.8).combined(with: .opacity))
            } else {
                sendButton
                    .transition(.scale(scale: 0.8).combined(with: .opacity))
            }
        }
        .animation(Motion.press, value: isSending)
        .animation(Motion.press, value: canSend)
    }

    private var sendButton: some View {
        Button(action: send) {
            Image(systemName: "arrow.up")
                .font(.system(size: glyphSize, weight: .bold))
                .foregroundStyle(canSend ? Tokens.textPrimary : Tokens.textTertiary)
                .frame(width: controlSide, height: controlSide)
                .background(
                    Circle().fill(canSend ? Tokens.accent : Tokens.controlActive)
                )
                .contentShape(Circle())
        }
        .buttonStyle(ComposerPrimaryButtonStyle())
        .disabled(!canSend)
        .accessibilityLabel(isSending ? "Send into the running turn" : "Send message")
        .accessibilityHint(canSend ? "" : "Type a message or attach a file first")
        .duneFocusQuiet()
        .duneQuietFocusRing(radius: controlSide / 2)
    }

    private func interruptButton(_ action: @escaping () -> Void) -> some View {
        Button {
            Haptics.impact()
            action()
        } label: {
            Image(systemName: "stop.fill")
                .font(.system(size: glyphSize - 0.5, weight: .semibold))
                .foregroundStyle(Tokens.danger)
                .frame(width: controlSide, height: controlSide)
                .background(Circle().fill(Tokens.dangerSoft))
                .contentShape(Circle())
        }
        .buttonStyle(ComposerPrimaryButtonStyle())
        .accessibilityLabel("Interrupt the turn")
        .accessibilityHint("Stops the running turn")
        .duneFocusQuiet()
        .duneQuietFocusRing(radius: controlSide / 2)
    }

    private func send() {
        guard canSend else { return }
        // Typing an exact native verb and pressing Return must run it, not send the word to the
        // host — but only when this shell actually answers it: `onCommand` for a verb it does not
        // perform leaves the invocation in the field, the popup re-matches it, and Return never
        // sends. An exact bare command the shell cannot run falls through and is **sent**, and the
        // host's answer arrives in this conversation. Prefixes still send as typed — that is not a
        // completed command, it is a message.
        let typed = String(text.dropFirst()).lowercased()
        if text.hasPrefix("/"),
           let exact = commandMatches.first(where: { $0.name == typed }),
           exact.action != .insertOnly,
           nativeActions?.contains(exact.action) ?? true {
            Haptics.selection()
            choose(exact)
            return
        }
        Haptics.impact()
        onSend()
        #if os(iOS)
        // The model clears the draft; whether the keyboard goes with it is the owner's choice in
        // Settings → Chat. Done here rather than in the model, which has no keyboard to dismiss.
        if dismissKeyboardOnSend { fieldFocus.wrappedValue = false }
        #endif
    }
}

// MARK: - Previews

private struct ComposerPreviewHost: View {
    @State private var empty = ""
    @State private var typing = "Check whether the gateway ticket is single-use, then fix the retry."
    @State private var running = "Add a test for the rewind contract"

    var body: some View {
        VStack(spacing: 18) {
            Composer(text: $empty, onSend: {})
            Composer(text: $typing, onSend: {})
            Composer(text: $running, isSending: true, onSend: {}, onInterrupt: {})
            Composer(text: $empty, isDisabled: true, onSend: {})
            Composer(text: $typing, queuedCount: 2, onSend: {})
        }
        .padding(20)
        .frame(width: 520)
        .background(Tokens.canvas)
        .preferredColorScheme(.dark)
    }
}

#if DEBUG
#if DEBUG
#if DEBUG
#if DEBUG
#if DEBUG
#if DEBUG
#if DEBUG
#if DEBUG
#Preview("Composer · states") {
    ComposerPreviewHost()
}
#endif
#endif
#endif
#endif
#endif
#endif
#endif
#endif

/// The composer's primary control: a press feedback of 92% scale on the `quick` curve,
/// so the button answers the thumb without moving where the thumb is aiming.
private struct ComposerPrimaryButtonStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.92 : 1)
            .opacity(configuration.isPressed ? 0.9 : 1)
            .animation(Motion.press, value: configuration.isPressed)
    }
}

/// A circular composer control with a ring, and a fill that brightens under the pointer.
///
/// The glyph is framed by the circle rather than by a square, so the optical centre is the box's
/// centre at every side length the composer uses (26 on the phone, 32 on the Mac).
private struct ComposerRingButton: View {
    let glyph: String
    let label: String
    let side: CGFloat
    let glyphSize: CGFloat
    var isDisabled = false
    let action: () -> Void

    @State private var isHovering = false

    var body: some View {
        Button(action: action) {
            Image(systemName: glyph)
                .font(.system(size: glyphSize, weight: .medium))
                .foregroundStyle(isHovering ? Tokens.textPrimary : Tokens.textSecondary)
                .frame(width: side, height: side)
                .background(
                    Circle().fill(isHovering ? Tokens.controlHover : Tokens.control.opacity(0.55))
                )
                .overlay(
                    Circle().strokeBorder(isHovering ? Tokens.borderFocus : Tokens.borderStrong,
                                          lineWidth: 1)
                )
                .contentShape(Circle())
        }
        .buttonStyle(PressableButtonStyle())
        .disabled(isDisabled)
        .opacity(isDisabled ? 0.45 : 1)
        .onHover { isHovering = $0 }
        .accessibilityLabel(label)
        .accessibilityIdentifier("composer.attach")
        .duneFocusQuiet()
        .duneQuietFocusRing(radius: side / 2)
    }
}
