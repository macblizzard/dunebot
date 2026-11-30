import DuneKit
import DuneUI
import SwiftUI

/// "Which host?" — what a phone with more than one saved host opens on.
///
/// Two homes and one list means the app has to ask. Each row is a saved instance: the name, the
/// address, who it signs in as, whether it is signed in at all, and whether that address is a
/// tailnet name, a LAN name or this device's own machine. Tapping a signed-in row connects;
/// tapping a signed-out row opens the connect page with its address filled in rather than failing
/// behind a spinner.
struct HostPickerScreen: View {
    @EnvironmentObject private var app: AppEnvironment

    /// Which row is connecting, so the tap has an answer before the socket does.
    @State private var connecting: String?

    private var rows: [SavedHostRow] { app.savedRows }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Choose a host")
                        .font(TypeScale.font(TypeScale.xl, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                    Text("You have \(rows.count) saved. Pick the one to open; the others keep their credentials and their place.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }

                VStack(spacing: 0) {
                    ForEach(rows) { row in
                        Button {
                            pick(row)
                        } label: {
                            rowView(row)
                        }
                        .buttonStyle(.plain)
                        .duneFocusQuiet()
                        .disabled(connecting != nil)
                        .accessibilityLabel("Open \(row.display), \(row.address), \(row.statusLine)")

                        if row.id != rows.last?.id {
                            Divider().overlay(Tokens.border)
                        }
                    }
                }
                .background(RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous)
                    .fill(Tokens.surface))

                Button {
                    app.connect(to: nil)
                } label: {
                    HStack(spacing: 7) {
                        Image(systemName: "plus")
                            .font(.system(size: 12))
                        Text("Add another host")
                            .font(TypeScale.font(TypeScale.md))
                    }
                    .foregroundStyle(Tokens.accentText)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()

                Text("Each host keeps its own credential, its own conversations and the bot it had open. Signing in to one does not sign out of the others.")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textDim)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 18)
            .padding(.top, 24)
            .padding(.bottom, 30)
        }
        .background(Tokens.canvas.ignoresSafeArea())
    }

    private func rowView(_ row: SavedHostRow) -> some View {
        HStack(spacing: 12) {
            Avatar(row.display, size: .large, presence: row.signedIn ? .idle : .needsYou)

            VStack(alignment: .leading, spacing: 2) {
                Text(row.display)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Text(row.address)
                    .font(.system(size: 12, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(row.statusLine)
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(row.signedIn ? Tokens.textDim : Tokens.danger)
            }

            Spacer(minLength: 6)

            if connecting == row.id {
                ProgressView().controlSize(.small)
            } else {
                Text(row.reach.label)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(Capsule(style: .continuous).fill(Tokens.control))
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .contentShape(Rectangle())
    }

    private func pick(_ row: SavedHostRow) {
        guard connecting == nil else { return }
        guard row.signedIn else {
            // Signed out says so, and this opens the page that fixes it. A tap that did nothing
            // would be the silent failure the row's label exists to prevent.
            app.connect(to: row)
            return
        }
        connecting = row.id
        Task {
            _ = await app.activate(row)
            connecting = nil
        }
    }
}
