import DuneKit
import DuneRender
import Foundation
import SwiftUI

/// A Markdown file from the host's store, drawn as the transcript draws a reply.
///
/// The Library used to show every text file as monospaced source. That is right for a log, a JSON
/// document or a Swift file, and wrong for a `.md`: a README is written to be read. This view is the
/// one Markdown body both app shells use — `HostFileViewer` on the phone and the Mac's shared-file
/// pane — so headings, emphasis, lists, links, code and pipe tables cannot drift between them.
///
/// The parse is `DuneRender`'s (the same block and inline layers the conversation uses), and the
/// drawing is deliberately plain SwiftUI: it is a document, not a streaming transcript, so there is
/// no caret, no clamp and no syntax-highlighted token palette. Links open only `http`, `https` and
/// `mailto`; anything else stays the text the file wrote.
public struct HostMarkdownView: View {
    public let text: String

    public init(text: String) {
        self.text = text
    }

    public var body: some View {
        let blocks = IncrementalMarkdown.parse(text)
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                    HostMarkdownBlock(block: block)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
        }
        // A reply may link to the web. It may not hand `file:`, `javascript:` or a custom scheme to
        // the system: that is a click on a handler chosen by whatever wrote the file.
        .environment(\.openURL, OpenURLAction { url in
            guard let scheme = url.scheme?.lowercased(),
                  scheme == "http" || scheme == "https" || scheme == "mailto" else {
                return .discarded
            }
            return .systemAction
        })
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Markdown document")
    }
}

private struct HostMarkdownBlock: View {
    let block: Block

    private var bodySize: CGFloat { TypeScale.md }
    private var codeSize: CGFloat { TypeScale.sm }

    @ViewBuilder
    var body: some View {
        switch block {
        case .paragraph:
            HostMarkdownText(attributed: BlockText.attributed(for: block),
                             size: bodySize,
                             color: Tokens.textSecondary)

        case .heading(let level, _):
            HostMarkdownText(attributed: BlockText.attributed(for: block),
                             size: headingSize(level),
                             weight: .semibold,
                             color: Tokens.textPrimary)
                .padding(.top, 2)

        case .bullet, .numbered:
            HostMarkdownText(attributed: BlockText.attributed(for: block),
                             size: bodySize,
                             color: Tokens.textSecondary)
                .padding(.leading, 12)

        case .quote:
            HStack(alignment: .top, spacing: 9) {
                RoundedRectangle(cornerRadius: 1, style: .continuous)
                    .fill(Tokens.borderFocus)
                    .frame(width: 2)
                HostMarkdownText(attributed: BlockText.attributed(for: block),
                                 size: bodySize,
                                 color: Tokens.textMuted)
            }
            .fixedSize(horizontal: false, vertical: true)

        case .code(let language, let code, _):
            codeBlock(language: language, code: code)

        case .table(let table):
            HostMarkdownTable(table: table, bodySize: bodySize)

        case .alert(let kind, let text):
            ReplyAlertView(kind: kind, text: text, bodySize: bodySize)
        case .rule:
            // A rule is quiet space, not a drawn line, the way the reference lays it out.
            Color.clear.frame(height: ReplyChrome.spacerHeight)
        }
    }

    private func headingSize(_ level: Int) -> CGFloat {
        switch level {
        case 1: return bodySize + 4
        case 2: return bodySize + 2
        case 3: return bodySize + 1
        default: return bodySize
        }
    }

    private func codeBlock(language: String?, code: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Text(language.flatMap { $0.isEmpty ? nil : $0 } ?? "code")
                    .font(TypeScale.mono(10, weight: .medium))
                    .foregroundStyle(Tokens.textTertiary)
                    .lineLimit(1)
                Spacer(minLength: 4)
            }
            .padding(.horizontal, 8)
            .padding(.top, 6)

            ScrollView(.horizontal, showsIndicators: false) {
                Text(code.isEmpty ? " " : code)
                    .font(TypeScale.mono(codeSize))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineSpacing(3)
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

/// Inline prose, styled run by run from `DuneRender`'s semantic attributes.
///
/// `BlockText.attributed` carries bare meanings (`BoldAttribute`, `InlineCodeAttribute`, `link`),
/// not fonts; this is where a meaning becomes this design system's type and ink.
private struct HostMarkdownText: View {
    let attributed: AttributedString
    var size: CGFloat
    var weight: Font.Weight = .regular
    var color: Color = Tokens.textSecondary

    var body: some View {
        #if os(macOS)
        // `.textSelection(.enabled)` and a live link are mutually exclusive on the Mac: a click
        // starts a selection and the link never fires. A document with a link keeps the link; one
        // without keeps selection, which is the same rule the transcript uses.
        if carriesLink {
            renderedText
                .lineSpacing(3)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            selectableText
        }
        #else
        selectableText
        #endif
    }

    private var selectableText: some View {
        renderedText
            .lineSpacing(3)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
    }

    private var carriesLink: Bool {
        attributed.runs.contains { $0.link != nil }
    }

    private var renderedText: Text {
        var result = AttributedString()
        for run in attributed.runs {
            let slice = attributed.characters[run.range]
            guard !slice.isEmpty else { continue }

            let attributes = run.attributes
            let isBold = attributes[BoldAttribute.self] == true
            let isItalic = attributes[ItalicAttribute.self] == true
            let isInlineCode = attributes[InlineCodeAttribute.self] == true
            let isStruck = attributes[StrikethroughAttribute.self] == true
            let isCodeBlock = attributes[CodeBlockAttribute.self] != nil
            let isMonospaced = isCodeBlock || isInlineCode

            var font = TypeScale.font(isMonospaced ? TypeScale.sm : size,
                                      weight: isBold ? .semibold : weight,
                                      design: isMonospaced ? .monospaced : .default)
            if isItalic { font = font.italic() }

            var segment = AttributedString(String(slice))
            segment.font = font
            if let link = safeLink(run.link) {
                segment.link = link
                segment.foregroundColor = Tokens.accentText
                segment.underlineStyle = .single
            } else if isMonospaced {
                segment.foregroundColor = Tokens.textPrimary
            } else {
                segment.foregroundColor = color
            }
            if isStruck { segment.strikethroughStyle = .single }
            result.append(segment)
        }
        return Text(result)
    }

    /// A file may write a `javascript:` or `file:` link. It is shown as the words it is, never as a
    /// clickable handler, and the view's `openURL` guard refuses it a second time.
    private func safeLink(_ url: URL?) -> URL? {
        guard let url, let scheme = url.scheme?.lowercased(),
              scheme == "http" || scheme == "https" || scheme == "mailto" else { return nil }
        return url
    }
}

/// A GitHub pipe table as a real grid, matching the transcript's shape at document size.
private struct HostMarkdownTable: View {
    let table: MarkdownTable
    let bodySize: CGFloat

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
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
        .accessibilityElement(children: .contain)
        .accessibilityLabel(table.plainText)
    }

    private func row(_ cells: [String], isHeader: Bool) -> some View {
        HStack(alignment: .top, spacing: 0) {
            ForEach(Array(cells.enumerated()), id: \.offset) { column, cell in
                if column > 0 {
                    Hairline(.vertical, color: Tokens.borderGrouped)
                }
                HostMarkdownText(attributed: InlineMarkdown.attributedString(cell),
                                 size: bodySize,
                                 weight: isHeader ? .semibold : .regular,
                                 color: isHeader ? Tokens.textPrimary : Tokens.textSecondary)
                    .multilineTextAlignment(textAlignment(for: column))
                    .frame(width: width(for: column), alignment: alignment(for: column))
                    .padding(.horizontal, 8)
                    .padding(.vertical, 6)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(isHeader ? Tokens.surface : Color.clear)
    }

    private func width(for column: Int) -> CGFloat {
        var longest = column < table.header.count ? table.header[column].count : 0
        for cells in table.rows where column < cells.count {
            longest = max(longest, cells[column].count)
        }
        let estimate = CGFloat(longest) * (bodySize * 0.52) + 4
        return min(bodySize * 18, max(bodySize * 4.5, estimate))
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
