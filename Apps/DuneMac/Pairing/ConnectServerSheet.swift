import DuneAppKit
import DuneUI
import SwiftUI

/// Connect this Mac to a Dunebot server: one found on the local network, or one addressed by hand.
///
/// The QR/code sheet (`PairHostSheet`) is unchanged and remains the front door for a host that
/// prints a code. This sheet is the other door, for the two cases a code cannot cover: a container
/// on the same network, whose address nobody wants to type, and a server reached by name with a
/// token already in hand.
///
/// Neither half writes a host record itself. A tap on a discovered row only fills the address; the
/// form asks `/v1/health` first (`ServerConnectModel.validated()`), and only then calls
/// `WorkspaceStore.pair` — the very verb the code path calls — so both sources produce the same
/// `PairingAddress` and the same storage.
///
/// Nothing is sent and nothing is stored until Connect is pressed.
@MainActor
struct ConnectServerSheet: View {
    @ObservedObject var store: WorkspaceStore
    @Environment(\.dismiss) private var dismiss

    /// Discovers candidates. Owned here rather than by the store: a settings sheet that closes must
    /// stop resolving the network, and the rows are not app state.
    @StateObject private var browser = DunebotServerBrowser()
    @StateObject private var model = ServerConnectModel()

    @State private var isConnecting = false
    @FocusState private var focus: Field?

    private enum Field: Hashable {
        case address
        case token
        case device
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            Hairline()
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    network
                    manual
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 14)
            }
            Hairline()
            footer
        }
        .frame(width: 520, height: 520)
        .background(Tokens.sheet)
        .onAppear {
            browser.start()
            focus = .address
        }
        .onDisappear { browser.stop() }
        .preferredColorScheme(.dark)
    }

    // MARK: Header

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Connect to a server")
                .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("Pick one your network advertises, or enter its address and token. Nothing is saved until the server answers.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 18)
        .padding(.top, 18)
        .padding(.bottom, 14)
    }

    // MARK: Servers on the network

    private var network: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Servers on your network")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            if browser.servers.isEmpty {
                Text(browser.note ?? "Looking for servers on this network…")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.vertical, 2)
            } else {
                VStack(spacing: 1) {
                    ForEach(browser.servers) { server in
                        row(server)
                    }
                }
                .groupedSurface()

                if let note = browser.note {
                    Text(note)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func row(_ server: DiscoveredServer) -> some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(server.name)
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)

                Text(server.endpoint)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)

                Text(server.statusLine)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(tint(for: server))
                    .fixedSize(horizontal: false, vertical: true)

                if server.needsSecureAddress {
                    Text("Plain HTTP. Pair it by its tailnet name.")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer(minLength: 8)

            DuneButton("Connect", size: .small) {
                model.choose(server)
                focus = .token
            }
            .duneFocusQuiet()
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }

    /// Green only for an answer: "unreachable" is not an error the person caused, and the row's
    /// sentence says what it means without shouting.
    private func tint(for server: DiscoveredServer) -> Color {
        switch server.reach {
        case .checking: return Tokens.textDim
        case .answering: return Tokens.success
        case .unreachable: return Tokens.textMuted
        }
    }

    // MARK: By address

    private var manual: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Add a server by address")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            VStack(spacing: 1) {
                insetField(title: "Address",
                           placeholder: "https://name.ts.net  ·  127.0.0.1:8788",
                           text: $model.address,
                           field: .address)
                Hairline(color: Tokens.borderGrouped)
                insetField(title: "Device token",
                           placeholder: "refresh token from pair/claim",
                           text: $model.token,
                           field: .token)
                Hairline(color: Tokens.borderGrouped)
                insetField(title: "Device ID",
                           placeholder: "from pair/claim — leave empty for a one-shot ticket",
                           text: $model.deviceID,
                           field: .device)
            }
            .groupedSurface()

            if let error = model.errorText {
                HStack(alignment: .top, spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 10))
                        .foregroundStyle(Tokens.danger)
                    Text(error)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Text("The address is checked against /v1/health before anything is stored. A container is reached at the name it serves — its tailnet name when `tailscale serve` is in front of it.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func insetField(title: String,
                            placeholder: String,
                            text: Binding<String>,
                            field: Field) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            TextField("",
                      text: text,
                      prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                .textFieldStyle(.plain)
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(Tokens.textPrimary)
                .tint(Tokens.accent)
                .focused($focus, equals: field)
                .onSubmit {
                    switch field {
                    case .address: focus = .token
                    case .token: focus = .device
                    case .device: submit()
                    }
                }
                .accessibilityLabel(title)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: Footer

    private var footer: some View {
        HStack(spacing: 8) {
            Text("⌘↩ connects")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)

            Spacer(minLength: 0)

            DuneButton("Cancel", kind: .ghost) {
                dismiss()
            }

            DuneButton("Connect",
                       systemImage: "bolt.horizontal",
                       kind: .primary,
                       isDisabled: !model.canSubmit || isConnecting,
                       isBusy: isConnecting || model.isChecking,
                       action: submit)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 14)
    }

    // MARK: Connecting

    /// Validate, then pair — in that order, through the verb the code path already uses.
    ///
    /// `validated()` is the gate: it asks `/v1/health` and returns nil (with the sentence on the
    /// model) for anything that is not a Dunebot server. Only its answer can reach
    /// `store.pair(urlText:deviceID:token:)`, so this sheet cannot store a host that never answered.
    private func submit() {
        guard !isConnecting else { return }
        isConnecting = true
        Task {
            defer { isConnecting = false }
            guard let entry = await model.validated() else { return }
            do {
                // `PairingAddress` is a WebSocket record: the checked `https://` base is rewritten the
                // same way `PairingLink.websocketBase` rewrites a scanned link.
                try store.pair(urlText: ServerAddress.websocketBase(entry.address),
                               deviceID: entry.deviceID,
                               token: entry.token)
            } catch let pairingError as PairingError {
                model.refuse(pairingError.errorDescription ?? "That server cannot be used.")
                return
            } catch {
                model.refuse(error.localizedDescription)
                return
            }
            await store.connect()
            dismiss()
        }
    }
}

// MARK: - Previews

private struct ConnectServerSheetPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        ConnectServerSheet(store: store)
            .padding(30)
            .background(Tokens.canvas)
            .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Connect to a server") {
    ConnectServerSheetPreview()
}
#endif
