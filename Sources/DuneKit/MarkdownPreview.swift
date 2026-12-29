import Foundation

/// A bounded, Markdown-aware one-line preview for home rows, notification text and cached
/// previews. It extracts the first meaningful line and strips structural tokens without
/// touching literal escaped characters, filenames, identifiers or math.
public enum MarkdownPreview {

    /// The first meaningful line, inline formatting removed, limited to `limit` characters.
    /// Returns nil when the message has no readable prose (blank/empty).
    public static func line(_ text: String, limit: Int = 120) -> String? {
        let source = text.replacingOccurrences(of: "\r\n", with: "\n")
        var inFence = false
        for raw in source.split(separator: "\n", omittingEmptySubsequences: false) {
            let trimmed = String(raw).trimmingCharacters(in: .whitespaces)
            if isFence(trimmed) {
                inFence.toggle()
                continue
            }
            if inFence {
                // The fence marker is skipped; a code excerpt is shown literally (no inline
                // stripping) so a command with stars/underscores is not mangled.
                if !trimmed.isEmpty { return clip(trimmed, limit: limit) }
                continue
            }
            guard let candidate = contentLine(trimmed), !candidate.isEmpty else { continue }
            return clip(candidate, limit: limit)
        }
        return nil
    }

    /// The first meaningful line with block structure removed but inline Markdown markers kept,
    /// for the attributed iOS preview. Bounded before any inline parsing; code fences stay literal.
    public static func rawLine(_ text: String, limit: Int = 240) -> String? {
        rawPreviewLine(text, limit: limit)?.text
    }

    /// Same bounded projection as `rawLine`, plus whether the line came from a fenced code block
    /// (so the attributed preview renders it literally with code styling instead of inline parsing).
    public static func rawPreviewLine(_ text: String, limit: Int = 240) -> (text: String, fenced: Bool)? {
        let source = text.replacingOccurrences(of: "\r\n", with: "\n")
        var inFence = false
        for raw in source.split(separator: "\n", omittingEmptySubsequences: false) {
            let trimmed = String(raw).trimmingCharacters(in: .whitespaces)
            if isFence(trimmed) {
                inFence.toggle()
                continue
            }
            if inFence {
                if !trimmed.isEmpty { return (clip(trimmed, limit: limit), true) }
                continue
            }
            guard let candidate = rawContentLine(trimmed), !candidate.isEmpty else { continue }
            return (clip(candidate, limit: limit), false)
        }
        return nil
    }

    private static func rawContentLine(_ trimmed: String) -> String? {
        guard !trimmed.isEmpty else { return nil }
        let ruleChars = Set("-*_ ")
        if trimmed.count >= 3, trimmed.allSatisfy({ ruleChars.contains($0) }) { return nil }
        if trimmed.contains("-"), trimmed.allSatisfy({ "|:- ".contains($0) }) { return nil }
        var line = trimmed
        if line.hasPrefix("#") {
            let stripped = line.drop { $0 == "#" }
            if stripped.isEmpty || stripped.first == " " || stripped.first == "\t" {
                line = stripped.trimmingCharacters(in: .whitespaces)
                if line.isEmpty { return nil }
            }
        }
        while line.hasPrefix(">") {
            line.removeFirst()
            line = line.trimmingCharacters(in: .whitespaces)
        }
        if line.hasPrefix("- ") || line.hasPrefix("* ") || line.hasPrefix("+ ") {
            line = String(line.dropFirst(2))
            line = stripTaskPrefix(line)
        } else if let numbered = numberedListContent(line) {
            line = numbered
        }
        if line.hasPrefix("[^"), let close = line.firstIndex(of: "]"),
           line[line.index(after: close)...].hasPrefix(":") {
            line = String(line[line.index(close, offsetBy: 2)...]).trimmingCharacters(in: .whitespaces)
        }
        guard !line.isEmpty else { return nil }
        if line.hasPrefix("|") {
            let cells = line.split(separator: "|", omittingEmptySubsequences: true)
                .map { String($0).trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
            guard !cells.isEmpty else { return nil }
            return cells.joined(separator: " · ")
        }
        return line
    }

    private static func clip(_ text: String, limit: Int) -> String {
        let cleaned = text.trimmingCharacters(in: .whitespaces)
        guard cleaned.count > limit else { return cleaned }
        return String(cleaned.prefix(limit))
    }

    private static func isFence(_ line: String) -> Bool {
        line.hasPrefix("```") || line.hasPrefix("~~~")
    }

    private static func contentLine(_ trimmed: String) -> String? {
        guard !trimmed.isEmpty else { return nil }
        // Horizontal rule: only punctuation/space and at least three markers.
        let ruleChars = Set("-*_ ")
        if trimmed.count >= 3, trimmed.allSatisfy({ ruleChars.contains($0) }) { return nil }
        // Table separator (| --- | :---: |).
        if trimmed.contains("-"), trimmed.allSatisfy({ "|:- ".contains($0) }) { return nil }
        var line = trimmed
        // Headings: any depth of leading # followed by space or end.
        if line.hasPrefix("#") {
            let stripped = line.drop { $0 == "#" }
            if stripped.isEmpty || stripped.first == " " || stripped.first == "\t" {
                line = stripped.trimmingCharacters(in: .whitespaces)
                if line.isEmpty { return nil }
            }
        }
        // Blockquote markers (can nest).
        while line.hasPrefix(">") {
            line.removeFirst()
            line = line.trimmingCharacters(in: .whitespaces)
        }
        // Task list / bullet / numbered list markers.
        if line.hasPrefix("- ") || line.hasPrefix("* ") || line.hasPrefix("+ ") {
            line = String(line.dropFirst(2))
            line = stripTaskPrefix(line)
        } else if let numbered = numberedListContent(line) {
            line = numbered
        }
        // Footnote definition marker.
        if line.hasPrefix("[^"), let close = line.firstIndex(of: "]"),
           line[line.index(after: close)...].hasPrefix(":") {
            line = String(line[line.index(close, offsetBy: 2)...]).trimmingCharacters(in: .whitespaces)
        }
        guard !line.isEmpty else { return nil }
        // A table row: render its cells as readable text, skipping empty cells.
        if line.hasPrefix("|") {
            let cells = line.split(separator: "|", omittingEmptySubsequences: true)
                .map { inline(String($0).trimmingCharacters(in: .whitespaces)) }
                .filter { !$0.isEmpty }
            guard !cells.isEmpty else { return nil }
            return cells.joined(separator: " · ")
        }
        let rendered = inline(line)
        guard !rendered.trimmingCharacters(in: .whitespaces).isEmpty else { return nil }
        return rendered
    }

    private static func numberedListContent(_ line: String) -> String? {
        var index = line.startIndex
        var digits = 0
        while index < line.endIndex, line[index].isNumber {
            digits += 1
            index = line.index(after: index)
        }
        guard digits > 0, index < line.endIndex, line[index] == "." || line[index] == ")" else { return nil }
        index = line.index(after: index)
        guard index < line.endIndex, line[index] == " " || line[index] == "\t" else { return nil }
        while index < line.endIndex, line[index] == " " || line[index] == "\t" { index = line.index(after: index) }
        return String(line[index...])
    }

    private static func stripTaskPrefix(_ line: String) -> String {
        for prefix in ["[ ] ", "[x] ", "[X] "] where line.hasPrefix(prefix) {
            return String(line.dropFirst(prefix.count))
        }
        return line
    }

    // MARK: Inline extraction

    private static func inline(_ source: String) -> String {
        // Escaped characters are parked behind private-use placeholders so emphasis/link passes
        // cannot delete or rewrite them. They are restored at the very end.
        var placeholders: [Character] = []
        var chars: [Character] = []
        let input = Array(source)
        var i = 0
        while i < input.count {
            if input[i] == "\\", i + 1 < input.count {
                let placeholder = Character(UnicodeScalar(0xE000 + placeholders.count)!)
                placeholders.append(input[i + 1])
                chars.append(placeholder)
                i += 2
                continue
            }
            chars.append(input[i])
            i += 1
        }
        let masked = String(chars)

        // Inline code spans are literal content: extract them into placeholders while the rest
        // goes through emphasis/link stripping.
        var pieces: [String] = []
        var cursor = masked.startIndex
        var buffer = ""
        func flushBuffer() {
            if !buffer.isEmpty {
                pieces.append(stripEmphasisAndLinks(String(buffer)))
                buffer = ""
            }
        }
        while cursor < masked.endIndex {
            if masked[cursor] == "`" {
                var runEnd = cursor
                while runEnd < masked.endIndex, masked[runEnd] == "`" { runEnd = masked.index(after: runEnd) }
                let ticks = masked.distance(from: cursor, to: runEnd)
                let marker = String(repeating: "`", count: ticks)
                if let close = masked.range(of: marker, range: runEnd..<masked.endIndex) {
                    flushBuffer()
                    let content = String(masked[runEnd..<close.lowerBound])
                        .trimmingCharacters(in: .whitespacesAndNewlines)
                    // An empty code span (``) contributes nothing; otherwise keep its text literal.
                    if !content.isEmpty { pieces.append(content) }
                    cursor = close.upperBound
                    continue
                } else {
                    // Unclosed backtick: drop the marker rather than print it.
                    flushBuffer()
                    buffer = String(masked[runEnd...])
                    cursor = masked.endIndex
                    break
                }
            }
            buffer.append(masked[cursor])
            cursor = masked.index(after: cursor)
        }
        flushBuffer()
        var out = pieces.joined()
        // Restore escaped characters in reverse so placeholder numbering cannot collide.
        for (offset, char) in placeholders.enumerated().reversed() {
            let placeholder = String(Character(UnicodeScalar(0xE000 + offset)!))
            out = out.replacingOccurrences(of: placeholder, with: String(char))
        }
        return out
    }

    private static func stripEmphasisAndLinks(_ source: String) -> String {
        var text = source
        // Images first: ![alt](url) -> alt (or "Image" when alt is empty).
        text = replaceLinks(in: text, image: true)
        // Links: [label](destination) -> label; an empty label falls back to "Link".
        text = replaceLinks(in: text, image: false)
        // Autolinks: <https://…> has no readable label; keep the address text without angle brackets.
        text = replaceAutolinks(in: text)
        // HTML-ish tags are not content.
        text = stripAngleTags(in: text)
        // Emphasis pairs, only when they wrap non-whitespace content and are balanced.
        text = stripMarkers(text, marker: "**")
        text = stripMarkers(text, marker: "__")
        text = stripMarkers(text, marker: "~~")
        text = stripSingle(text, marker: "*")
        text = stripSingle(text, marker: "_")
        return text
    }

    private static func replaceLinks(in source: String, image: Bool) -> String {
        var result = ""
        let chars = Array(source)
        var i = 0
        while i < chars.count {
            let isImage = image && chars[i] == "!" && i + 1 < chars.count && chars[i + 1] == "["
            let isLink = !image && chars[i] == "["
            guard isImage || isLink else {
                result.append(chars[i]); i += 1; continue
            }
            let open = isImage ? i + 1 : i
            guard open + 1 < chars.count,
                  let close = Array(chars.dropFirst(open + 1)).firstIndex(of: "]").map({ $0 + open + 1 }) else {
                result.append(chars[i]); i += 1; continue
            }
            guard close + 1 < chars.count, chars[close + 1] == "(",
                  close + 2 < chars.count,
                  let end = Array(chars.dropFirst(close + 2)).firstIndex(of: ")").map({ $0 + close + 2 }) else {
                // Malformed link: keep the visible label text. If a `(` follows the label, drop
                // the unclosed destination instead of leaking a raw URL into the preview.
                result.append(contentsOf: chars[(open + 1)..<close])
                if close + 1 < chars.count, chars[close + 1] == "(" {
                    i = chars.count
                } else {
                    i = close + 1
                }
                continue
            }
            let label = inline(String(chars[(open + 1)..<close]))
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if isImage {
                result.append(label.isEmpty ? "Image" : label)
            } else {
                result.append(label.isEmpty ? "Link" : label)
            }
            i = end + 1
        }
        return result
    }

    private static func replaceAutolinks(in source: String) -> String {
        var result = ""
        let chars = Array(source)
        var i = 0
        while i < chars.count {
            if chars[i] == "<", i + 1 < chars.count,
               let close = Array(chars.dropFirst(i + 1)).firstIndex(of: ">").map({ $0 + i + 1 }) {
                let inner = String(chars[(i + 1)..<close])
                if inner.hasPrefix("http://") || inner.hasPrefix("https://") || inner.contains("@") {
                    result.append(inner)
                    i = close + 1
                    continue
                }
            }
            result.append(chars[i]); i += 1
        }
        return result
    }

    private static func stripAngleTags(in source: String) -> String {
        var result = ""
        let chars = Array(source)
        var i = 0
        while i < chars.count {
            if chars[i] == "<", i + 1 < chars.count,
               let close = Array(chars.dropFirst(i + 1)).firstIndex(of: ">").map({ $0 + i + 1 }) {
                let inner = String(chars[(i + 1)..<close])
                if inner.first?.isLetter == true || inner.hasPrefix("/") ||
                    inner.hasPrefix("!--") {
                    i = close + 1
                    continue
                }
            }
            result.append(chars[i]); i += 1
        }
        return result
    }

    private static func stripMarkers(_ source: String, marker: String) -> String {
        let chars = Array(source)
        let markerChars = Array(marker)
        let length = markerChars.count
        var output: [Character] = []
        var i = 0
        while i < chars.count {
            if i + length <= chars.count, Array(chars[i..<(i + length)]) == markerChars {
                // Find a closing marker with non-whitespace inside.
                if let close = findMarker(chars, marker: markerChars, from: i + length),
                   close > i + length,
                   let first = chars[i + length...close].first(where: { !$0.isWhitespace }),
                   let last = chars[i + length..<close].last(where: { !$0.isWhitespace }),
                   !first.isWhitespace, !last.isWhitespace {
                    // Keep inner text, continue processing after the closing marker. The inner
                    // text itself is processed on the next loop iterations if it has markers.
                    i += length
                    while i < close {
                        output.append(chars[i])
                        i += 1
                    }
                    i = close + length
                    continue
                }
            }
            output.append(chars[i])
            i += 1
        }
        return String(output)
    }

    private static func findMarker(_ chars: [Character], marker: [Character], from start: Int) -> Int? {
        guard !marker.isEmpty else { return nil }
        var i = start
        while i + marker.count <= chars.count {
            if Array(chars[i..<(i + marker.count)]) == marker { return i }
            i += 1
        }
        return nil
    }

    private static func stripSingle(_ source: String, marker: Character) -> String {
        let chars = Array(source)
        var output: [Character] = []
        var i = 0
        func isWord(_ c: Character) -> Bool { c.isLetter || c.isNumber }
        while i < chars.count {
            if chars[i] == marker {
                // Opening delimiter: must be followed by non-whitespace; for `_`, must not sit
                // inside a word (my_file_name stays intact).
                let previous = i > 0 ? chars[i - 1] : nil
                let next = i + 1 < chars.count ? chars[i + 1] : nil
                let boundaryOK = marker != "_" || !(previous.map(isWord) ?? false)
                if boundaryOK, let next, !next.isWhitespace, next != marker,
                   let close = findClosingSingle(chars, marker: marker, from: i + 1) {
                    let beforeClose = chars[close - 1]
                    let afterClose = close + 1 < chars.count ? chars[close + 1] : nil
                    let closeBoundaryOK = marker != "_" || !(afterClose.map(isWord) ?? false)
                    if !beforeClose.isWhitespace, closeBoundaryOK {
                        // Emit inner text; do not append the two markers.
                        var j = i + 1
                        while j < close { output.append(chars[j]); j += 1 }
                        i = close + 1
                        continue
                    }
                }
            }
            output.append(chars[i])
            i += 1
        }
        return String(output)
    }

    private static func findClosingSingle(_ chars: [Character], marker: Character, from start: Int) -> Int? {
        var i = start
        while i < chars.count {
            if chars[i] == marker {
                // Skip escaped/double markers.
                if i + 1 < chars.count, chars[i + 1] == marker { i += 2; continue }
                if i > 0, chars[i - 1] == marker { i += 1; continue }
                return i
            }
            i += 1
        }
        return nil
    }
}
