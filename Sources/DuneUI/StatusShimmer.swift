import SwiftUI

/// The live shimmer on HQ's running status text, ported for SwiftUI: a band `4ch + 80` wide
/// leaning 15°, crossing the text at 200 pt/s, then resting for the remainder of its 2 s lap.
///
/// Dark mode lights the text up (a band of primary-colour glow drawn over the glyphs); light
/// mode dims it to a fifth inside the band. The band's edges follow the seventeen-stop sine
/// falloff from the reference (`0, .04, .17, .33, .5, .67, .83, .96, 1` and back), and every
/// shimmer reads the same clock, so two lines on screen sweep in step. Off under Reduce Motion.
///
/// Only the overlay is animated (a 30 Hz timeline redrawing one gradient): the base text and its
/// layout are untouched, so a status row that changes words still reels exactly as before.
public struct StatusShimmerText: View {
    public let text: String
    public let fontSize: CGFloat
    public let color: Color
    /// True while the bot is working (thinking, running a call, reading): the sweep runs only
    /// then — a waiting, finished or failed state holds still.
    public let active: Bool

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// The reference's timing: 200 pt/s, a 200 pt track, a 100 ms rest inside a 2 s lap.
    public static let speed: CGFloat = 200
    public static let track: CGFloat = 200
    public static let rest: Double = 0.1
    public static let period: Double = 2
    /// The band's lean from vertical.
    public static let leanDegrees: Double = 15
    public static var lean: CGFloat { CGFloat(tan(leanDegrees * .pi / 180)) }
    /// The band's stops as a share of its width from the centre, and the band's alpha there.
    public static let stops: [CGFloat] = [-0.5, -0.44, -0.37, -0.31, -0.25, -0.19, -0.12, -0.06, 0,
                                           0.06, 0.12, 0.19, 0.25, 0.31, 0.37, 0.44, 0.5]
    public static let alphas: [CGFloat] = [0, 0.04, 0.17, 0.33, 0.5, 0.67, 0.83, 0.96, 1,
                                           0.96, 0.83, 0.67, 0.5, 0.33, 0.17, 0.04, 0]

    public init(text: String, fontSize: CGFloat, color: Color, active: Bool) {
        self.text = text
        self.fontSize = fontSize
        self.color = color
        self.active = active
    }

    /// `4ch + 80`: four widths of the text's "0" (about 0.6 em in the system face) plus 80 pt.
    public static func bandWidth(fontSize: CGFloat) -> CGFloat {
        4 * (fontSize * 0.6) + 80
    }

    /// One pass: the reference's `(track + spread + track·tan 15°) / speed`, capped at the lap
    /// minus the rest.
    public static func passDuration(fontSize: CGFloat) -> Double {
        let spread = Double(bandWidth(fontSize: fontSize))
        return min((Double(track) + spread + Double(track) * Double(lean)) / Double(speed),
                   period - rest)
    }

    public var body: some View {
        let base = Text(text)
            .font(TypeScale.font(fontSize))
            .foregroundStyle(color)
            .lineLimit(1)
        if !active || reduceMotion {
            base
        } else {
            base.overlay {
                TimelineView(.animation(minimumInterval: 1.0 / 30)) { context in
                    let phase = context.date.timeIntervalSinceReferenceDate
                        .truncatingRemainder(dividingBy: Self.period)
                    let progress = min(max(CGFloat(phase / Self.passDuration(fontSize: fontSize)), 0), 1)
                    GeometryReader { geo in
                        let band = Self.bandWidth(fontSize: fontSize)
                        let slack = geo.size.height / 2 * Self.lean + 1
                        let start = -band - 2 * slack
                        let end = geo.size.width + band + 2 * slack
                        let glow = colorScheme == .dark ? Tokens.textPrimary : Tokens.canvas
                        let dim: CGFloat = colorScheme == .dark ? 1 : 0.8
                        let gradient = LinearGradient(
                            stops: zip(Self.stops, Self.alphas).map { pair in
                                Gradient.Stop(color: glow.opacity(pair.1 * dim),
                                              location: pair.0 + 0.5)
                            },
                            startPoint: .leading, endPoint: .trailing)
                        Text(text)
                            .font(TypeScale.font(fontSize))
                            .foregroundStyle(glow)
                            .lineLimit(1)
                            .mask {
                                Rectangle()
                                    .fill(gradient)
                                    .frame(width: band, height: geo.size.height + 2 * slack)
                                    .rotationEffect(.degrees(Self.leanDegrees))
                                    .position(x: start + (end - start) * progress,
                                              y: geo.size.height / 2)
                            }
                    }
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
        }
    }
}
