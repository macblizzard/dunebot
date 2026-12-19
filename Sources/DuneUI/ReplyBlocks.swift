import DuneRender
import SwiftUI

/// The shared look of a bot reply: one rounded reply block holding typed markdown blocks.
///
/// Prose runs keep the body type; code, tables and quotes are their own inset cards inside the
/// reply; alerts are tinted callouts; a rule is quiet space rather than a drawn line.
public enum ReplyChrome {
    /// The reply block's corner radius.
    public static let radius: CGFloat = 18
    /// Padding inside the reply block: 14 × 8 on the phone, 12 × 7 on the Mac.
    public static var paddingH: CGFloat {
        #if os(macOS)
        12
        #else
        14
        #endif
    }
    public static var paddingV: CGFloat {
        #if os(macOS)
        7
        #else
        8
        #endif
    }
    /// The quiet height a horizontal rule leaves between blocks.
    public static let spacerHeight: CGFloat = 12
    /// Gap between two blocks of one reply.
    public static let blockGap: CGFloat = 11
}

/// The rounded block a bot's reply sits in.
///
/// A slightly raised surface against the canvas — the same treatment the reference gives a bot
/// reply — so an answer reads as one object instead of loose lines on the page.
public struct ReplyBubble: ViewModifier {
    public init() {}

    public func body(content: Content) -> some View {
        content
            .padding(.horizontal, ReplyChrome.paddingH)
            .padding(.vertical, ReplyChrome.paddingV)
            .background(
                RoundedRectangle(cornerRadius: ReplyChrome.radius, style: .continuous)
                    .fill(Tokens.surface.opacity(0.78))
            )
            .overlay(
                RoundedRectangle(cornerRadius: ReplyChrome.radius, style: .continuous)
                    .strokeBorder(Tokens.border.opacity(0.45), lineWidth: 0.75)
            )
    }
}

public extension View {
    /// Wrap a bot reply in the shared rounded reply block.
    func replyBubble() -> some View { modifier(ReplyBubble()) }
}

/// How one GitHub alert kind paints itself.
public enum ReplyAlertStyle {
    public static func title(_ kind: MarkdownAlertKind) -> String {
        switch kind {
        case .note: return "Note"
        case .tip: return "Tip"
        case .important: return "Important"
        case .warning: return "Warning"
        case .caution: return "Caution"
        }
    }

    public static func symbol(_ kind: MarkdownAlertKind) -> String {
        switch kind {
        case .note: return "info.circle.fill"
        case .tip: return "lightbulb.fill"
        case .important: return "exclamationmark.circle.fill"
        case .warning: return "exclamationmark.triangle.fill"
        case .caution: return "exclamationmark.octagon.fill"
        }
    }

    public static func tint(_ kind: MarkdownAlertKind) -> Color {
        switch kind {
        case .note: return Tokens.accent
        case .tip: return Tokens.success
        case .important: return Tokens.accent
        case .warning: return Tokens.warning
        case .caution: return Tokens.danger
        }
    }
}

/// A `> [!NOTE]`-style callout: semantic tint, rounded 10 card, symbol + 13 pt semibold title,
/// then the alert body at body size.
public struct ReplyAlertView: View {
    public var kind: MarkdownAlertKind
    public var text: String
    /// The body size the surrounding transcript uses (17 pt on the phone, 15 pt on the Mac).
    public var bodySize: CGFloat

    public init(kind: MarkdownAlertKind, text: String, bodySize: CGFloat) {
        self.kind = kind
        self.text = text
        self.bodySize = bodySize
    }

    public var body: some View {
        let tint = ReplyAlertStyle.tint(kind)
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Image(systemName: ReplyAlertStyle.symbol(kind))
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(tint)
                Text(ReplyAlertStyle.title(kind))
                    .font(TypeScale.font(Tokens.textMD, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
            }
            if !text.isEmpty {
                Text(InlineMarkdown.attributedString(text))
                    .font(TypeScale.font(bodySize))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineSpacing(TypeScale.chatLineSpacing)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .fill(tint.opacity(0.10))
        )
        .overlay(
            RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .strokeBorder(tint.opacity(0.35), lineWidth: 1)
        )
        .accessibilityElement(children: .combine)
    }
}
