import DuneKit
import DuneUI
import SwiftUI

/// Management uses its own window so it is available even while the socket is disconnected.
struct MacDevicesView: View {
    @ObservedObject var store: WorkspaceStore
    @State private var devices: [MacPairedDevice] = []
    @State private var busy = false
    @State private var error: String?
    @State private var notice: String?
    @State private var pending: MacPairedDevice?
    /// The host's refusal, per device: printed beside the row it was pressed on, which then stays.
    @State private var rowErrors: [String: String] = [:]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Devices & Sessions")
                    .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer()
                if busy { ProgressView().controlSize(.small) }
                DuneButton("Refresh",
                              kind: .secondary,
                              size: .small,
                              isDisabled: busy || store.pairing == nil || store.pairing?.isTicketOnly == true) {
                    Task { await refresh() }
                }
            }
            if let address = store.pairing {
                Text("Devices on \(address.displayHost)")
                    .font(TypeScale.font(Tokens.textSM))
                    .foregroundStyle(Tokens.textMuted)
                if address.isTicketOnly {
                    Text("This saved credential cannot manage devices. Sign in again with your username and password.")
                        .font(TypeScale.font(Tokens.textSM))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    if let error {
                        Text(error)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                    }
                    if let notice {
                        Text(notice)
                            .font(TypeScale.font(Tokens.textSM))
                            .foregroundStyle(Tokens.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if devices.isEmpty && !busy && error == nil && notice == nil {
                        Text("No devices found.")
                            .font(TypeScale.font(Tokens.textSM))
                            .foregroundStyle(Tokens.textMuted)
                    }
                    List(devices) { device in
                        HStack {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(device.name + (device.deviceID == address.deviceID ? " (This Mac)" : ""))
                                    .font(TypeScale.font(Tokens.textMD, weight: .medium))
                                    .foregroundStyle(Tokens.textPrimary)
                                Text("\(device.platform) · \(device.revoked ? "Revoked" : "Active")")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textMuted)
                                Text(device.deviceID)
                                    .font(TypeScale.font(TypeScale.micro))
                                    .foregroundStyle(Tokens.textTertiary)
                                    .textSelection(.enabled)
                                if let refusal = rowErrors[device.deviceID] {
                                    Text(refusal)
                                        .font(TypeScale.font(TypeScale.caption))
                                        .foregroundStyle(Tokens.danger)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .textSelection(.enabled)
                                }
                            }
                            Spacer()
                            DuneButton(device.revoked ? "Remove…" : "Revoke…",
                                          kind: .ghost,
                                          size: .small,
                                          isDisabled: busy) { pending = device }
                        }.padding(.vertical, 4)
                    }
                    .scrollContentBackground(.hidden)
                }
            } else {
                Text("Sign in before managing devices.")
                    .font(TypeScale.font(Tokens.textSM))
                    .foregroundStyle(Tokens.textMuted)
            }
        }
        .padding(20)
        .frame(minWidth: 520, minHeight: 360)
        .background(Tokens.canvas)
        .preferredColorScheme(.dark)
        .task(id: store.pairing) { await refresh() }
        .confirmationDialog(pending?.revoked == true ? "Permanently remove device?" : "Revoke device?",
                            isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } }),
                            titleVisibility: .visible,
                            presenting: pending) { device in
            Button(device.revoked ? "Permanently Remove" : "Revoke", role: .destructive) {
                pending = nil
                Task { await perform(device) }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pending = nil }
            .duneFocusQuiet()
        } message: { device in
            if device.revoked {
                Text("Permanently remove \(device.name) from the host's device list? This cannot be undone.")
            } else if device.deviceID == store.pairing?.deviceID {
                Text(store.pairing?.isAccount == true
                     ? "Revoke this sign-in? This Mac is signed out at once, and the host forgets the session."
                     : "Sign out this device? Its connection will close and you will need to sign in again.")
            } else {
                Text("Revoke \(device.name)? It will be disconnected and must sign in again to regain access.")
            }
        }
    }

    @MainActor private func refresh() async {
        guard let address = store.pairing, !address.isTicketOnly else {
            devices = []; error = nil; notice = nil; busy = false; return
        }
        busy = true; error = nil; notice = nil
        defer { if store.pairing == address { busy = false } }
        do {
            let result = try await MacDeviceService(address: address).devices()
            guard !Task.isCancelled, store.pairing == address else { return }
            // Replaced, never merged: the host's answer is the whole list. Merging kept rows the
            // host had forgotten, which is how eleven rows outlived a wipe.
            devices = result
            rowErrors = [:]
        } catch {
            guard !Task.isCancelled, store.pairing == address else { return }
            devices = []; self.error = "Could not load devices: \(error.localizedDescription)"
        }
    }

    @MainActor private func perform(_ device: MacPairedDevice) async {
        guard let address = store.pairing else { return }
        busy = true; error = nil; notice = nil
        do {
            let service = MacDeviceService(address: address)
            if device.revoked { try await service.removeRevoked(device.deviceID) }
            else { try await service.revoke(device.deviceID) }
            guard store.pairing == address else { busy = false; return }
            if !device.revoked && device.deviceID == address.deviceID {
                devices = []
                busy = false
                if address.isAccount {
                    // A session revoking itself is a sign-out, not a dead pairing: forget it and put
                    // the password door back up, with the sentence that says why.
                    await store.signOut(reason: HostCredential.reSignInMessage, notifyHost: false)
                } else {
                    notice = "This Mac was revoked. Pair it again to manage devices."
                }
            } else {
                busy = false
                await refresh()
            }
        } catch {
            guard store.pairing == address else { busy = false; return }
            busy = false
            // Beside the row, and the row keeps its place: the host still lists this device, so a
            // failed remove must not look like a successful one.
            rowErrors[device.deviceID] = error.localizedDescription
        }
    }
}
