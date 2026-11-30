import DuneKit
import SwiftUI

/// The launch screen: the brand's own splash, with the mark's eyes blinking, until the app is usable.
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
/// The brand ships its own launch art (`docs/brand/splash-1290x2796.png`,
/// `docs/brand/lockup-horizontal.png`), so the screen draws *that*: the phone gets the portrait
/// splash edge to edge, the Mac gets the horizontal lockup on its canvas. Both are copied into
/// `Apps/Shared/BrandAssets.xcassets` (`DunebotSplash`, `DunebotLockup`) — the one catalog both apps
/// compile — because `Image(_:)` resolves through the *app's* catalog and a package resource bundle
/// name is not a thing the image loader sees on iOS. A name that does not resolve draws nothing at
/// all, and a splash with no artwork reads as "no splash", which is how this shipped once
/// (`0.1.482`).
///
/// ## The eyes blink, and nothing else moves
///
/// The mark's two ember eyes close and reopen while the launch screen is up (asked for 2026-11-17:
/// "would it be possible to add a eye blink on app boot screen during bootup"). They are the only
/// thing on this screen that moves — the body, the wordmark and the tagline hold still — and the
/// blink means nothing: it is not a load state, not a progress cue, not a status colour. The ember
/// is the status light wherever a bot is drawn, but at launch there is no bot and no state, so an
/// eye that closes says only "alive".
///
/// The blink is two lids, not a fade of the picture. Each eye already has a night socket in the
/// artwork, and the lid is that socket's own colour (`Tokens.bootSurface`) coming down over the
/// drawn ember (`Tokens.ember`) — the eye closes into its socket, which is exactly the construction
/// the brand's own `master-square.svg` uses. Close in 70 ms, open in 80 ms (150 ms end to end — a
/// blink is quicker than a reader can follow), then a 3.2–7.4 s rest, and now and then a second
/// blink a beat later. The irregularity is the point: an evenly spaced blink reads as a metronome.
///
/// There is no per-frame work: one `@State` for how far the lid is down, two short SwiftUI
/// transitions per blink, and a sleeping task in between. Reduce Motion stops the blink entirely —
/// the eyes stay open — because `docs/brand/brand.md` says Reduce Motion stops motion rather than
/// shortening it. Leaving the screen stops it too: the gate fades this view out rather than removing
/// it, so `LaunchGateView` hands down `\.bootScreenIsShowing` and the loop ends with it.
///
/// The eyes blink here and nowhere else. The Mac's first-run pane draws the same lockup
/// (`ConversationPane`) and stays still: that pane is app chrome with a sign-in door on it, not the
/// launch surface.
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

    // MARK: - The blink

    /// How long the lid takes to come down over an eye, and to go back up.
    ///
    /// 70 + 80 ms end to end: a real eyelid closes a little faster than it opens, and 150 ms is
    /// inside the 100–160 ms a blink reads at. Anything slower is a wink; anything much faster is a
    /// flicker at the size these eyes are (5–13 pt on screen).
    public static let lidCloseDuration: Double = 0.07
    public static let lidOpenDuration: Double = 0.08

    /// The rest between blinks: long, and never the same twice.
    ///
    /// A person blinks every 4–7 s with no rhythm to it, and an evenly spaced blink reads as a
    /// metronome rather than a face — so the pause is drawn from this range on every pass.
    public static let blinkInterval: ClosedRange<Double> = 3.2 ... 7.4

    /// The first blink: early enough that a launch which is over in a second still shows it, late
    /// enough that it does not read as the picture arriving broken.
    public static let firstBlinkDelay: Double = 0.6

    /// How often a blink is followed by a second one a beat later, and how long that beat is.
    ///
    /// The double is what makes the rhythm read as a face rather than a schedule; roughly one in five
    /// is what people actually do.
    public static let doubleBlinkChance: Double = 0.22
    public static let doubleBlinkGap: ClosedRange<Double> = 0.22 ... 0.34
    /// The second blink of a double is the quicker one, as it is in life.
    public static let doubleBlinkCloseDuration: Double = 0.06
    public static let doubleBlinkOpenDuration: Double = 0.07

    /// How much bigger than the artwork's ember ellipse the drawn eye is.
    ///
    /// The drawn ember has to *cover* the baked one rather than sit beside it, or the artwork's own
    /// gradient rim shows through as a halo when the lid lifts. 1.08 buries that rim and is still
    /// well inside the night socket the artwork draws around each ember (1.18 × as wide), so the eye
    /// never spills onto the sand.
    public static let eyeInset: CGFloat = 1.08

    /// One eye of the mark: where it sits and how big it is, as fractions of the artwork.
    public struct Eye: Sendable, Equatable {
        /// The ember ellipse's centre, as a fraction of the artwork's width and height.
        public var centre: CGPoint
        /// The ember ellipse's radii, as fractions of the artwork's width and height.
        public var radii: CGSize

        public init(centre: CGPoint, radii: CGSize) {
            self.centre = centre
            self.radii = radii
        }
    }

    /// The two ember ellipses in `lockup-horizontal.png` (1600 × 460).
    ///
    /// Read off the artwork rather than guessed: the lockup's mark is the master's body and eyes at
    /// `translate(20 12) scale(0.42)`, whose ember ellipses sit at 452,586 and 572,586 with radii
    /// 33 × 38 — so 209.84, 258.12 and 260.24, 258.12 with radii 13.86 × 15.96. The PNG's own ember
    /// pixels measure 27 × 32 px centred on 209.4 and 259.9, which is those numbers.
    public static let lockupEyes: [Eye] = [
        Eye(centre: CGPoint(x: 209.84 / 1600, y: 258.12 / 460),
            radii: CGSize(width: 13.86 / 1600, height: 15.96 / 460)),
        Eye(centre: CGPoint(x: 260.24 / 1600, y: 258.12 / 460),
            radii: CGSize(width: 13.86 / 1600, height: 15.96 / 460)),
    ]

    /// The two ember ellipses in `splash-1290x2796.png` (1290 × 2796).
    ///
    /// The same eyes at `translate(363 800) scale(0.55)`: 611.6, 1122.3 and 677.6, 1122.3 with radii
    /// 18.15 × 20.9. The PNG's ember pixels measure 35 × 41 px centred on 611.3 and 677.3.
    public static let splashEyes: [Eye] = [
        Eye(centre: CGPoint(x: 611.6 / 1290, y: 1122.3 / 2796),
            radii: CGSize(width: 18.15 / 1290, height: 20.9 / 2796)),
        Eye(centre: CGPoint(x: 677.6 / 1290, y: 1122.3 / 2796),
            radii: CGSize(width: 18.15 / 1290, height: 20.9 / 2796)),
    ]

    /// The artwork's own pixel size, for the two marks this screen draws.
    public static let splashArtwork = CGSize(width: 1290, height: 2796)
    public static let lockupArtwork = CGSize(width: 1600, height: 460)

    /// What VoiceOver says while the app is not up yet.
    public var label: String
    /// The fill. `nil` is `Tokens.bootSurface`, the brand's night — the colour the launch art's own
    /// field is baked in, so the artwork and the page are one surface with no tile edge. A caller
    /// may override it, but nothing does.
    public var background: Color?

    /// Reduce Motion stops the blink rather than slowing it: the eyes stay open.
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Whether the gate still has this screen on show. `LaunchGateView` fades the splash out rather
    /// than removing it, so this is how the blink learns to stop instead of looping for the life of
    /// the app behind an invisible view.
    @Environment(\.bootScreenIsShowing) private var isShowing
    /// 0 = eyes open, 1 = shut. One value for both eyes: a mark that winks has said something.
    @State private var lid: CGFloat = 0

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
        // Keyed on both, so leaving the screen cancels the loop and turning Reduce Motion on
        // mid-blink cancels it too — neither can leave the eyes shut.
        .task(id: BlinkKey(showing: isShowing, reduceMotion: reduceMotion)) {
            await blink(showing: isShowing, reduceMotion: reduceMotion)
        }
    }

    #if os(iOS)
    /// The portrait splash, filled to the screen and clipped rather than letterboxed: the artwork's
    /// field is the boot surface (`night`), so a band of anything else around it would show as a
    /// frame — and its far field is flat `night`, so the fill behind it is never seen through it.
    ///
    /// The eyes are an overlay in the *screen's* frame while the picture is cropped to fill it, so
    /// `BootEyes` places them with the same fit arithmetic the crop uses (see `artworkRect`).
    private var splash: some View {
        GeometryReader { proxy in
            Image("DunebotSplash")
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fill)
                .frame(width: proxy.size.width, height: proxy.size.height)
                .clipped()
                .overlay {
                    BootEyes(eyes: BootScreen.splashEyes,
                             artwork: BootScreen.splashArtwork,
                             mode: .fill,
                             lid: lid)
                }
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
            .overlay {
                BootEyes(eyes: BootScreen.lockupEyes,
                         artwork: BootScreen.lockupArtwork,
                         mode: .fit,
                         lid: lid)
            }
            .accessibilityHidden(true)
    }
    #endif

    /// Where the artwork lands inside `box` when it is scaled to fill or fit it, centred.
    ///
    /// The eyes are placed by the same arithmetic the picture is: a fraction of the artwork is a
    /// fraction of this rect, at any window size and any window shape. On the phone that matters —
    /// the splash is cropped to fill the screen, so its eyes are not at a fixed point on it.
    public static func artworkRect(_ artwork: CGSize,
                                   in box: CGSize,
                                   mode: ContentMode) -> CGRect {
        guard artwork.width > 0, artwork.height > 0, box.width > 0, box.height > 0 else {
            return .zero
        }
        // No `==` on `ContentMode`: pattern matching says which way the picture is scaled without
        // asking the SwiftUI enum to be `Equatable`.
        let scale: CGFloat = {
            if case .fill = mode {
                return max(box.width / artwork.width, box.height / artwork.height)
            }
            return min(box.width / artwork.width, box.height / artwork.height)
        }()
        let size = CGSize(width: artwork.width * scale, height: artwork.height * scale)
        return CGRect(x: (box.width - size.width) / 2,
                      y: (box.height - size.height) / 2,
                      width: size.width,
                      height: size.height)
    }

    // MARK: - The blink loop

    /// What the blink is keyed on. A struct rather than a tuple because `.task(id:)` needs one
    /// `Equatable` value, and those two booleans are exactly the things that should stop it.
    private struct BlinkKey: Equatable {
        var showing: Bool
        var reduceMotion: Bool
    }

    /// Blink now and then, for as long as the launch screen is showing.
    ///
    /// Cancelled with the view or with the key: `Task.sleep` is the only thing this owns, so a
    /// launch that ends in half a second — or a gate that fades the splash away — leaves nothing
    /// running. Reduce Motion turns it off rather than shortening it.
    private func blink(showing: Bool, reduceMotion: Bool) async {
        guard showing, !reduceMotion else {
            lid = 0
            return
        }
        try? await Task.sleep(for: .seconds(BootScreen.firstBlinkDelay))
        while !Task.isCancelled {
            await closeAndOpen(BootScreen.lidCloseDuration, BootScreen.lidOpenDuration)
            guard !Task.isCancelled else { return }

            if Double.random(in: 0 ... 1) < BootScreen.doubleBlinkChance {
                try? await Task.sleep(for: .seconds(Double.random(in: BootScreen.doubleBlinkGap)))
                guard !Task.isCancelled else { return }
                await closeAndOpen(BootScreen.doubleBlinkCloseDuration,
                                   BootScreen.doubleBlinkOpenDuration)
                guard !Task.isCancelled else { return }
            }

            try? await Task.sleep(for: .seconds(Double.random(in: BootScreen.blinkInterval)))
        }
    }

    /// One blink: the lid down, then up. The two `withAnimation`s are the whole animation.
    private func closeAndOpen(_ close: Double, _ open: Double) async {
        withAnimation(.easeIn(duration: close)) { lid = 1 }
        try? await Task.sleep(for: .seconds(close))
        guard !Task.isCancelled else { return }
        withAnimation(.easeOut(duration: open)) { lid = 0 }
        try? await Task.sleep(for: .seconds(open))
    }
}

/// The mark's eyes, drawn over the artwork at the places the artwork has them.
///
/// Two ellipses per eye: the ember (`Tokens.ember`, the brand's own value), and the lid — the eye's
/// own night socket (`Tokens.bootSurface`) masked down from the top by however far the blink has
/// got. At rest the mask is nothing and the eye is open; at full closure the ember is covered and
/// what is left is the socket the artwork already draws around it. Nothing else on the mark moves,
/// and nothing here fades: an eye that dims would read as a state, and the eyes are the status
/// light.
struct BootEyes: View {

    let eyes: [BootScreen.Eye]
    let artwork: CGSize
    let mode: ContentMode
    /// 0 = eyes open, 1 = shut.
    let lid: CGFloat

    var body: some View {
        GeometryReader { proxy in
            let rect = BootScreen.artworkRect(artwork, in: proxy.size, mode: mode)
            ZStack(alignment: .topLeading) {
                ForEach(eyes.indices, id: \.self) { index in
                    eyeView(eyes[index], in: rect)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    /// One eye: the ember, and its lid.
    private func eyeView(_ eye: BootScreen.Eye, in rect: CGRect) -> some View {
        let size = CGSize(width: 2 * eye.radii.width * BootScreen.eyeInset * rect.width,
                          height: 2 * eye.radii.height * BootScreen.eyeInset * rect.height)
        let centre = CGPoint(x: rect.minX + eye.centre.x * rect.width,
                             y: rect.minY + eye.centre.y * rect.height)
        // The lid overshoots the ellipse's own box slightly at full closure, so no antialiased ember
        // survives at the bottom edge; it is clipped to the ellipse, so nothing is ever painted on
        // the sand around the socket.
        let covered = size.height * min(1, lid * BootScreen.eyeInset)

        return ZStack {
            Ellipse()
                .fill(Tokens.ember)
                .frame(width: size.width, height: size.height)
            Ellipse()
                .fill(Tokens.bootSurface)
                .frame(width: size.width, height: size.height)
                .mask(alignment: .top) {
                    Rectangle().frame(height: covered)
                }
        }
        .frame(width: size.width, height: size.height)
        .position(x: centre.x, y: centre.y)
    }
}

/// Whether the launch surface is on screen.
///
/// `LaunchGateView` keeps the launch screen mounted after the gate opens — it fades it out rather
/// than removing it, because a view that is removed cannot cross-fade. The blink has to be told when
/// to stop, so the gate hands this down and `BootScreen` keys its task on it. Defaults to `true`, so
/// a preview, a test host or a bare `BootScreen()` blinks as the real one does.
public struct BootScreenShowingKey: EnvironmentKey {
    public static let defaultValue = true
}

public extension EnvironmentValues {
    var bootScreenIsShowing: Bool {
        get { self[BootScreenShowingKey.self] }
        set { self[BootScreenShowingKey.self] = newValue }
    }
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
