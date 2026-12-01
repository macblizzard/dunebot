import AppKit
import DuneUI
import SwiftUI

/// Settings → Appearance.
///
/// One control: how much of the desktop shows through the window. It is the only appearance
/// preference this app has, and it is stored in `UserDefaults` so a relaunch keeps it. The slider
/// stops at 55 %: below that the transcript is no longer readable over a bright desktop, and a
/// setting that can make the app unusable is not a setting worth shipping.
struct AppearanceSettingsTab: View {
    @AppStorage(WindowAppearance.opacityKey) private var opacity: Double = 1
    /// The faces' own switch. Unset follows the system's Reduce Motion; either way an explicit
    /// answer here wins, because a person who opens this page and flips it means it.
    @AppStorage(BotAvatarMotion.defaultsKey) private var animateFaces = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @AppStorage(ThemeRuntime.defaultsKey) private var themeID: String = ThemeCatalog.defaultID
    /// The bot list's size, dragged here. Stored under the same key the phone uses.
    @AppStorage(BotListMetrics.storageKey) private var listScale = BotListMetrics.defaultScale

    private var percent: Int { Int((opacity * 100).rounded()) }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Theme")
                .font(TypeScale.font(Tokens.textLG, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("Colours for the whole app. The same list is in the ⌘K palette.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            ThemePicker()

            Divider().padding(.vertical, 2)

            Text("Bots")
                .font(TypeScale.font(Tokens.textLG, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Toggle("Animate bot faces", isOn: $animateFaces)
                .toggleStyle(.switch)
                .font(TypeScale.font(TypeScale.md))
                .accessibilityIdentifier("appearanceAnimateFaces")
                .duneFocusQuiet()

            Text(reduceMotion
                 ? "Breathe, blink, squint and turn. macOS's Reduce Motion is **on** — this app's own switch overrides it while it is on."
                 : "Breathe, blink, squint and turn. Faces smaller than 18 pt stay still either way.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            Divider().padding(.vertical, 2)

            Text("Window")
                .font(TypeScale.font(Tokens.textLG, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("How opaque the window is. Lower values let the desktop show through.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 10) {
                Image(systemName: "circle.lefthalf.filled")
                    .foregroundStyle(Tokens.textMuted)
                    .font(.system(size: 11))

                Slider(value: $opacity,
                       in: WindowAppearance.minimumOpacity...1,
                       step: 0.01)
                    .accessibilityIdentifier("appearanceOpacitySlider")
                    .duneFocusQuiet()

                Text("\(percent) %")
                    .font(.system(size: TypeScale.caption, design: .monospaced))
                    .foregroundStyle(Tokens.textSecondary)
                    .monospacedDigit()
                    .frame(width: 44, alignment: .trailing)
            }

            Button("Opaque") {
                opacity = 1
            }
            .disabled(opacity >= 0.999)
            .duneFocusQuiet()

            Divider().padding(.vertical, 2)

            Text("Bot list")
                .font(TypeScale.font(Tokens.textLG, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("How big a row in the bot list is: the face, the name and the line under it move together. The middle is the size the list shipped with.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 10) {
                Image(systemName: "textformat.size")
                    .foregroundStyle(Tokens.textMuted)
                    .font(.system(size: 11))

                Slider(value: $listScale,
                       in: BotListMetrics.minScale...BotListMetrics.maxScale,
                       step: 0.01)
                    .accessibilityIdentifier("appearanceBotListScale")
                    .duneFocusQuiet()

                Text("\(Int((listScale * 100).rounded())) %")
                    .font(.system(size: TypeScale.caption, design: .monospaced))
                    .foregroundStyle(Tokens.textSecondary)
                    .monospacedDigit()
                    .frame(width: 44, alignment: .trailing)
            }

            BotListScalePreview(scale: listScale)

            Button("Default size") {
                listScale = BotListMetrics.defaultScale
            }
            .disabled(abs(listScale - BotListMetrics.defaultScale) < 0.005)
            .duneFocusQuiet()

            Spacer(minLength: 0)
        }
        .padding(Geometry.settingsPaneInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Tokens.canvas)
        // The settings window is its own scene; re-creating its content is what lets it wear the
        // palette the user just chose.
        .id(themeID)
    }
}
