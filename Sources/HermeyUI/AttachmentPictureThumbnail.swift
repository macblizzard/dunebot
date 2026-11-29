import SwiftUI

/// The one size a picture is drawn at in a transcript.
///
/// A thumbnail is not a layout detail that each row gets to re-invent: the owner's own attachment
/// and a picture a bot sent are the *same object* on screen, and the whole complaint that started
/// this was that the second one drew as a file chip instead. So the box lives here, once, and every
/// thumbnail reads it — one corner radius, one height cap, one glyph, on each platform, whatever
/// role the row has and whichever device wrote the message.
///
/// The numbers are the ones the owner's own sends have always had (96 pt on the Mac, 132 pt on the
/// phone), which is what makes "draws like mine" true rather than approximately true.
public enum AttachmentThumbnailMetrics {
    #if os(macOS)
    /// The box a picture is drawn in, both sides.
    public static let side: CGFloat = 96
    public static let cornerRadius: CGFloat = 8
    public static let glyphSize: CGFloat = 8
    public static let glyphInset: CGFloat = 3
    /// How visible the "opens" glyph is at rest. Both thumbnails on a row light it on hover.
    public static let glyphOpacityAtRest: Double = 0.55
    #else
    public static let side: CGFloat = 132
    public static let cornerRadius: CGFloat = 12
    public static let glyphSize: CGFloat = 9
    public static let glyphInset: CGFloat = 6
    public static let glyphOpacityAtRest: Double = 1
    #endif
}

/// A picture in a conversation: the rounded box, the border, and the corner glyph that promises a
/// press opens it.
///
/// Shared by the owner's own thumbnails and by every picture that arrives as a *reference* — a
/// photo sent from the other device, a screenshot a bot saved and linked. Two drawings of the same
/// thing is how one of them ends up looking like a file: that is exactly what happened, and this
/// view is the answer. The look only; what a press does belongs to the row (its viewer, its sheet).
public struct AttachmentPictureThumbnail: View {
    public let image: Image
    public let width: CGFloat
    public let height: CGFloat
    public let cornerRadius: CGFloat
    public let glyphSize: CGFloat
    public let glyphInset: CGFloat
    /// Dimmed at rest by a row that hover-lights it (the Mac), 1 where a pointer is not a thing.
    public let glyphOpacity: Double
    /// The picture's own name, for the accessibility label — the press's promise in words.
    public let name: String

    public init(image: Image,
                name: String,
                width: CGFloat = AttachmentThumbnailMetrics.side,
                height: CGFloat = AttachmentThumbnailMetrics.side,
                cornerRadius: CGFloat = AttachmentThumbnailMetrics.cornerRadius,
                glyphSize: CGFloat = AttachmentThumbnailMetrics.glyphSize,
                glyphInset: CGFloat = AttachmentThumbnailMetrics.glyphInset,
                glyphOpacity: Double = AttachmentThumbnailMetrics.glyphOpacityAtRest) {
        self.image = image
        self.name = name
        self.width = width
        self.height = height
        self.cornerRadius = cornerRadius
        self.glyphSize = glyphSize
        self.glyphInset = glyphInset
        self.glyphOpacity = glyphOpacity
    }

    public var body: some View {
        // A fixed box, not the picture's own aspect: forty photos of forty shapes in one column
        // would otherwise be forty heights, and the transcript is a list. `scaledToFill` keeps the
        // picture's proportions inside it.
        image
            .resizable()
            .scaledToFill()
            .frame(width: width, height: height)
            .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                    .strokeBorder(Tokens.borderStrong, lineWidth: 1)
            )
            .overlay(alignment: .bottomTrailing) {
                Image(systemName: "arrow.up.left.and.arrow.down.right")
                    .font(.system(size: glyphSize, weight: .semibold))
                    .foregroundStyle(Tokens.textSecondary)
                    .padding(glyphInset)
                    .background(Tokens.canvas.opacity(0.75), in: Circle())
                    .padding(glyphInset + 1)
                    .opacity(glyphOpacity)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Attached image \(name)")
            .accessibilityHint("Opens the image")
    }
}
