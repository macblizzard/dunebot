import SwiftUI

/// The tinted glass the transcript scrolls under, between it and the floating chat header.
///
/// The header is a pill, not a bar, so nothing in this chrome should end on a hard edge. This layer
/// blurs the rows with the platform's thin material, washes them back toward the active theme's
/// canvas so the glass stays dark instead of turning into a light grey strip, and masks both with
/// a smooth dissolve: solid glass behind the controls, then falling to nothing over the tail.
/// Text above the pill therefore stays faintly visible through the glass rather than turning
/// opaque, and dims out gradually below it.
///
/// **Decoration only.** The layer never receives a click, a drag or a selection: a press that
/// starts on a message is a press on the message. Only the header's own controls — the pill, the
/// chips, the search field — are hit-testable, and they are siblings above this view.
public struct ConversationHeaderFade: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    /// The canvas wash over the material. The material blurs the transcript, and this wash keeps
    /// it close to the page colour while still leaving the blurred text faintly visible.
    public static let defaultTintOpacity: Double = 0.72
    /// The stronger wash used when the system asks for Increase Contrast.
    public static let defaultIncreasedContrastTintOpacity: Double = 0.86

    /// How far below the top of the conversation the dissolve reaches.
    public var height: CGFloat
    /// The theme's page colour, mixed over the blur. `Tokens.canvas` unless a surface passes its own.
    public var tint: Color
    /// The solid part of the dissolve, usually the measured height of the floating controls.
    public var solidHeight: CGFloat
    /// The canvas wash in ordinary contrast.
    public var tintOpacity: Double
    /// The canvas wash under Increase Contrast.
    public var increasedContrastTintOpacity: Double

    public init(height: CGFloat = Geometry.chatHeaderFade,
                tint: Color = Tokens.canvas,
                solidHeight: CGFloat? = nil,
                tintOpacity: Double = ConversationHeaderFade.defaultTintOpacity,
                increasedContrastTintOpacity: Double = ConversationHeaderFade.defaultIncreasedContrastTintOpacity) {
        self.height = height
        self.tint = tint
        self.solidHeight = solidHeight ?? height * 0.55
        self.tintOpacity = tintOpacity
        self.increasedContrastTintOpacity = increasedContrastTintOpacity
    }

    public var body: some View {
        ZStack {
            if reduceTransparency {
                tint
            } else {
                Rectangle().fill(.ultraThinMaterial)
                tint.opacity(contrast == .increased ? increasedContrastTintOpacity : tintOpacity)
            }
        }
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
