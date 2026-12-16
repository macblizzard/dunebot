import SwiftUI

/// The tinted glass the transcript scrolls under, between it and the floating chat header.
///
/// The header is a pill, not a bar, so nothing in this chrome should end on a hard edge. This layer
/// keeps the transcript blurred through the header and its 64 pt tail, washes the blurred rows back
/// toward the active theme's canvas so the glass stays dark instead of turning into a light grey
/// strip, and dissolves the wash smoothly: solid glass behind the controls, then fading to nothing
/// over the tail. The blur itself stays at full strength almost to the bottom and eases out only at
/// the very end, so rows read as defocused glass rather than as dimmed sharp text.
///
/// It is deliberately two layers with two masks. Masking the material and the wash together fades
/// the blur away along with the tint and lets the sharp transcript underneath bleed straight
/// through, which is why an earlier version looked like a plain opacity fade.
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
    /// How much of the tail's end eases the backdrop blur back out to sharp transcript.
    public static let blurFalloff: CGFloat = 24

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
                tint.mask(dissolve)
            } else {
                Rectangle().fill(.ultraThinMaterial)
                    .mask(blurDissolve)
                tint.opacity(contrast == .increased ? increasedContrastTintOpacity : tintOpacity)
                    .mask(dissolve)
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: height)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    /// Solid behind the controls, then an eased ramp to nothing. The gradient is evaluated in the
    /// layer's own bounds, so `solidHeight` is a fraction of `height` rather than a separate size.
    /// Applied to the canvas wash only; the blur has its own mask so it survives the fade.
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

    /// Hold the backdrop blur at full strength through the controls and almost all of the tail,
    /// then ease it out over the last `blurFalloff` points. The alpha here crossfades blurred and
    /// sharp rows only at the tail's very bottom, where the canvas wash has already faded away.
    private var blurDissolve: some View {
        let fullHeight = max(height, 1)
        let falloff = min(Self.blurFalloff, max(height - solidHeight, 1))
        let hold = min(max((height - falloff) / fullHeight, 0), 0.995)
        let span = 1 - hold
        return LinearGradient(stops: [
            .init(color: .black, location: 0),
            .init(color: .black, location: hold),
            .init(color: .black.opacity(0.86), location: hold + span * 0.20),
            .init(color: .black.opacity(0.58), location: hold + span * 0.45),
            .init(color: .black.opacity(0.26), location: hold + span * 0.72),
            .init(color: .clear, location: 1),
        ], startPoint: .top, endPoint: .bottom)
    }
}
