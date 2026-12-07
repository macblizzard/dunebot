import SwiftUI

#if os(iOS) && canImport(ActivityKit) && canImport(WidgetKit)

/// The classic face — one of the eight shipped bodies with the two bar eyes — drawn on the card.
///
/// **Why this exists.** The card carried only a *drawn* avatar (`BotAvatarDocument`), and the host's
/// `bot_icons` document may hold no drawn avatars at all: every bot then wears the stored
/// `#RRGGBB::shape_N` face that the roster, the header and the pet draw. The card had nothing for that
/// family, so the owner's Lock Screen showed a checkmark for a bot whose face was visible in the app.
/// This is that family, in the widget's own process.
///
/// **One artwork, two processes.** The body is `BotAvatarShape`'s path data and the eyes are
/// `BotAvatarGeometry`'s bars, both compiled into this target from `Sources/DuneUI` (see
/// `project.yml`) — the same files `BotAvatarView` and `BotAvatarStill` draw from. Nothing here pens
/// a path, decides an eye position or knows a body: those numbers live in one place.
///
/// **The resolution has already happened.** The app runs `BotAvatarIdentity.resolve` (whose identity
/// hash picks the body for a colour-only face) and hands the card the resolved `#RRGGBB` and body
/// index, so the widget cannot pick a different body than the app does for the same bot.
///
/// **Still, on purpose.** The drawn face on the card animates because the renderer is a pose
/// function; the classic face's motion is `BotAvatarMotion`'s authored tracks, which need the app's
/// geometry and activity vocabulary to sample. A still face is the honest first step — it is the same
/// body, colour and eyes as the roster's, at rest, which is what `BotAvatarStill` already is.
struct DuneTurnClassicFace: View {
    /// `#RRGGBB`, resolved by the app.
    let colorHex: String
    /// The resolved body, an index into `BotAvatarShape.shipped`.
    let shapeIndex: Int
    let size: CGFloat

    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let body = BotAvatarColorDef(id: "card", name: "Card", hex: colorHex)
        let geometry = BotAvatarGeometry.shipped
        let scale = CGFloat(geometry.scale(forSide: Double(size)))

        ZStack {
            BotAvatarShape.shipped(index: shapeIndex)
                .path(inSide: size)
                .fill(body.color)
            eyes(geometry: geometry, scale: scale)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private func eyes(geometry: BotAvatarGeometry, scale: CGFloat) -> some View {
        ZStack(alignment: .topLeading) {
            ForEach(geometry.eyes.bars) { bar in
                RoundedRectangle(cornerRadius: CGFloat(bar.cornerRadius) * scale, style: .continuous)
                    .fill(ink)
                    .frame(width: CGFloat(bar.width) * scale, height: CGFloat(bar.height) * scale)
                    .offset(x: CGFloat(bar.x - geometry.viewBox.minX) * scale,
                            y: CGFloat(bar.y - geometry.viewBox.minY) * scale)
            }
        }
        .frame(width: size, height: size, alignment: .topLeading)
    }

    /// `BotAvatarStill`'s rule with the card's own page: the default cut-out is the surface behind
    /// the face, and the two extreme bodies take a fixed ink instead. The card is the system's glass,
    /// which follows the appearance rather than a `Tokens` value this process does not link.
    private var ink: Color {
        switch BotAvatarPalette.eyeTone(forBody: colorHex) {
        case .page:
            return colorScheme == .dark ? Color(white: 0.02) : .white
        case .dark:
            return Color(red: 0.04, green: 0.04, blue: 0.05)
        case .light:
            return .white
        }
    }
}

#endif
