import SwiftUI

/// A colour scheme the app can wear.
///
/// Every colour in the app comes from `Tokens`, and `Tokens` reads whatever palette is active here.
/// That is deliberate: there is one place a theme is defined, one place it is chosen, and no view
/// ever hardcodes a shade — so a new theme is a value in `ThemeCatalog`, not a pass over the UI.
///
/// The palettes are the well-known editor themes people already read code in (Gruvbox, Tokyo Night,
/// Catppuccin, Dracula, Nord) mapped onto this app's own roles. Roles that a theme does not name
/// outright are derived from the ones it does — a hover state is its surface nudged toward the
/// foreground, a muted text is its text pulled back toward the background — which is why each entry
/// below is a dozen numbers rather than three dozen.
public struct ThemePalette: Identifiable, Equatable {
    public let id: String
    public let name: String

    /// Whether this palette is ink on paper rather than light on ink.
    ///
    /// One flag, because several things follow from it and no view should have to re-derive them:
    /// the window's `preferredColorScheme` follows it, a border is a darkening of the canvas rather
    /// than a white veil over it, and a placeholder steps *toward* the canvas instead of toward the
    /// text. Deriving those from a canvas luminance instead would work here and fail on a mid-grey
    /// palette, where neither direction is right.
    public let isLight: Bool

    // MARK: Surfaces
    public let canvas: Color
    public let frame: Color
    public let sidebar: Color
    public let surface: Color
    public let surfaceRaised: Color
    public let control: Color
    public let controlHover: Color
    public let controlActive: Color
    public let sheet: Color
    public let sheetInset: Color
    public let grouped: Color

    // MARK: Text
    public let textPrimary: Color
    public let textSecondary: Color
    public let textMuted: Color
    public let textDim: Color
    /// AA-safe colour for small semantic labels on canvas and raised surfaces.
    public let textTertiary: Color
    public let textPlaceholder: Color
    public let textGroupedSecondary: Color

    // MARK: Accent and status
    public let accent: Color
    public let accentHover: Color
    public let accentText: Color
    public let success: Color
    public let warning: Color
    public let danger: Color

    // MARK: Borders
    public let border: Color
    public let borderStrong: Color
    public let borderGrouped: Color

    /// The swatch a picker draws: the theme's canvas, its surface and its accent, in one shape.
    public var swatch: [Color] { [canvas, surfaceRaised, accent] }
}

/// The themes that ship.
public enum ThemeCatalog {
    /// The app's own palette, and the one a fresh install gets.
    ///
    /// Midnight is the house look: ink on near-black, one blue for unread and working, one green
    /// for success. Graphite — the palette this app shipped before it — stays in the catalogue, so a
    /// restyle that does not land is one pick away from the old face.
    public static let defaultID = "midnight"

    public static let all: [ThemePalette] = [
        midnight,
        graphite,
        parchment,
        gruvbox,
        tokyoNight,
        catppuccin,
        dracula,
        nord,
    ]

    /// An id this build does not publish resolves to the default. The catalogue is the single
    /// source of truth: a name that is no longer in it — including one from an older build — is
    /// not carried forward as a lookup table, so nothing outside these palettes has to be named
    /// in the source to keep an install working.
    public static func theme(id: String) -> ThemePalette {
        all.first { $0.id == id } ?? midnight
    }

    // MARK: - Palettes

    /// The shell's own palette, taken from the reference dark token table this design follows:
    /// canvas `#0A0A0A`, muted `#232323`, ink `#F5F5F5`, unread/working `#4D9BFF`, success
    /// `#00BA69`, warning `#E28600`, destructive `#FF6463`.
    ///
    /// Text tones are the palette's alphas flattened onto this canvas, because a SwiftUI `Color` in
    /// a token table has to be one value: `mutedForeground #F5F5F5A8` → `#A5A5A5`,
    /// `faintForeground #F5F5F58A` → `#898989`, both composited over `#0A0A0A`.
    public static let midnight = ThemePalette.make(
        id: "midnight", name: "Midnight",
        canvas: 0x0A0A0A, frame: 0x0A0A0A, surface: 0x232323, surfaceHigh: 0x2B2B2B,
        sheet: 0x161616,
        text: 0xF5F5F5, textMuted: 0xA5A5A5, textDim: 0x898989, textTertiary: 0xA0A0A0,
        accent: 0x4D9BFF, accentText: 0x4D9BFF,
        success: 0x00BA69, warning: 0xE28600, danger: 0xFF6463,
        borderAlpha: 0.10)

    /// The palette this app shipped before Midnight, kept for the way back.
    public static let graphite = ThemePalette.make(
        id: "graphite", name: "Graphite",
        canvas: 0x1A1A1A, frame: 0x0D0D0D, surface: 0x212121, surfaceHigh: 0x242424,
        sheet: 0x141414,
        text: 0xFFFFFF, textMuted: 0x979797, textDim: 0x6A6A6A, textTertiary: 0xA0A0A0,
        accent: 0x007CF7, accentText: 0x42A0FF,
        success: 0x31CF76, warning: 0xFF9412, danger: 0xFD2F3B,
        borderAlpha: 0.045)

    /// The light theme, taken from this project's own website: cream paper, warm ink, one clay accent.
    ///
    /// The palette is the site's token table — `--paper #faf9f5`, `--ink #141413`, `--clay #d97757`,
    /// hairline `--line #e3dacc` — with three departures, each measured rather than chosen by eye:
    ///
    /// * **The accent is `#CC6543`, not the site's `#D97757`.** The site's clay reaches 2.96:1 against
    ///   its own paper, a hair under the 3:1 a control edge needs to be seen; this one reaches 3.62:1
    ///   and still reads as the same colour at a glance.
    /// * **The status colours are the site's warm hues pushed darker.** On cream they have to work as
    ///   *text* — the site only ever drew them as borders — so success `#4E7040`, warning `#8E621A`
    ///   and danger `#B3392B` all clear 4.5:1 on both canvas and sheet.
    /// * **Borders are the site's hairlines, not the white overlay the dark palettes use.** White on
    ///   cream is invisible; these are passed in as hex for exactly that reason.
    ///
    /// Button labels here are ink on clay, 5.9:1. White on this clay is 3.1:1 — the one place a light
    /// theme cannot copy a dark one, and the reason `textPrimary` rather than a fixed white is the
    /// primary button's foreground.
    public static let parchment = ThemePalette.make(
        id: "parchment", name: "Parchment",
        canvas: 0xFAF9F5, frame: 0xF5F4ED, surface: 0xF0EEE6, surfaceHigh: 0xFFFDF8,
        sheet: 0xFFFFFF,
        text: 0x141413, textMuted: 0x3D3D3A, textDim: 0x6C6A64, textTertiary: 0x6C6A64,
        accent: 0xCC6543, accentText: 0xA84E30,
        success: 0x4E7040, warning: 0x8E621A, danger: 0xB3392B,
        borderAlpha: 0.10,
        isLight: true,
        border: 0xE3DACC, borderStrong: 0xD6CBB8,
        accentHover: 0xD87554, insetMix: 0.05)

    public static let gruvbox = ThemePalette.make(
        id: "gruvbox", name: "Gruvbox",
        canvas: 0x282828, frame: 0x1D2021, surface: 0x32302F, surfaceHigh: 0x3C3836,
        sheet: 0x1D2021,
        text: 0xEBDBB2, textMuted: 0xA89984, textDim: 0x928374, textTertiary: 0xB6A78F,
        accent: 0xD65D0E, accentText: 0xFE8019,
        success: 0xB8BB26, warning: 0xD79921, danger: 0xFB4934,
        borderAlpha: 0.07)

    public static let tokyoNight = ThemePalette.make(
        id: "tokyo-night", name: "Tokyo Night",
        canvas: 0x1A1B26, frame: 0x16161E, surface: 0x1F2335, surfaceHigh: 0x292E42,
        sheet: 0x16161E,
        text: 0xC0CAF5, textMuted: 0x7A88C0, textDim: 0x565F89, textTertiary: 0xA3AFD9,
        accent: 0x7AA2F7, accentText: 0x7DCFFF,
        success: 0x9ECE6A, warning: 0xE0AF68, danger: 0xF7768E,
        borderAlpha: 0.06)

    public static let catppuccin = ThemePalette.make(
        id: "catppuccin", name: "Catppuccin",
        canvas: 0x1E1E2E, frame: 0x181825, surface: 0x313244, surfaceHigh: 0x45475A,
        sheet: 0x181825,
        text: 0xCDD6F4, textMuted: 0xA6ADC8, textDim: 0x7F849C, textTertiary: 0xB8BED5,
        accent: 0x89B4FA, accentText: 0xB4BEFE,
        success: 0xA6E3A1, warning: 0xF9E2AF, danger: 0xF38BA8,
        borderAlpha: 0.07)

    public static let dracula = ThemePalette.make(
        id: "dracula", name: "Dracula",
        canvas: 0x282A36, frame: 0x21222C, surface: 0x30323F, surfaceHigh: 0x44475A,
        sheet: 0x21222C,
        text: 0xF8F8F2, textMuted: 0xB0B4CC, textDim: 0x6272A4, textTertiary: 0xB9BDD1,
        accent: 0xBD93F9, accentText: 0xFF79C6,
        success: 0x50FA7B, warning: 0xFFB86C, danger: 0xFF5555,
        borderAlpha: 0.07)

    public static let nord = ThemePalette.make(
        id: "nord", name: "Nord",
        canvas: 0x2E3440, frame: 0x272C36, surface: 0x3B4252, surfaceHigh: 0x434C5E,
        sheet: 0x272C36,
        text: 0xECEFF4, textMuted: 0xAAB3C4, textDim: 0x7B8598, textTertiary: 0xB7C0D0,
        accent: 0x88C0D0, accentText: 0x8FBCBB,
        success: 0xA3BE8C, warning: 0xEBCB8B, danger: 0xBF616A,
        borderAlpha: 0.07)
}

// MARK: - The active theme

/// Which palette `Tokens` should read.
///
/// `nonisolated(unsafe)`: these colours are read from view bodies (main thread) and from a handful of
/// static helpers. The only write is the user's choice, and every root re-creates its view tree on
/// that change, so there is no moment where half the app wears one palette and half the other.
public enum ThemeRuntime {
    public nonisolated(unsafe) static var active: ThemePalette = ThemeCatalog.theme(id: ThemeCatalog.defaultID)

    /// The `UserDefaults` key a root watches. It lives here so the picker and the two roots cannot
    /// disagree about where the choice is written.
    public static let defaultsKey = "dunebot.theme"

    /// Read the stored choice and make it the active palette. Called by each root before it draws.
    ///
    /// One migration rides along: an install that never chose a theme is wearing the old default by
    /// accident, not by preference, so it moves to the new house palette once. A stored choice of
    /// any *other* theme is left exactly as the user left it.
    @discardableResult
    public static func restoreFromDefaults() -> String {
        let stored = UserDefaults.standard.string(forKey: defaultsKey)
        let migratedKey = "dunebot.theme.migrated.midnight"
        if UserDefaults.standard.bool(forKey: migratedKey) == false {
            UserDefaults.standard.set(true, forKey: migratedKey)
            if stored == nil || stored == "graphite" {
                UserDefaults.standard.set(ThemeCatalog.defaultID, forKey: defaultsKey)
                active = ThemeCatalog.theme(id: ThemeCatalog.defaultID)
                return ThemeCatalog.defaultID
            }
        }
        let id = stored ?? ThemeCatalog.defaultID
        let palette = ThemeCatalog.theme(id: id)
        // Whatever is stored, what the app is actually wearing is written back: a value this build
        // does not publish is replaced by the palette it resolved to, once, instead of being
        // re-resolved on every launch.
        if palette.id != id { UserDefaults.standard.set(palette.id, forKey: defaultsKey) }
        active = palette
        return palette.id
    }

    public static func apply(id: String) {
        active = ThemeCatalog.theme(id: id)
        UserDefaults.standard.set(id, forKey: defaultsKey)
    }

    /// The next theme in the catalogue — what the palette's "change theme" verb uses.
    public static func next(after id: String) -> ThemePalette {
        let all = ThemeCatalog.all
        guard let index = all.firstIndex(where: { $0.id == id }) else { return all[0] }
        return all[(index + 1) % all.count]
    }
}

// MARK: - Building a palette from a dozen numbers

private extension ThemePalette {
    /// Blend two hex colours, `t` being how far to `b`.
    static func mix(_ a: UInt32, _ b: UInt32, _ t: Double) -> UInt32 {
        let t = min(max(t, 0), 1)
        func channel(_ shift: UInt32) -> UInt32 {
            let av = Double((a >> shift) & 0xFF)
            let bv = Double((b >> shift) & 0xFF)
            return UInt32((av + (bv - av) * t).rounded()) << shift
        }
        return channel(16) | channel(8) | channel(0)
    }

    static func make(id: String,
                     name: String,
                     canvas: UInt32,
                     frame: UInt32,
                     surface: UInt32,
                     surfaceHigh: UInt32,
                     sheet: UInt32,
                     text: UInt32,
                     textMuted: UInt32,
                     textDim: UInt32,
                     textTertiary: UInt32,
                     accent: UInt32,
                     accentText: UInt32,
                     success: UInt32,
                     warning: UInt32,
                     danger: UInt32,
                     borderAlpha: Double,
                     isLight: Bool = false,
                     border: UInt32? = nil,
                     borderStrong: UInt32? = nil,
                     accentHover: UInt32? = nil,
                     insetMix: Double = 0.35) -> ThemePalette {
        // A hovered control is the surface nudged toward the text; a dimmer sheet is the sheet
        // pulled toward black. Deriving these keeps each theme a dozen real decisions.
        let active = mix(surfaceHigh, text, 0.06)

        // A dark palette draws its hairline as a white veil, because there is nothing lighter than
        // its own text to mix from. A light palette cannot: white over cream is invisible, so a light
        // palette passes its line colours outright and those are used unchanged.
        let hairline = border.map { Color(hex: $0) } ?? Color.white.opacity(borderAlpha * 0.75)
        let hairlineStrong = borderStrong.map { Color(hex: $0) } ?? Color.white.opacity(borderAlpha)

        return ThemePalette(
            id: id, name: name,
            isLight: isLight,
            canvas: Color(hex: canvas),
            frame: Color(hex: frame),
            sidebar: Color(hex: canvas),
            surface: Color(hex: surface),
            surfaceRaised: Color(hex: surfaceHigh),
            control: Color(hex: surface),
            controlHover: Color(hex: surfaceHigh),
            controlActive: Color(hex: active),
            sheet: Color(hex: sheet),
            sheetInset: Color(hex: mix(sheet, 0x000000, insetMix)),
            grouped: Color(hex: surface),
            textPrimary: Color(hex: text),
            textSecondary: Color(hex: mix(text, canvas, 0.22)),
            textMuted: Color(hex: textMuted),
            textDim: Color(hex: textDim),
            textTertiary: Color(hex: textTertiary),
            // A placeholder is muted text one step toward whatever the canvas is, so it reads as less
            // than muted in either direction: toward the text on dark, toward the canvas on light.
            textPlaceholder: Color(hex: isLight ? mix(textMuted, canvas, 0.35) : mix(textMuted, text, 0.35)),
            textGroupedSecondary: Color(hex: textMuted),
            accent: Color(hex: accent),
            // A hovered fill goes brighter than the accent on a dark canvas and would go invisible on
            // a light one, so a light palette names its own hover colour.
            accentHover: accentHover.map { Color(hex: $0) } ?? Color(hex: accentText),
            accentText: Color(hex: accentText),
            success: Color(hex: success),
            warning: Color(hex: warning),
            danger: Color(hex: danger),
            border: hairline,
            borderStrong: hairlineStrong,
            borderGrouped: Color(hex: mix(surface, text, 0.18)))
    }
}
