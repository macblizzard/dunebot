import SwiftUI
import UIKit
import DuneAppKit
import DuneUI

/// The row that says "a newer build exists" without being asked, and keeps saying it.
///
/// ## Why this exists beside the card
///
/// `UpdatePrompt` is a sheet: it appears once, and a "Not now", a Cancel or a swipe takes it away.
/// That is right for a *card* — it must never gate the app — and wrong for a *notification*, because
/// the update is still there afterwards and the only thing that would mention it again is the next
/// launch, which is exactly what the report described: "nothing works, I am never told".
///
/// So the two are separate facts. The card is `isPromptVisible` and is suppressed by a recorded
/// skip. This banner is `available`, and nothing a person can press hides it except installing.
///
/// ## Why it survives a relaunch
///
/// Nothing about it is stored. It is drawn from `UpdateChecker.available`, which is recomputed on
/// every launch (and every foreground, and every six hours) from the public feed and the build in
/// the bundle — so the launch check re-derives it. A stored flag would be the fragile version: one
/// write away from a banner that never comes back, and one version away from a banner that comes
/// back after the update was installed.
///
/// ## Why the press opens a URL
///
/// iOS cannot replace its own bundle, so the most a sideloaded app can do is hand the IPA's URL to
/// the system — `UIApplication.open` puts it in Safari, which offers it to AltStore/SideStore. The
/// URL is the publisher's, untouched by this app (the same rule the card follows).
struct UpdateBanner: View {
    @ObservedObject var updates: UpdateChecker

    var body: some View {
        if let update = updates.available {
            Button {
                Haptics.selection()
                // Straight to the feed's own artifact. No rewriting, no scheme guessing: the
                // system decides who can take an IPA.
                UIApplication.shared.open(update.url)
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "arrow.down.circle.fill")
                        .font(.system(size: 17, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)

                    VStack(alignment: .leading, spacing: 1) {
                        Text("\(update.version) is available")
                            .font(TypeScale.font(TypeScale.md, weight: .semibold))
                            .foregroundStyle(Tokens.textPrimary)
                            .lineLimit(1)
                        Text("Tap to download · you're on \(updates.currentVersion)")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textMuted)
                            .lineLimit(1)
                    }

                    Spacer(minLength: 8)

                    Text("Get")
                        .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 5)
                        .background(
                            Capsule().fill(Tokens.accent.opacity(0.16))
                        )
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                        .fill(Tokens.surface)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                        .strokeBorder(Tokens.border, lineWidth: 1)
                )
                .padding(.horizontal, 16)
                .padding(.bottom, 6)
            }
            .buttonStyle(.plain)
            .duneFocusQuiet()
            .accessibilityIdentifier("updateBanner")
            .accessibilityLabel("Update to \(update.version) available. Tap to download.")
            // It is information first and a control second: a banner that steals the first tap of a
            // list is worse than no banner, so it is a row *above* the list rather than over it.
            .transition(.move(edge: .top).combined(with: .opacity))
        }
    }
}
