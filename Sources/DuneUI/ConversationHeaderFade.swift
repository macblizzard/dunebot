import SwiftUI

/// The page-coloured fade the transcript scrolls under, between it and the floating chat header.
///
/// The header is a pill, not a bar, so nothing in this chrome should end on a hard edge. This layer
/// paints the active theme's canvas over the rows and masks it with a smooth dissolve: opaque
/// behind the controls, then falling to nothing over the tail below them.
///
/// It deliberately paints the page colour instead of a material. Over the apps' near-black canvas
/// a thin material reads as a lighter grey strip with a short fade at its border — a translucent
/// bar rather than a fade. Dissolving the canvas itself lets the transcript dim gradually into the
/// background, which is what a chat header is expected to do in both themes.
///
/// **Decoration only.** The layer never receives a click, a drag or a selection: a press that
/// starts on a message is a press on the message. Only the header's own controls — the pill, the
/// chips, the search field — are hit-testable, and they are siblings above this view.
public struct ConversationHeaderFade: View {
    /// How far below the top of the conversation the dissolve reaches.
    public var height: CGFloat
    /// The theme's page colour. `Tokens.canvas` unless a surface passes its own.
    public var tint: Color
    /// The opaque part of the dissolve, usually the measured height of the floating controls.
    public var solidHeight: CGFloat

    public init(height: CGFloat = Geometry.chatHeaderFade,
                tint: Color = Tokens.canvas,
                solidHeight: CGFloat? = nil) {
        self.height = height
        self.tint = tint
        self.solidHeight = solidHeight ?? height * 0.55
    }

    public var body: some View {
        tint
            .frame(maxWidth: .infinity)
            .frame(height: height)
            .mask(dissolve)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    /// Solid behind the controls, then an eased ramp to nothing. The gradient is evaluated in the
    /// layer's own bounds, so `solidHeight` is a fraction of `height` rather than a separate size.
    private var dissolve: some View {
        let solidLocation = min(max(solidHeight / max(height, 1), 0), 0.99)
        let fade = 1 - solidLocation
        return LinearGradient(stops: [
            .init(color: .black, location: 0),
            .init(color: .black, location: solidLocation),
            .init(color: .black.opacity(0.90), location: solidLocation + fade * 0.18),
            .init(color: .black.opacity(0.72), location: solidLocation + fade * 0.40),
            .init(color: .black.opacity(0.50), location: solidLocation + fade * 0.62),
            .init(color: .black.opacity(0.26), location: solidLocation + fade * 0.80),
            .init(color: .black.opacity(0.08), location: solidLocation + fade * 0.93),
            .init(color: .clear, location: 1),
        ], startPoint: .top, endPoint: .bottom)
    }
}
