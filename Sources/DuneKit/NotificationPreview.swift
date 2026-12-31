import Foundation

/// One readable-reply preview contract for foreground peeks, local notifications, Bark payloads
/// and future native push. It turns assistant Markdown into plain text without dropping the words
/// a person needs (link labels, list items, code content), preserves Unicode/emoji and gives iOS a
/// generous bounded body instead of a one-line teaser.
public enum NotificationPreview {
    /// How many characters a notification body may carry. Chosen for payload/layout headroom, not
    /// for a single-line capsule or a tiny summary: iOS performs its own final layout/truncation.
    public static let limit = 1200
    public static let noReplyFallback = "Task finished without a text reply."
    public static let newReplyFallback = "New reply"

    /// Convert common Markdown constructs to readable prose while preserving words and line breaks.
    public static func markdownToText(_ raw: String) -> String {
        let input = raw.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
        var lines: [String] = []
        var inFence = false
        for rawLine in input.components(separatedBy: "\n") {
            let trimmed = rawLine.trimmingCharacters(in: .whitespacesAndNewlines)
            let fence = trimmed.hasPrefix("```") || trimmed.hasPrefix("~~~")
            if fence {
                inFence.toggle()
                continue
            }
            if !inFence, isTableDivider(trimmed) { continue }
            var line = trimmed
            if !inFence {
                // Block markers: headings, blockquotes and list bullets are syntax, not words.
                line = line.replacingOccurrences(of: "^#{1,6}[ \t]+", with: "", options: .regularExpression)
                line = line.replacingOccurrences(of: "^>+[ \t]?", with: "", options: .regularExpression)
                line = line.replacingOccurrences(of: "^(?:[-*+]|\\d+[.)])[ \t]+", with: "• ", options: .regularExpression)
                line = line.replacingOccurrences(of: "\\|", with: " ")
            }
            line = inlineText(line)
            line = line.replacingOccurrences(of: "[ \t]+", with: " ", options: .regularExpression)
                .trimmingCharacters(in: .whitespaces)
            lines.append(line)
        }
        // Collapse runs of blank lines to one paragraph break; trim leading/trailing blanks.
        var out: [String] = []
        var blank = false
        for line in lines {
            if line.isEmpty {
                if !out.isEmpty, !blank { out.append("") }
                blank = true
            } else {
                out.append(line)
                blank = false
            }
        }
        while out.last?.isEmpty == true { out.removeLast() }
        return out.joined(separator: "\n")
    }

    /// The notification body for an assistant reply. Missing text never becomes the user's prompt
    /// or a generic "Task completed" when a reply exists; attachment-only and failure replies are
    /// labelled honestly, and the fallback is explicit when there is genuinely nothing to quote.
    public static func replyBody(raw: String?,
                                 attachmentNames: [String] = [],
                                 failureReason: String? = nil,
                                 fallback: String = newReplyFallback) -> String {
        let readable = clip(markdownToText(raw ?? ""))
        if !readable.isEmpty {
            if let failureReason, !failureReason.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                let reason = clip(markdownToText(failureReason))
                if !reason.isEmpty, !readable.localizedCaseInsensitiveContains(reason) {
                    return bounded("Task failed: \(reason)\n\(readable)")
                }
            }
            return readable
        }
        let names = attachmentNames.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        if let failureReason, !failureReason.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return bounded("Task failed: \(clip(markdownToText(failureReason)))")
        }
        if !names.isEmpty {
            return bounded(names.count == 1 ? "Attachment: \(names[0])" : "Attachments: \(names.joined(separator: ", "))")
        }
        if raw != nil, !(raw ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return fallback == newReplyFallback ? noReplyFallback : fallback
        }
        return fallback
    }

    /// Readable Markdown → text with a bound and a single trailing ellipsis when cut. Swift's
    /// Character prefix keeps grapheme clusters (emoji, flags, combining marks) intact.
    public static func bounded(_ text: String, limit: Int = limit) -> String {
        let bound = max(1, limit)
        guard text.count > bound else { return text }
        return String(text.prefix(bound)) + "…"
    }

    public static func clip(_ text: String, limit: Int = limit) -> String {
        let bound = max(1, limit)
        guard text.count > bound else { return text }
        return String(text.prefix(bound - 1)) + "…"
    }

    private static func isTableDivider(_ line: String) -> Bool {
        guard line.contains("-") || line.contains(":") else { return false }
        let allowed = CharacterSet(charactersIn: "-:| ")
        return line.unicodeScalars.allSatisfy { allowed.contains($0) } && line.contains("|")
    }

    private static func inlineText(_ raw: String) -> String {
        var text = raw
        // Images before links: ![alt](url) keeps a readable attachment label; [label](url) keeps label.
        text = text.replacingOccurrences(of: "!\\[([^\\]]*)\\]\\([^)]*\\)",
                                         with: "Attachment: $1", options: .regularExpression)
        text = text.replacingOccurrences(of: "\\[([^\\]]+)\\]\\([^)]*\\)",
                                         with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: "\\[([^\\]]+)\\]\\[([^\\]]+)\\]",
                                         with: "$1", options: .regularExpression)
        text = text.replacingOccurrences(of: "`+", with: "", options: .regularExpression)
        // Emphasis / strikethrough markers; underscores only at word boundaries so snake_case stays.
        text = text.replacingOccurrences(of: "\\*\\*|__|~~", with: "", options: .regularExpression)
        text = text.replacingOccurrences(of: "(?<!\\w)[*_](?=\\S)|(?<=\\S)[*_](?!\\w)", with: "", options: .regularExpression)
        text = text.replacingOccurrences(of: "<[^>]+>", with: "", options: .regularExpression)
        text = text.replacingOccurrences(of: "&amp;", with: "&")
        text = text.replacingOccurrences(of: "&lt;", with: "<")
        text = text.replacingOccurrences(of: "&gt;", with: ">")
        text = text.replacingOccurrences(of: "&quot;", with: "\"")
        text = text.replacingOccurrences(of: "&#39;", with: "'")
        text = text.replacingOccurrences(of: "\\\\([\\`*_{}\\[\\]()#+\\-.!>])", with: "$1", options: .regularExpression)
        return text
    }
}
