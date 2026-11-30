import SwiftUI
import UIKit
import DuneAppKit
import DuneKit
import DuneUI

/// Connect this phone to a Dunebot server: one found on the local network, or one addressed by hand.
///
/// The QR sheet (`PairingSheet`) is unchanged and remains the front door for a host that prints a
/// code. This screen is the other door: a container on the same network, whose address nobody wants
/// to type on a phone keyboard, and a server reached by name with a token already in hand.
///
/// Neither half writes a host record itself. A tap on a discovered row only fills the address; the
/// form asks `/v1/health` first (`ServerConnectModel.validated()`), and only then calls
/// `AppEnvironment.connectManually`, which stores the same `PairedHost` the code path stores.
///
/// Nothing is sent and nothing is stored until Connect is pressed.
@MainActor
struct ConnectServerScreen: View {
    @EnvironmentObject private var app: AppEnvironment
    @Environment(\.dismiss) private var dismiss

    /// Discovery, owned by this screen: leaving it stops resolving the network.
    @StateObject private var browser = DunebotServerBrowser()
    /// `requiresDeviceID`: the phone's bridge mints every socket ticket from a `device_id` plus the
    /// refresh token, so a record without one could pair and never reconnect.
    @StateObject private var model = ServerConnectModel(requiresDeviceID: true)

    @State private var isConnecting = false
    @FocusState private var focus: Field?

    private enum Field: Hashable {
        case address
        case token
        case device
    }

    var body: some View {
        List {
            networkSection
            manualSection
            if let error = model.errorText {
                Section {
                    errorRow(error)
                        .listRowBackground(Tokens.surface)
                }
            }
            actionSection
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .navigationTitle("Connect to a server")
        .navigationBarTitleDisplayMode(.inline)
        // The stack is the Settings sheet's own (`SettingsSheet` builds it), so a pushed screen gets
        // the system's back button and no Cancel of its own. Discovery starts when the screen
        // appears and stops the moment it is left behind.
        .onAppear {
            browser.start()
            if model.address.isEmpty, let host = app.store.host?.host {
                model.address = host
            }
        }
        .onDisappear { browser.stop() }
    }

    // MARK: Servers on the network

    private var networkSection: some View {
        Section {
            if browser.servers.isEmpty {
                Text(browser.note ?? "Looking for servers on this network…")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .listRowBackground(Tokens.surface)
            } else {
                ForEach(browser.servers) { server in
                    row(server)
                        .listRowBackground(Tokens.surface)
                }
            }
        } header: {
            sectionHeader("Servers on your network")
        } footer: {
            Text("Advertised with Bonjour. The row says whether the server answers /v1/health. A tap only fills the address below — nothing is stored until you press Connect.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    private func row(_ server: DiscoveredServer) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(server.name)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)

                Text(server.endpoint)
                    .font(.system(size: 11, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)

                Text(server.statusLine)
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(tint(for: server))
                    .fixedSize(horizontal: false, vertical: true)

                if server.needsSecureAddress {
                    Text("Plain HTTP. Pair it by its tailnet name.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer(minLength: 8)

            Button("Connect") {
                Haptics.selection()
                model.choose(server)
                focus = .token
            }
            .buttonStyle(.borderless)
            .font(TypeScale.font(TypeScale.md))
            .foregroundStyle(Tokens.accentText)
            .duneFocusQuiet()
        }
        .padding(.vertical, 2)
    }

    private func tint(for server: DiscoveredServer) -> Color {
        switch server.reach {
        case .checking: return Tokens.textDim
        case .answering: return Tokens.success
        case .unreachable: return Tokens.textMuted
        }
    }

    // MARK: By address

    private var manualSection: some View {
        Section {
            field(title: "Address",
                  placeholder: "https://name.ts.net or 127.0.0.1:8788",
                  text: $model.address,
                  keyboard: .URL,
                  field: .address)

            field(title: "Device token",
                  placeholder: "refresh token from pair/claim",
                  text: $model.token,
                  keyboard: .default,
                  field: .token)

            field(title: "Device ID",
                  placeholder: "from pair/claim",
                  text: $model.deviceID,
                  keyboard: .default,
                  field: .device)
        } header: {
            sectionHeader("Add a server by address")
        } footer: {
            Text("The address is checked against /v1/health before anything is stored. The token and the device id come from pair/claim on the server. A container is reached at the name it serves — its tailnet name when tailscale serve is in front of it.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    private func field(title: String,
                       placeholder: String,
                       text: Binding<String>,
                       keyboard: UIKeyboardType,
                       field: Field) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            TextField(placeholder, text: text)
                .font(.system(.body, design: .monospaced))
                .keyboardType(keyboard)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .foregroundStyle(Tokens.textPrimary)
                .tint(Tokens.accent)
                .focused($focus, equals: field)
                .submitLabel(field == .device ? .go : .next)
                .onSubmit {
                    switch field {
                    case .address: focus = .token
                    case .token: focus = .device
                    case .device: submit()
                    }
                }
                .accessibilityLabel(title)
        }
        .padding(.vertical, 2)
        .listRowBackground(Tokens.surface)
    }

    private func errorRow(_ message: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 11))
                .foregroundStyle(Tokens.danger)
            Text(message)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }

    // MARK: Connect

    private var actionSection: some View {
        Section {
            DuneButton("Connect",
                       systemImage: "bolt.horizontal",
                       kind: .primary,
                       isDisabled: !model.canSubmit || isConnecting,
                       isBusy: isConnecting || model.isChecking) {
                submit()
            }
            .listRowBackground(Tokens.surface)
        } footer: {
            Text("One record, however you connect: the same pairing a code creates. Unpairing and the device list work the same way.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    /// Validate, then store — in that order, through `AppEnvironment.connectManually`.
    ///
    /// `validated()` is the gate: it asks `/v1/health` and returns nil (with the sentence on the
    /// model) for anything that is not a Dunebot server. Only its answer carries an address and a
    /// token into the host store, so this screen cannot save a server that never answered.
    private func submit() {
        guard !isConnecting else { return }
        isConnecting = true
        Task {
            defer { isConnecting = false }
            guard let entry = await model.validated() else { return }
            let connected = await app.connectManually(address: entry.address,
                                                      deviceID: entry.deviceID,
                                                      token: entry.token,
                                                      protocolVersion: entry.health.protocolVersion ?? 0)
            if connected {
                dismiss()
            } else if let why = app.pairingError {
                model.refuse(why)
            }
        }
    }

    private func sectionHeader(_ text: String) -> some View {
        Text(text)
            .font(TypeScale.font(TypeScale.label))
            .foregroundStyle(Tokens.textGroupedSecondary)
            .textCase(nil)
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Connect to a server") {
    let environment = AppEnvironment.preview(paired: false)
    NavigationStack {
        ConnectServerScreen()
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
}
#endif
