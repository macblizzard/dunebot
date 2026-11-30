import DuneKit
import DuneUI
import SwiftUI

/// "Which host?" — the screen a launch with more than one saved host shows first.
///
/// Two homes and one window means the app has to ask. Opening whichever host happens to sort first
/// is how an owner concludes the second one is gone: this list says otherwise, with each host's
/// address, who it signs in as, whether it is signed in at all, and whether that address is a
/// tailnet name, a LAN name or this machine.
///
/// Tapping a row with a credential connects to it. Tapping a signed-out row does **not** pretend:
/// it opens the connect step filled in with that host's address and account, which is the one thing
/// that row needs.
struct HostPickerView: View {
    @ObservedObject var store: WorkspaceStore
    /// Which row is connecting, so a tap has an answer before the socket does.
    @State private var connecting: String?

    private var rows: [SavedHostRow] { store.hostRows }

    var body: some View {
        ZStack {
            Tokens.canvas.ignoresSafeArea()

            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    header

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
                                Hairline(color: Tokens.borderGrouped)
                            }
                        }
                    }
                    .groupedSurface()
                    .padding(.top, 16)

                    // The fifth thing a person needs at this screen: a host that is not in the list.
                    Button {
                        store.connect(to: nil)
                    } label: {
                        HStack(spacing: 7) {
                            Image(systemName: "plus")
                                .font(.system(size: 10))
                            Text("Add another host")
                                .font(TypeScale.font(TypeScale.sm))
                        }
                        .foregroundStyle(Tokens.accentText)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .padding(.top, 10)

                    Text("Each host keeps its own credential, its own conversations and the bot it had open. Signing in to one does not sign out of the others.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.top, 12)
                }
                .frame(maxWidth: 520, alignment: .leading)
                .padding(.horizontal, 30)
                .padding(.top, 48)
                .padding(.bottom, 30)
                .frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .preferredColorScheme(.dark)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Choose a host")
                .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
            Text("You have \(rows.count) saved. Pick the one to open; the others keep their credentials and their place.")
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func rowView(_ row: SavedHostRow) -> some View {
        HStack(spacing: 10) {
            // `needsYou` is the kit's "this one wants something from you" dot, which is exactly what
            // a signed-out row is asking for.
            Avatar(row.display, size: .small, presence: row.signedIn ? .idle : .needsYou)

            VStack(alignment: .leading, spacing: 2) {
                Text(row.display)
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Text(row.address)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(row.statusLine)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(row.signedIn ? Tokens.textDim : Tokens.danger)
            }

            Spacer(minLength: 8)

            HostBadge(reach: row.reach)

            if connecting == row.id {
                ProgressView()
                    .controlSize(.small)
            } else {
                Image(systemName: row.signedIn ? "chevron.right" : "person.crop.circle.badge.exclamationmark")
                    .font(.system(size: 10))
                    .foregroundStyle(Tokens.textDim)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .contentShape(Rectangle())
    }

    private func pick(_ row: SavedHostRow) {
        guard connecting == nil else { return }
        guard row.signedIn else {
            // Signed out: the row says so and this opens the form that fixes it. A tap that silently
            // did nothing is the failure this branch exists to avoid.
            store.connect(to: row)
            return
        }
        connecting = row.id
        Task {
            _ = await store.activate(row)
            connecting = nil
        }
    }
}
