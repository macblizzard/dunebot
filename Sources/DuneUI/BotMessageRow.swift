import DuneKit
import SwiftUI

/// One bot speaking to another, drawn the same way on the Mac and the iPhone.
///
/// The row is shared because the *drawing* is the contract, not the shell: the other bot's face, its
/// name, one line naming the direction (`Aria → Cody`), the words in that bot's colour, and — on the
/// sender's copy of the exchange — the answer under them. The bodies themselves are not shared: each
/// shell already has its own markdown renderer (the Mac's `MarkdownTextView`, the phone's
/// `MobileMarkdownText`) with its own clamp and its own long-body affordance, and a row that forced
/// one of them on both would have to give up one of those. So the chrome lives here and the body is
/// handed in.
///
/// A row is *drawn*, not parsed: the host stores the participants beside the row (`kind:
/// "bot-message"`), and `BotMessageLabel` carries them. A row that only has the old labelled
/// sentence still parses into a label and reaches this view — which is why an older transcript keeps
/// drawing as it did.
public struct BotMessageRow: View {
    /// What the exchange says: participants, direction, the words and the reply.
    public let label: BotMessageLabel
    /// The *other* bot's profile id — the sender on the receiver's chat, the target on the sender's.
    public let peer: String?
    /// The roster's stored face for that bot, so a green bot cannot speak in a blue row.
    public let face: BotFaceChoice?
    /// The bot whose row this is in the transcript; the colour's last-resort seed.
    public let identity: String
    public var avatarSize: CGFloat = 16
    /// Whether the header draws the phone's chevron (the door to the pair's exchange).
    public var showsDisclosure = false
    /// Whether the face may animate. A transcript row is a record of what was said, not a status.
    public var animates = false
    public var onOpenPair: (String?) -> Void = { _ in }
    /// The rendered words. A shell's own markdown view, already styled and clamped. Named
    /// `words` because `body` is the View protocol's own requirement, not a slot to fill.
    public let words: AnyView
    /// The rendered answer, when this is the sender's copy of an exchange that had one.
    public let reply: AnyView?

    public init(label: BotMessageLabel,
                peer: String?,
                face: BotFaceChoice?,
                identity: String,
                avatarSize: CGFloat = 16,
                showsDisclosure: Bool = false,
                animates: Bool = false,
                onOpenPair: @escaping (String?) -> Void = { _ in },
                words: AnyView,
                reply: AnyView? = nil) {
        self.label = label
        self.peer = peer
        self.face = face
        self.identity = identity
        self.avatarSize = avatarSize
        self.showsDisclosure = showsDisclosure
        self.animates = animates
        self.onOpenPair = onOpenPair
        self.words = words
        self.reply = reply
    }

    private var tint: BotAvatarTint {
        BotAvatarTint.resolve(botID: peer ?? identity, face: face, document: nil)
    }

    public var body: some View {
        let bubble = tint.bubble(lightPage: Tokens.isLightPage)
        VStack(alignment: .leading, spacing: 4) {
            // The attribution is the door to the exchange itself: pressing it opens the record of
            // what these two bots said to each other.
            Button {
                onOpenPair(peer)
            } label: {
                HStack(spacing: 6) {
                    if let peer {
                        BotAvatarView(identity: peer,
                                      color: face?.raw,
                                      size: avatarSize,
                                      animates: animates)
                    }
                    Text(label.headerTitle)
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .lineLimit(1)
                    // One line, one direction, on both chats: the same exchange must not read two
                    // ways on two screens.
                    Text(label.route)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                    if showsDisclosure {
                        Image(systemName: "chevron.right")
                            .font(.system(size: 8, weight: .semibold))
                            .foregroundStyle(Tokens.textTertiary)
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(peer == nil)
            .help("Show the conversation between these two bots")
            .accessibilityLabel("\(label.headerTitle). Show the conversation between these two bots.")
            .duneFocusQuiet()

            words
                .foregroundStyle(bubble.ink)
                .padding(.horizontal, Geometry.bubblePaddingH)
                .padding(.vertical, Geometry.bubblePaddingV)
                .background(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .fill(bubble.fill))
                .overlay(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .strokeBorder(bubble.border, lineWidth: 1))
                .textSelection(.enabled)

            if let reply {
                VStack(alignment: .leading, spacing: 2) {
                    Text("\(label.targetLabel) answered")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.textMuted)
                    reply.textSelection(.enabled)
                }
                .padding(.leading, Geometry.bubblePaddingH)
                .overlay(alignment: .leading) {
                    Rectangle().fill(Tokens.borderStrong).frame(width: 2)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
