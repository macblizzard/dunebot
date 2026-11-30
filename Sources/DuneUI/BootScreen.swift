import DuneKit
import SwiftUI

/// The launch screen: the brand's own splash, still, over the window until the app is usable.
///
/// This is the screen that covers the window between the process starting and the app being usable
/// — the socket dialled, the roster answered, the selected bot's sessions read. `LaunchReadiness`
/// owns *when* it goes away; this view owns only what it looks like, which is why it takes no
/// readiness, no model and no motion.
///
/// ```swift
/// LaunchGateView(model: app.model, isPaired: { app.isPaired }) {
///     BootScreen()
/// } content: {
///     RootView()
/// }
/// ```
///
/// ## The artwork is the product's, not a drawing of it
///
/// The previous splash drew a face assembled in code — a mark image, plus a pair of eyelid shapes
/// animated over eyes whose coordinates were measured from that one PNG. The product is Dunebot
/// now and the brand ships its own launch art (`docs/brand/splash-1290x2796.png`,
/// `docs/brand/lockup-horizontal.png`), so the screen draws *that* instead: the phone gets the
/// portrait splash edge to edge, the Mac gets the horizontal lockup on its canvas. Both are copied
/// into `Apps/Shared/BrandAssets.xcassets` (`DunebotSplash`, `DunebotLockup`) — the one catalog both
/// apps compile — because `Image(_:)` resolves through the *app's* catalog and a package resource
/// bundle name is not a thing the image loader sees on iOS. A name that does not resolve draws
/// nothing at all, and a splash with no artwork reads as "no splash", which is how this shipped once
/// (`0.1.482`).
///
/// That also retired the blink (asked for 2026-11-17, "would it be possible to add a eye blink on
/// app boot screen during bootup"). The eyelids were two rounded rectangles at fractions of the
/// retired 790 × 770 mark, painted in that face's own greys; the brand's artwork has its own eyes,
/// in its own places, at a size where a lid would cover more than the eye. Nothing replaces them:
/// the launch screen is still, and still costs nothing per frame — no `TimelineView`, no repeating
/// animation, no timer on the render path.
public struct BootScreen: View {

    /// The lockup's width on the Mac, in points. The lockup is 1600 × 460, so this is 280 × 80.5.
    /// The phone ignores it: the splash fills the screen, whose aspect (1290 × 2796, 0.461) is within
    /// a thousandth of a modern iPhone's.
    public static let artworkWidth: CGFloat = 280

    /// How long the launch screen takes to leave once the app is usable.
    ///
    /// 180 ms, the reference's own layer fade (`logo-avatar-layer-in` / `logo-avatar-layer-out`,
    /// `packages/ui-web/src/logo-avatar.css`): long enough that the app does not appear to snap, short
    /// enough that it is a transition rather than a wait. There is no matching fade *in* — the launch
    /// screen is at full opacity on its first frame, because a splash that fades up is a splash that
    /// showed a white window first.
    public static let fadeOutDuration: Double = 0.18

    /// What VoiceOver says while the app is not up yet.
    public var label: String
    /// The fill. `nil` is `Tokens.bootSurface`, the brand's night — the colour the launch art's own
    /// field is baked in, so the artwork and the page are one surface with no tile edge. A caller
    /// may override it, but nothing does.
    public var background: Color?

    public init(label: String = "Starting", background: Color? = nil) {
        self.label = label
        self.background = background
    }

    public var body: some View {
        let fill = background ?? Tokens.bootSurface
        ZStack {
            // The boot surface is under the artwork, not replaced by it: a cached or missing image
            // still leaves the product's own colour on screen rather than the system's white, and
            // that colour is the one the artwork's field is baked in (`night`), so image and page
            // are a single continuous surface — there is no tile edge to show.
            fill

            #if os(iOS)
            splash
            #else
            lockup
            #endif
        }
        // The fill reaches the window's edges: on iOS that is under the status bar and the home
        // indicator, on the Mac under the (hidden) title bar, which is the whole point of a launch
        // screen — a canvas that stops short of an edge shows the system's own white in the gap.
        .ignoresSafeArea()
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(label))
    }

    #if os(iOS)
    /// The portrait splash, filled to the screen and clipped rather than letterboxed: the artwork's
    /// field is the boot surface (`night`), so a band of anything else around it would show as a
    /// frame — and its far field is flat `night`, so the fill behind it is never seen through it.
    private var splash: some View {
        GeometryReader { proxy in
            Image("DunebotSplash")
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fill)
                .frame(width: proxy.size.width, height: proxy.size.height)
                .clipped()
                .accessibilityHidden(true)
        }
    }
    #else
    /// The horizontal lockup, whole and never stretched, on the boot surface. Its field is the
    /// brand's `night` — exactly what this view paints behind it — so it needs no plate, no rounded
    /// corners and no card of its own: the artwork's rectangle and the page are the same colour and
    /// the mark floats on the surface.
    private var lockup: some View {
        Image("DunebotLockup")
            .resizable()
            .interpolation(.high)
            .aspectRatio(contentMode: .fit)
            .frame(width: BootScreen.artworkWidth)
            .accessibilityHidden(true)
    }
    #endif
}

#if DEBUG
#Preview("Boot screen · Midnight") {
    BootScreen()
        .preferredColorScheme(.dark)
}

#Preview("Boot screen · light") {
    BootScreen()
        .preferredColorScheme(.light)
}
#endif
