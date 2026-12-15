import SwiftUI

/// The glass the transcript scrolls under, between it and the floating chat header.
///
/// The header is a pill, not a bar, so nothing in this chrome should end on a hard edge. This layer
/// samples what is beneath it with the platform's own material, mixes in a light wash of the active
/// theme's canvas, and is masked so the blur and the tint dissolve into the rows below instead of
/// stopping at a line. It is the native reading of the web chat's `.chat-head::before` (PR #54):
/// the same canvas-role tint over a real backdrop blur, the same dissolve, and the same pointer
/// rule, tuned lighter and shorter so the transcript stays recognizable through the glass.
///
/// **Decoration only.** The layer never receives a click, a drag or a selection: a press that
/// starts on a message is a press on the message. Only the header's own controls — the pill, the
/// chips, the search field — are hit-testable, and they are siblings above this view.
///
/// **Reduce Transparency** replaces the material with the theme's canvas: a legible scrim rather
/// than the blur the person asked not to have. `Material` is part of every SwiftUI deployment target
/// these apps support, so that accessibility setting is the one path that chooses the painted
/// surface — and it still dissolves, rather than drawing a flat colour band.
public struct ConversationHeaderFade: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    /// The strength of the material over the transcript. Even the ultra-thin material frosts the
    /// rows enough to hide them at full strength, so it is attenuated to keep the text beneath it
    /// visibly discernible.
    public static let defaultMaterialOpacity: Double = 0.65
    /// The canvas wash over the material at ordinary contrast. The material already frosts the
    /// transcript, so the tint stays light enough for the rows beneath it to remain readable.
    public static let defaultTintOpacity: Double = 0.08
    /// The stronger wash used when the system asks for Increase Contrast. It stays distinct from
    /// the ordinary tint without turning the glass back into an opaque strip.
    public static let defaultIncreasedContrastTintOpacity: Double = 0.22

    /// How far below the top of the conversation the dissolve reaches.
    public var height: CGFloat
    /// The theme's page colour, mixed over the blur. `Tokens.canvas` unless a surface passes its own.
    public var tint: Color
    /// The opaque part of the dissolve, usually the measured height of the floating controls.
    public var solidHeight: CGFloat
    /// The strength of the material blur.
    public var materialOpacity: Double
    /// The canvas wash in ordinary contrast.
    public var tintOpacity: Double
    /// The canvas wash under Increase Contrast.
    public var increasedContrastTintOpacity: Double

    public init(height: CGFloat = Geometry.chatHeaderFade,
                tint: Color = Tokens.canvas,
                solidHeight: CGFloat? = nil,
                materialOpacity: Double = ConversationHeaderFade.defaultMaterialOpacity,
                tintOpacity: Double = ConversationHeaderFade.defaultTintOpacity,
                increasedContrastTintOpacity: Double = ConversationHeaderFade.defaultIncreasedContrastTintOpacity) {
        self.height = height
        self.tint = tint
        self.solidHeight = solidHeight ?? height * 0.55
        self.materialOpacity = materialOpacity
        self.tintOpacity = tintOpacity
        self.increasedContrastTintOpacity = increasedContrastTintOpacity
    }

    public var body: some View {
        ZStack {
            if reduceTransparency {
                tint
            } else {
                Rectangle().fill(.ultraThinMaterial).opacity(materialOpacity)
                // Let the material blur the transcript instead of painting a nearly opaque
                // strip over it. The controls carry their own glass for label contrast.
                tint.opacity(contrast == .increased ? increasedContrastTintOpacity : tintOpacity)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: height)
        .mask(dissolve)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    /// Solid behind the controls, then falling to nothing. The hold is just past the pill's own
    /// height, so the title always has a surface while the first row already has a way out.
    private var dissolve: some View {
        let solidLocation = min(max(solidHeight / max(height, 1), 0), 0.99)
        return LinearGradient(stops: [
            .init(color: .black, location: 0),
            .init(color: .black, location: solidLocation),
            .init(color: .black.opacity(0.85), location: solidLocation + (1 - solidLocation) * 0.25),
            .init(color: .black.opacity(0.50), location: solidLocation + (1 - solidLocation) * 0.50),
            .init(color: .black.opacity(0.15), location: solidLocation + (1 - solidLocation) * 0.75),
            .init(color: .clear, location: 1),
        ], startPoint: .top, endPoint: .bottom)
    }
}
