import Foundation
import UIKit
import DuneKit
import DuneRender
import DuneUI

/// TextKit measurement shared by the row model and the row views.
///
/// The height of every row is produced before the table asks for it, using the same fonts,
/// attributes and line spacing the cell draws with. The table has no self-sizing path and no
/// callback that reports a proposed height back into the layout.
enum ChatRowTextMetrics {
    /// Scaled body font matching `TypeScale.font(TypeScale.chatBody)` on iOS.
    static var bodyFont: UIFont {
        let size = TypeScale.pointSize(TypeScale.chatBody)
        return UIFontMetrics(forTextStyle: .body).scaledFont(for: UIFont.systemFont(ofSize: size))
    }

    /// Scaled secondary font for system notes.
    static var smallFont: UIFont {
        let size = TypeScale.pointSize(TypeScale.sm)
        return UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: UIFont.systemFont(ofSize: size))
    }

    /// Scaled reasoning font.
    static var reasoningFont: UIFont {
        let size = TypeScale.pointSize(TypeScale.sm)
        let base = UIFont.italicSystemFont(ofSize: size)
        return UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: base)
    }

    static var timestampFont: UIFont {
        UIFont.monospacedDigitSystemFont(ofSize: 10, weight: .regular)
    }

    static var codeFont: UIFont {
        let size = TypeScale.pointSize(13)
        return UIFontMetrics(forTextStyle: .footnote)
            .scaledFont(for: UIFont.monospacedSystemFont(ofSize: size, weight: .regular))
    }

    static var monoFont: UIFont {
        let size = TypeScale.pointSize(11.5)
        return UIFontMetrics(forTextStyle: .footnote)
            .scaledFont(for: UIFont.monospacedSystemFont(ofSize: size, weight: .regular))
    }

    /// The exact TextKit measurement used for prose and timestamps.
    static func measure(attributed: NSAttributedString, width: CGFloat) -> ChatSize {
        let limit = max(1, width)
        let storage = NSTextStorage(attributedString: attributed)
        let layout = NSLayoutManager()
        let container = NSTextContainer(size: CGSize(width: limit,
                                                     height: .greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        container.lineBreakMode = .byWordWrapping
        container.widthTracksTextView = false
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        layout.ensureLayout(for: container)
        let used = layout.usedRect(for: container)
        let measuredWidth = used.width > 0 ? min(limit, ceil(used.width)) : 0
        let measuredHeight = ceil(used.height)
        return ChatSize(width: measuredWidth, height: measuredHeight)
    }

    static func measure(text: String,
                        font: UIFont,
                        width: CGFloat,
                        lineSpacing: CGFloat = 0,
                        paragraphSpacing: CGFloat = 0,
                        color: UIColor = .label) -> ChatSize {
        guard !text.isEmpty else { return ChatSize(width: 0, height: 0) }
        let style = NSMutableParagraphStyle()
        style.lineSpacing = lineSpacing
        style.paragraphSpacing = paragraphSpacing
        style.lineBreakMode = .byWordWrapping
        let attributed = NSAttributedString(string: text, attributes: [
            .font: font,
            .foregroundColor: color,
            .paragraphStyle: style,
        ])
        return measure(attributed: attributed, width: width)
    }

    static func timestampSize(_ label: String) -> ChatSize {
        let measured = measure(text: label,
                               font: timestampFont,
                               width: 140,
                               lineSpacing: 0)
        return ChatSize(width: max(ChatLayout.timestampDefaultSize.width, ceil(measured.width)),
                        height: max(ChatLayout.timestampDefaultSize.height, ceil(measured.height)))
    }

    /// Plain user prose, measured with the same attributed string the cell draws.
    static func measurePlain(_ text: String, width: CGFloat) -> ChatSize {
        guard !text.isEmpty else { return ChatSize(width: 0, height: 0) }
        let attributed = MobileProse.plain(text)
        return measure(attributed: attributed, width: width)
    }

    /// Markdown body measured block by block with the same metrics as `MobileMarkdownText`.
    static func measureMarkdown(_ text: String,
                                width: CGFloat,
                                rawForLinks: String? = nil) -> ChatSize {
        guard !text.isEmpty else { return ChatSize(width: 0, height: 0) }
        let blocks = IncrementalMarkdown.parse(DuneFileLinks.removingLinks(from: text))
        let runs = MobileMarkdownText.runs(of: blocks)
        var totalHeight: CGFloat = 0
        var widest: CGFloat = 0
        var pieceCount = 0

        for run in runs {
            let measured: ChatSize
            switch run {
            case .prose(let prose):
                let attributed = MobileProse.attributed(for: prose)
                measured = measure(attributed: attributed, width: width)
            case .block(let block):
                measured = measureBlock(block, width: width)
            }
            if pieceCount > 0 { totalHeight += ReplyChrome.blockGap }
            totalHeight += measured.height
            widest = max(widest, measured.width)
            pieceCount += 1
        }

        if let rawForLinks, rawForLinks == text {
            let links = DuneFileLinks.find(in: rawForLinks)
            if !links.isEmpty {
                let cardHeight = measureFileLinkCards(links, width: width)
                if pieceCount > 0 { totalHeight += ReplyChrome.blockGap }
                totalHeight += cardHeight
            }
        }
        return ChatSize(width: widest, height: ceil(totalHeight))
    }

    private static func measureBlock(_ block: Block, width: CGFloat) -> ChatSize {
        let bodySize = TypeScale.chatBody
        let body = bodyFont
        let lineSpacing = TypeScale.chatLineSpacing
        switch block {
        case .paragraph(let text):
            return measureInline(text, size: bodySize, font: body, width: width,
                                 lineSpacing: lineSpacing, color: UIColor(Tokens.textSecondary))
        case .heading(let level, let text):
            let size = bodySize + (level <= 1 ? 3 : 1)
            let font = UIFont.systemFont(ofSize: TypeScale.pointSize(size), weight: .semibold)
            let measured = measureInline(text, size: size, font: font, width: width,
                                         lineSpacing: lineSpacing, color: UIColor(Tokens.textPrimary))
            return ChatSize(width: measured.width, height: measured.height + 2)
        case .bullet(let text):
            let indent: CGFloat = 16
            let measured = measureInline(text, size: bodySize, font: body, width: max(1, width - indent),
                                         lineSpacing: lineSpacing, color: UIColor(Tokens.textSecondary))
            return ChatSize(width: measured.width, height: measured.height)
        case .numbered(let index, let text):
            let marker = "\(index). "
            let markerWidth = max(16, ("\(index)." as NSString).size(withAttributes: [.font: body]).width + 8)
            let measured = measureInline(text, size: bodySize, font: body,
                                         width: max(1, width - markerWidth),
                                         lineSpacing: lineSpacing, color: UIColor(Tokens.textSecondary))
            _ = marker
            return ChatSize(width: measured.width, height: measured.height)
        case .code(_, let bodyText, _):
            let lines = max(1, bodyText.components(separatedBy: "\n").count)
            let code = measure(text: bodyText.isEmpty ? " " : bodyText,
                               font: codeFont,
                               width: max(1, width - 20),
                               lineSpacing: 4,
                               color: UIColor(Tokens.textSecondary))
            let codeHeight = max(code.height, CGFloat(lines) * ceil(codeFont.lineHeight + 4))
            return ChatSize(width: width, height: codeHeight + 40 + 10)
        case .table(let table):
            return measureTable(table, width: width)
        case .quote(let text):
            return measureInline(text, size: bodySize, font: body, width: max(1, width - 12),
                                 lineSpacing: lineSpacing, color: UIColor(Tokens.textMuted))
        case .alert(_, let text):
            let bodyHeight = measureInline(text, size: bodySize, font: body,
                                           width: max(1, width - 24),
                                           lineSpacing: lineSpacing,
                                           color: UIColor(Tokens.textSecondary)).height
            return ChatSize(width: width, height: bodyHeight + 42)
        case .rule:
            return ChatSize(width: 0, height: ReplyChrome.spacerHeight)
        }
    }

    private static func measureInline(_ source: String,
                                      size: CGFloat,
                                      font: UIFont,
                                      width: CGFloat,
                                      lineSpacing: CGFloat,
                                      color: UIColor) -> ChatSize {
        // Inline spans can include code; using the body font's metrics for the paragraph preserves
        // the same wrapping contract as the attributed renderer while keeping O(lines) work.
        let style = NSMutableParagraphStyle()
        style.lineSpacing = lineSpacing
        style.lineBreakMode = .byWordWrapping
        let text = source
            .replacingOccurrences(of: "**", with: "")
            .replacingOccurrences(of: "__", with: "")
            .replacingOccurrences(of: "~~", with: "")
            .replacingOccurrences(of: "`", with: "")
        let attributed = NSAttributedString(string: text, attributes: [
            .font: font,
            .foregroundColor: color,
            .paragraphStyle: style,
        ])
        _ = size
        return measure(attributed: attributed, width: width)
    }

    private static func measureTable(_ table: MarkdownTable, width: CGFloat) -> ChatSize {
        let body = bodyFont
        let columns = max(1, table.header.count)
        var widths: [CGFloat] = Array(repeating: 64, count: columns)
        for column in 0..<columns {
            var longest = column < table.header.count ? table.header[column].count : 0
            for row in table.rows where column < row.count {
                longest = max(longest, row[column].count)
            }
            widths[column] = min(240, max(64, CGFloat(longest) * 8.2 + 4))
        }
        var total: CGFloat = 0
        func rowHeight(_ cells: [String]) -> CGFloat {
            var tallest: CGFloat = 22
            for (column, cell) in cells.enumerated() where column < widths.count {
                let measured = measure(text: cell, font: body,
                                       width: max(1, widths[column] - 18),
                                       lineSpacing: 2,
                                       color: UIColor(Tokens.textSecondary))
                tallest = max(tallest, measured.height)
            }
            return tallest + 14
        }
        total += rowHeight(table.header)
        for row in table.rows { total += rowHeight(row) }
        // One hairline per body row, and a small border allowance.
        total += CGFloat(max(0, table.rows.count)) * 0.5 + 2
        let tableWidth = widths.reduce(0, +)
        return ChatSize(width: min(width, tableWidth), height: ceil(total))
    }

    private static func measureFileLinkCards(_ links: [DuneFileLink], width: CGFloat) -> CGFloat {
        guard !links.isEmpty else { return 0 }
        return CGFloat(links.count) * 54 + CGFloat(max(0, links.count - 1)) * 6
    }
}
