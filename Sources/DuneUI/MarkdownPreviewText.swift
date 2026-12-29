import SwiftUI
import Foundation
import DuneKit
import DuneRender

/// iOS single-line styled preview built from the shared inline Markdown parser (`InlineMarkdown`),
/// not a second regex implementation. Bounded before and after parsing; links stay readable labels
/// and are never tappable inside list rows. The plain string remains the accessibility label,
/// search text and notification body.
public enum PreviewMarkdownRenderer {
    public static func attributed(from raw: String, limit: Int = 120) -> AttributedString? {
        guard limit > 0 else { return nil }
        // Plain previews (the common case) need no AttributedString at all: the caller's plain
        // projection is already the accessible text, and Text(String) is cheaper while scrolling.
        guard raw.rangeOfCharacter(from: CharacterSet(charactersIn: "*_`~[<\\")) != nil else {
            return nil
        }
        guard let parsed = MarkdownPreview.rawPreviewLine(raw, limit: max(limit * 2, 160)) else {
            return nil
        }
        let line = parsed.text
        if parsed.fenced {
            // Code fence content is literal: no emphasis/link parsing. Styled as inline code so it
            // reads as code in the single-line row preview.
            var piece = AttributedString(String(line.prefix(limit)))
            if !piece.characters.isEmpty { piece.inlinePresentationIntent = [.code] }
            return piece.characters.isEmpty ? nil : piece
        }
        var result = AttributedString()
        var used = 0
        for span in InlineMarkdown.spans(line) {
            guard used < limit else { break }
            var text = span.text
            if text.count > limit - used { text = String(text.prefix(limit - used)) }
            guard !text.isEmpty else { continue }
            used += text.count
            var piece = AttributedString(text)
            var intent: InlinePresentationIntent = []
            if span.styles.contains(.strong) { intent.insert(.stronglyEmphasized) }
            if span.styles.contains(.emphasis) { intent.insert(.emphasized) }
            if span.styles.contains(.strikethrough) { intent.insert(.strikethrough) }
            if span.styles.contains(.code) { intent.insert(.code) }
            if !intent.isEmpty { piece.inlinePresentationIntent = intent }
            // Links are intentionally not given a `.link` attribute: labels are readable, never
            // tappable inside a list row, and no URL is fetched.
            result.append(piece)
        }
        return result.characters.isEmpty ? nil : result
    }
}

/// Small bounded memo so scrolling/body updates do not re-parse the same preview repeatedly.
@MainActor
final class PreviewMarkdownCache {
    static let shared = PreviewMarkdownCache()
    private final class Box { let value: AttributedString?; init(_ value: AttributedString?) { self.value = value } }
    private let cache: NSCache<NSString, Box> = {
        let cache = NSCache<NSString, Box>()
        cache.countLimit = 512
        return cache
    }()

    func attributed(for raw: String, limit: Int = 120) -> AttributedString? {
        let key = "\(limit)|\(raw)" as NSString
        if let hit = cache.object(forKey: key) { return hit.value }
        let value = PreviewMarkdownRenderer.attributed(from: raw, limit: limit)
        cache.setObject(Box(value), forKey: key)
        return value
    }
}

/// Styled preview text with the plain projection as both fallback and accessibility label.
public struct MarkdownPreviewText: View {
    public var raw: String?
    public var plain: String
    public var limit: Int
    @State private var rendered: AttributedString?

    @MainActor
    public init(raw: String?, plain: String, limit: Int = 120) {
        self.raw = raw
        self.plain = plain
        self.limit = limit
        _rendered = State(initialValue: raw.flatMap {
            PreviewMarkdownCache.shared.attributed(for: $0, limit: limit)
        })
    }

    public var body: some View {
        Group {
            if let rendered {
                Text(rendered)
            } else {
                Text(plain)
            }
        }
        .accessibilityLabel(plain)
        .onChange(of: raw) { _, new in
            rendered = new.flatMap { PreviewMarkdownCache.shared.attributed(for: $0, limit: limit) }
        }
    }
}
