import SwiftUI

/// The one glass recipe these apps use.
///
/// The OS material is the right instinct — it refracts what passes underneath instead of covering
/// it — but on these screens the backdrop is a near-black canvas, and a lens over black is black.
/// That is why a `glassEffect` capsule kept arriving as a flat charcoal box: there was nothing
/// bright under it to bend, so all that reached the eye was the material's own tint.
///
/// Accessibility settings win over the glass: with Reduce Transparency or Increase Contrast on,
/// the surface becomes an opaque token fill with a strong border so text and controls remain
/// readable over any content scrolling behind them.
public extension View {
    /// Real Liquid Glass where the OS has it.
    ///
    /// `interactive` marks a shape a finger lands on, so the glass answers the touch.
    /// `tint` gives the glass a colour cast (a bot's swatch on a pill, the accent on a primary
    /// control) while keeping the platform's refraction and specular edge.
    func duneGlass<S: Shape>(_ shape: S, interactive: Bool = false, tint: Color? = nil) -> some View {
        DuneGlassSurface(shape: shape, interactive: interactive, tint: tint) { self }
    }

    /// The system's soft Liquid Glass scroll-edge effect where the OS has it (iOS 26 / macOS 26):
    /// content passing under floating chrome blurs and fades toward the edge — the treatment a
    /// Liquid Glass bar gets. Below 26 this is a no-op, so nothing paints that was not asked for.
    ///
    /// Pair it with extending the scroll view under the top safe area (see `ConversationScreen`):
    /// the effect only reads when something scrolls beneath the edge.
    @ViewBuilder
    func duneScrollEdge(_ edges: Edge.Set = .top) -> some View {
        if #available(iOS 26.0, macOS 26.0, *) {
            self.scrollEdgeEffectStyle(.soft, for: edges)
        } else {
            self
        }
    }
}

struct DuneGlassSurface<S: Shape, Content: View>: View {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    let shape: S
    let interactive: Bool
    let tint: Color?
    let content: Content

    init(shape: S, interactive: Bool, tint: Color?, @ViewBuilder content: () -> Content) {
        self.shape = shape
        self.interactive = interactive
        self.tint = tint
        self.content = content()
    }

    @ViewBuilder
    var body: some View {
        if reduceTransparency || contrast == .increased {
            content
                .background(shape.fill(Tokens.surfaceRaised))
                .overlay {
                    if let tint { shape.fill(tint.opacity(0.22)) }
                }
                .overlay(shape.stroke(Tokens.borderStrong, lineWidth: 1))
                .clipShape(shape)
        } else {
            if #available(iOS 26.0, macOS 26.0, *) {
                if let tint {
                    if interactive {
                        content.glassEffect(.regular.tint(tint).interactive(), in: shape)
                    } else {
                        content.glassEffect(.regular.tint(tint), in: shape)
                    }
                } else {
                    content.glassEffect(interactive ? .regular.interactive() : .regular, in: shape)
                }
            } else {
                content
                    .background(shape.fill(.ultraThinMaterial))
                    .overlay {
                        if let tint { shape.fill(tint.opacity(0.28)) }
                    }
                    .clipShape(shape)
            }
        }
    }
}
