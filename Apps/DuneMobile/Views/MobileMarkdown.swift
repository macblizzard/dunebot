import SwiftUI
import DuneKit
import DuneRender
import DuneUI

/// Markdown, drawn the way Graphite draws a message: 16 pt on a 22 pt line, code in
/// the mono face on the inset surface, tables as a real grid.
///
/// The block list comes from `DuneRender` (the block layer decides what is a
/// paragraph, a fence, a table or a rule); this file is only the mapping from a
/// `Block` to pixels. Prose runs are drawn by `MobileSelectableText` — a
/// `UITextView` — because only UIKit gives a draggable selection on iOS; code,
/// tables, quotes and rules stay SwiftUI views.
/// A raw message body drawn as markdown: for screens that hold a string rather than a
/// `TranscriptEntry` — a room's transcript, where the message came from the host's room log.
func markdownMessage(_ text: String) -> AnyView {
    AnyView(MobileMarkdownText(blocks: IncrementalMarkdown.parse(DuneFileLinks.removingLinks(from: text)),
                               rawText: text))
}

struct MobileMarkdownText: View {
    let blocks: [Block]
    /// The unparsed message, when the caller has it: file cards are derived from it, and its file URLs
    /// are removed from the blocks. Callers that only hold blocks (previews) pass nil and get none.
    var rawText: String? = nil

    /// The parsed links for `rawText`. Written in `init` and by `onChange`, never by `body`: the
    /// getter used to fill these itself, so drawing a row mutated state mid-layout — the same
    /// "Modifying state during view update" defect the Mac's `MarkdownTextView` had, which cost a
    /// re-render per visible row on every pass.
    @State private var cachedLinkSource: String?
    @State private var cachedLinks: [DuneFileLink] = []

    init(blocks: [Block], rawText: String? = nil) {
        self.blocks = blocks
        self.rawText = rawText
        _cachedLinkSource = State(initialValue: rawText)
        _cachedLinks = State(initialValue: rawText.map(DuneFileLinks.find(in:)) ?? [])
    }

    /// Reading never writes. A source that has not reached `onChange` yet is parsed on the spot and
    /// not remembered, so the pass that first sees it is the only one that pays.
    private var fileLinks: [DuneFileLink] {
        guard let rawText else { return [] }
        if cachedLinkSource == rawText { return cachedLinks }
        return DuneFileLinks.find(in: rawText)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: ReplyChrome.blockGap) {
            ForEach(Array(Self.runs(of: blocks).enumerated()), id: \.offset) { _, run in
                switch run {
                case .prose(let prose):
                    // One text view per run of consecutive prose: selection can cross
                    // paragraph and list boundaries inside it, which is what a reader
                    // dragging over a reply expects.
                    MobileSelectableText(attributed: MobileProse.attributed(for: prose))
                case .block(let block):
                    MobileMarkdownBlock(block: block)
                }
            }

            ForEach(fileLinks) { link in
                DuneFileLinkCard(link: link)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// A message is drawn as alternating runs: prose (one selectable text view) and
    /// the blocks that are widgets (code, tables, quotes, rules).
    enum MarkdownRun: Equatable {
        case prose([Block])
        case block(Block)
    }

    static func runs(of blocks: [Block]) -> [MarkdownRun] {
        var runs: [MarkdownRun] = []
        var prose: [Block] = []

        func flushProse() {
            guard !prose.isEmpty else { return }
            runs.append(.prose(prose))
            prose.removeAll()
        }

        for block in blocks {
            if block.isProse {
                prose.append(block)
            } else {
                flushProse()
                runs.append(.block(block))
            }
        }
        flushProse()
        return runs
    }
}

/// The fallback for a single block: used for code, tables, quotes and rules, and by
/// callers that hand over one block directly. Prose normally arrives through a
/// `MobileSelectableText` run instead (see `MobileMarkdownText`).
private struct MobileMarkdownBlock: View {
    let block: Block

    private var bodySize: CGFloat { TypeScale.chatBody }

    var body: some View {
        switch block {
        case .paragraph(let text):
            inline(text)
                .lineSpacing(TypeScale.chatLineSpacing)

        case .heading(let level, let text):
            inline(text,
                   weight: .semibold,
                   size: bodySize + (level <= 1 ? 3 : 1),
                   color: Tokens.textPrimary)
                .lineSpacing(TypeScale.chatLineSpacing)
                .padding(.top, 2)

        case .bullet(let text):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("•")
                    .font(TypeScale.font(bodySize))
                    .foregroundColor(Tokens.textTertiary)
                inline(text)
                    .lineSpacing(TypeScale.chatLineSpacing)
            }

        case .numbered(let index, let text):
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("\(index).")
                    .font(TypeScale.font(bodySize))
                    .foregroundColor(Tokens.textTertiary)
                inline(text)
                    .lineSpacing(TypeScale.chatLineSpacing)
            }

        case .code(let language, let body, _):
            codeBlock(language: language, body: body)

        case .table(let table):
            MobileMarkdownTable(table: table)

        case .quote(let text):
            HStack(alignment: .top, spacing: 10) {
                Rectangle()
                    .fill(Tokens.borderFocus)
                    .frame(width: 2)
                inline(text, color: Tokens.textMuted)
                    .italic()
                    .lineSpacing(TypeScale.chatLineSpacing)
            }
            .fixedSize(horizontal: false, vertical: true)

        case .alert(let kind, let text):
            ReplyAlertView(kind: kind, text: text, bodySize: bodySize)

        case .rule:
            // A rule is quiet space, not a drawn line, the way the reference lays it out.
            Color.clear.frame(height: ReplyChrome.spacerHeight)
        }
    }

    // MARK: Inline

    private func inline(_ source: String,
                        weight: Font.Weight = .regular,
                        size: CGFloat? = nil,
                        color: Color = Tokens.textSecondary) -> Text {
        mobileInlineText(source, size: size ?? bodySize, weight: weight, color: color)
    }

    // MARK: Code

    /// A code block wears its own copy button, the way the desktop's does.
    ///
    /// The phone used to draw the floating card and nothing else, so the only way to take a command
    /// off the screen was to select it with a long press and drag the handles. The header row is the
    /// desktop's: the language on the left, the verb on the right.
    private func codeBlock(language: String?, body: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Text(language.flatMap { $0.isEmpty ? nil : $0 } ?? "code")
                    .font(.system(size: 10, weight: .medium, design: .monospaced))
                    .foregroundStyle(Tokens.textTertiary)
                    .lineLimit(1)

                Spacer(minLength: 4)

                CodeCopyButton(code: body)
                    // The button provides its 44 × 44 point touch frame on iOS.
            }
            .padding(.horizontal, 8)
            .padding(.top, 4)

            ScrollView(.horizontal, showsIndicators: true) {
                Text(body.isEmpty ? " " : body)
                    .font(.system(.footnote, design: .monospaced))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineSpacing(4)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: true, vertical: false)
                    .padding(10)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(
            RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .fill(Tokens.sheetInset)
        )
        .overlay(
            RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .strokeBorder(Tokens.borderStrong, lineWidth: 1)
        )
    }
}

// MARK: - Inline runs

/// Inline markdown as concatenated `Text` runs, the one builder the message body
/// and its tables share so a cell is styled exactly like a sentence.
private func mobileInlineText(_ source: String,
                              size: CGFloat,
                              weight: Font.Weight = .regular,
                              color: Color = Tokens.textSecondary) -> Text {
    var output = AttributedString()
    for span in InlineMarkdown.spans(source) {
        var piece = AttributedString(span.text)
        var font: Font = span.styles.contains(.code)
            ? .system(.subheadline, design: .monospaced)
            : TypeScale.font(size, weight: weight)
        if span.styles.contains(.strong) { font = font.bold() }
        if span.styles.contains(.emphasis) { font = font.italic() }
        piece.font = font
        piece.foregroundColor = span.styles.contains(.code) ? Tokens.accentText : color
        if span.styles.contains(.strikethrough) { piece.strikethroughStyle = .single }
        if let link = span.link {
            piece.link = link
            piece.foregroundColor = Tokens.accentText
            piece.underlineStyle = .single
        }
        output.append(piece)
    }
    return Text(output)
}

// MARK: - Tables

/// A GitHub-style pipe table drawn as a real grid.
///
/// The parser (`MarkdownTableParser`) has already decided the cells; this view is
/// only geometry: header in semibold on the surface colour, one-pixel separators,
/// cells that wrap instead of truncating, and a horizontal scroll when the
/// columns are wider than the bubble.
private struct MobileMarkdownTable: View {
    let table: MarkdownTable

    private var bodySize: CGFloat { TypeScale.chatBody }

    var body: some View {
        ScrollView(.horizontal, showsIndicators: true) {
            VStack(alignment: .leading, spacing: 0) {
                row(table.header, isHeader: true)
                ForEach(Array(table.rows.enumerated()), id: \.offset) { _, cells in
                    Hairline(color: Tokens.borderGrouped)
                    row(cells, isHeader: false)
                }
            }
            .fixedSize(horizontal: true, vertical: false)
            .clipShape(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .strokeBorder(Tokens.borderGrouped, lineWidth: 1)
            )
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .textSelection(.enabled)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(table.plainText)
    }

    private func row(_ cells: [String], isHeader: Bool) -> some View {
        HStack(alignment: .top, spacing: 0) {
            ForEach(Array(cells.enumerated()), id: \.offset) { column, cell in
                if column > 0 {
                    Hairline(.vertical, color: Tokens.borderGrouped)
                }
                mobileInlineText(cell,
                                 size: bodySize,
                                 weight: isHeader ? .semibold : .regular,
                                 color: isHeader ? Tokens.textPrimary : Tokens.textSecondary)
                    .lineSpacing(2)
                    .multilineTextAlignment(textAlignment(for: column))
                    .frame(width: width(for: column), alignment: alignment(for: column))
                    .padding(.horizontal, 9)
                    .padding(.vertical, 7)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(isHeader ? Tokens.surface : Color.clear)
    }

    // MARK: Column metrics

    /// A width estimated from the longest cell in the column, clamped so a short
    /// column is not cramped and a long one wraps at a readable measure. Exact
    /// measurement would need a `GeometryReader` per cell and would not change the
    /// result the eye reads.
    private func width(for column: Int) -> CGFloat {
        var longest = column < table.header.count ? table.header[column].count : 0
        for cells in table.rows where column < cells.count {
            longest = max(longest, cells[column].count)
        }
        let estimate = CGFloat(longest) * 8.2 + 4
        return min(240, max(64, estimate))
    }

    private func alignment(for column: Int) -> Alignment {
        switch alignmentValue(for: column) {
        case .center: return .center
        case .trailing: return .trailing
        default: return .leading
        }
    }

    private func textAlignment(for column: Int) -> TextAlignment {
        switch alignmentValue(for: column) {
        case .center: return .center
        case .trailing: return .trailing
        default: return .leading
        }
    }

    private func alignmentValue(for column: Int) -> MarkdownTable.Alignment {
        guard column < table.alignments.count else { return .none }
        return table.alignments[column]
    }
}

// MARK: - Streaming

/// The live assistant bubble.
///
/// The text arrives a token at a time; `IncrementalMarkdown` keeps the parsed prefix and
/// only re-parses the open tail, so a long answer does not re-parse itself on every frame.
/// The caret is the only motion, and it stops under Reduce Motion.
struct MobileStreamingBubble: View {
    let text: String
    /// The bot's face while it works, in place of the wheel.
    var bot: String?
    /// That bot's stored face (`#RRGGBB::shape_N`), so the row wears the same body the roster does
    /// instead of the one its id alone would derive.
    var color: String?
    /// What the bot is doing right now, from `AppModel.activity(forBot:)`.
    var activity: BotAvatarActivity = .working
    /// The turn's clock, from `AppModel.turnClock(forBot:)`: beside the status word while there is
    /// nothing to read, and above the text once there is.
    var clock: TurnClock?
    /// The call in flight right now, in words ("running npm test"), from
    /// `AppModel.currentLiveTool?.phrase`. While it is here, the status row beside the face says
    /// what the bot is doing rather than only that it is working.
    var step: String? = nil
    /// The live call id behind `step`; a different id replaces the phrase immediately.
    var stepToken: String? = nil

    @State private var markdown = IncrementalMarkdown()
    @State private var caretOn = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            // One status row for the whole turn: the face, the state or the call in flight, and
            // the clock. It stays the same view from the first moment to the last so the state
            // word and the live tool line never swap places or fight each other.
            WorkingStatus(bot: bot, activity: activity, color: color, clock: clock,
                          step: step, stepToken: stepToken)
            if !markdown.blocks.isEmpty {
                MobileMarkdownText(blocks: markdown.blocks)
                    .textSelection(.enabled)
                caret
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onAppear { sync(text) }
        .onChange(of: text) { newValue in sync(newValue) }
        .accessibilityElement(children: .contain)
        .announcesChanges(of: accessibilityStatus)
    }

    private var accessibilityStatus: String {
        switch activity {
        case .done: "The response is complete."
        case .blocked: "The response failed."
        case .waiting: "The bot is waiting for your input."
        default: "The bot is \(activity.accessibilityDescription)."
        }
    }

    private var caret: some View {
        Capsule()
            .fill(Tokens.accent)
            .frame(width: 7, height: 16)
            .opacity(caretOn ? 0.2 : 1)
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(.easeInOut(duration: 0.65).repeatForever(autoreverses: true)) {
                    caretOn = true
                }
            }
            .accessibilityHidden(true)
    }

    /// Append only the delta when the stream is a prefix extension (the normal case);
    /// start over if the host rewound or the session changed.
    private func sync(_ value: String) {
        if value.hasPrefix(markdown.source) {
            let delta = String(value.dropFirst(markdown.source.count))
            if !delta.isEmpty { markdown.append(delta) }
        } else {
            markdown = IncrementalMarkdown()
            markdown.append(value)
        }
    }
}

/// Kept for the previews below and for a caller that wants the bare mark: the working row itself
/// is `WorkingStatus(bot:)`, which every shell already draws.
struct MobileTypingIndicator: View {
    var bot: String?
    var color: String?

    var body: some View {
        WorkingStatus(bot: bot, color: color)
            .accessibilityLabel("Dunebot is thinking")
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Markdown · assistant reply") {
    ScrollView {
        MobileMarkdownText(blocks: IncrementalMarkdown.parse("""
        Here is the **plan**, in order:

        1. Snapshot the vault with `restic`.
        2. Diff the docs tree against the last run.
        3. Only then touch anything.

        > Backups first, edits second.

        ```swift
        let snapshot = try await restic.snapshot(path: "~/vault")
        print(snapshot.id)
        ```

        - `--dry-run` is always safe
        - so is *reading* the log
        """))
        .padding(16)
    }
    .background(Tokens.canvas)
    .preferredColorScheme(.dark)
}
#endif

#if DEBUG
#Preview("Streaming") {
    VStack(alignment: .leading, spacing: 20) {
        MobileStreamingBubble(text: "Snapshotting the vault first")
        MobileStreamingBubble(text: "")
        MobileTypingIndicator()
    }
    .padding(16)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(Tokens.canvas)
    .preferredColorScheme(.dark)
}
#endif


/// One row's markdown, parsed once per distinct text.
///
/// The row is evaluated on every publish of the model — every 40 ms while a turn streams — and the
/// parse was inside the body, so a long conversation re-parsed every visible row to draw one caret.
/// Keyed on the text itself, so a row that has not changed cannot be re-parsed, and a streaming
/// bubble (which parses incrementally elsewhere) is unaffected.
///
/// The instance cache is only the fast path. A row inside a `LazyVStack` is destroyed when it leaves
/// the viewport, so scrolling up through a long chat created a fresh cache for every row it drew
/// again and re-parsed text that had not changed since the last time. The parse now lives in a
/// process-wide store keyed by the text, bounded in entries and characters, so a row that comes back
/// costs a dictionary lookup whatever its array identity.
final class RowMarkdownCache {
    private var text: String?
    private var blocks: [Block] = []
    private var rawSource: String?
    private var cleanSource = ""

    /// Strip file-store URLs once per distinct message. Called from a row's `body`, which is
    /// re-evaluated while the transcript scrolls — a regex over a multi-kilobyte notice on every
    /// pass was part of the scroll freeze on long messages.
    func sanitized(_ raw: String) -> String {
        if rawSource == raw { return cleanSource }
        let clean = MarkdownParseStore.shared.sanitized(raw)
        rawSource = raw
        cleanSource = clean
        return clean
    }

    func parse(_ source: String) -> [Block] {
        if text == source { return blocks }
        let fresh = MarkdownParseStore.shared.blocks(for: source)
        text = source
        blocks = fresh
        return fresh
    }
}

/// Parsed markdown for the whole app, bounded, keyed by the text.
///
/// Two things it is for, both measured on the scroll freeze:
///
/// * a row that is destroyed and rebuilt (scroll up, scroll back) does not re-parse its markdown;
/// * a long message the reader opens is parsed once in the process, not once per row instance.
///
/// Bounded by entry count and by characters: the entries are whole message texts and a transcript
/// can hold thousands. Eviction only costs a re-parse of a row someone scrolls back to.
final class MarkdownParseStore {
    static let shared = MarkdownParseStore()

    private let lock = NSLock()
    private var blocks: [String: [Block]] = [:]
    private var order: [String] = []
    private var characters = 0
    private var clean: [String: String] = [:]
    private var cleanOrder: [String] = []

    /// Enough for several screens of rows, small enough to be nothing.
    private let limit = 48
    private let cleanLimit = 96
    private let maxCharacters = 512 * 1024
    private let maxEntryCharacters = 64 * 1024

    func blocks(for source: String) -> [Block] {
        lock.lock()
        if let hit = blocks[source] {
            lock.unlock()
            return hit
        }
        lock.unlock()
        // Parsed outside the lock: a 20 kB message is milliseconds, and holding the lock through it
        // would serialise every other row's lookup behind it.
        let fresh = IncrementalMarkdown.parse(source)
        lock.lock()
        if blocks[source] == nil {
            blocks[source] = fresh
            order.append(source)
            characters += source.count
            while order.count > limit || characters > maxCharacters {
                guard !order.isEmpty else { break }
                let old = order.removeFirst()
                blocks.removeValue(forKey: old)
                characters -= old.count
            }
        }
        lock.unlock()
        return fresh
    }

    /// `DuneFileLinks.removingLinks`, once per distinct message.
    func sanitized(_ raw: String) -> String {
        lock.lock()
        if let hit = clean[raw] {
            lock.unlock()
            return hit
        }
        lock.unlock()
        let stripped = DuneFileLinks.removingLinks(from: raw)
        lock.lock()
        if clean[raw] == nil {
            clean[raw] = stripped
            cleanOrder.append(raw)
            while cleanOrder.count > cleanLimit {
                let old = cleanOrder.removeFirst()
                clean.removeValue(forKey: old)
            }
        }
        lock.unlock()
        return stripped
    }

    /// For tests: what the store is holding.
    var count: Int {
        lock.lock(); defer { lock.unlock() }
        return blocks.count
    }

    func removeAll() {
        lock.lock(); defer { lock.unlock() }
        blocks.removeAll(); order.removeAll(); characters = 0
        clean.removeAll(); cleanOrder.removeAll()
    }
}
