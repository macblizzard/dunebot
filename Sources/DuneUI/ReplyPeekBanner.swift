import DuneKit
import SwiftUI

/// The in-app counterpart of a reply banner: a glass capsule under the top edge with the bot's
/// face, its name, the reply's first two lines and a "+N" when other replies arrived behind it.
/// Tapping opens that bot's chat; swiping up sends the capsule away. It never stacks a second
/// card over the chat — a newer reply takes the card's place and counts the rest.
public struct ReplyPeekBanner: View {
    public let notice: ReplyPeekNotice
    public let faceColor: String?
    public let onOpen: () -> Void
    public let onDismiss: () -> Void

    public init(notice: ReplyPeekNotice,
                faceColor: String? = nil,
                onOpen: @escaping () -> Void,
                onDismiss: @escaping () -> Void) {
        self.notice = notice
        self.faceColor = faceColor
        self.onOpen = onOpen
        self.onDismiss = onDismiss
    }

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: 22, style: .continuous)
    }

    public var body: some View {
        HStack(alignment: .center, spacing: 10) {
            BotAvatarView(identity: notice.botID, color: faceColor, size: 36)
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 6) {
                    Text(notice.botName)
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)
                    if notice.others > 0 {
                        Text("+\(notice.others)")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(Tokens.textSecondary)
                    }
                }
                Text(notice.body)
                    .font(.system(size: 15))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: shape)
        .overlay(shape.strokeBorder(Tokens.border.opacity(0.65), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.28), radius: 14, y: 6)
        .contentShape(shape)
        .onTapGesture(perform: onOpen)
        .simultaneousGesture(
            DragGesture(minimumDistance: 10).onEnded { value in
                if value.translation.height < -24 { onDismiss() }
            }
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(notice.botName) replied: \(notice.body)")
        .accessibilityHint("Opens the chat")
        .accessibilityAddTraits(.isButton)
    }
}
