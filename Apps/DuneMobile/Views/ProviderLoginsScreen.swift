import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The host's harness logins, on the phone.
///
/// The same one-credential-per-driver rule as the Mac pane: `opencode` has one API login on this
/// machine and every bot that runs it uses that one, so this is a host-level screen reached from
/// Settings — not a row inside a bot, because the login is not a bot's.
///
/// The sheet is the repo's secure-entry pattern: a `SecureField`, a value that never reaches a log, a
/// chat message or a transcript, and a mask afterwards. A host that answers `404`/`405` (older than
/// these routes) is told so honestly rather than shown an error code.
struct ProviderLoginsScreen: View {
    @ObservedObject var model: AppModel

    @State private var drivers: [ProviderDriver] = []
    @State private var failure: String?
    @State private var sheetDriver: ProviderDriver?
    @State private var loaded = false

    var body: some View {
        List {
            Section {
                if drivers.isEmpty {
                    Text(loaded ? "This host reported no harnesses." : "Reading the host's logins…")
                        .foregroundStyle(Tokens.textMuted)
                }
                ForEach(drivers) { driver in
                    rows(for: driver)
                }
                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            } header: {
                Text("Every bot")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .textCase(nil)
            } footer: {
                Text("One login per harness for this whole host. It is written owner-only where the "
                     + "CLI reads it, and it is never shown again — only a mask.")
                    .font(TypeScale.font(TypeScale.caption))
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .navigationTitle("Providers")
        .task { await reload() }
        .sheet(item: $sheetDriver) { driver in
            ProviderCredentialSheet(model: model, driver: driver) {
                await reload()
                sheetDriver = nil
            }
            .presentationDetents([.medium, .large])
            .duneSheetChrome()
        }
    }

    @ViewBuilder
    private func rows(for driver: ProviderDriver) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Text(driver.displayName)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                Spacer(minLength: 4)
                if driver.supported {
                    Button("Add") { sheetDriver = driver }
                        .buttonStyle(.borderless)
                        .duneFocusQuiet()
                }
            }
            if !driver.installed {
                Text("Not installed on this host")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textDim)
            }
            if !driver.supported {
                // The host's own sentences: the paths it reads, what is present, and the command —
                // not this app's guess at them (`credentials::auth_lines`).
                ForEach(driver.lines, id: \.self) { line in
                    Text(line)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            } else if driver.credentials.isEmpty {
                Text("No login stored yet")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } else {
                ForEach(driver.credentials) { credential in
                    HStack(spacing: 8) {
                        Text(credential.provider)
                            .font(TypeScale.font(TypeScale.caption, weight: .medium))
                        Text(credential.mask)
                            .font(.system(.caption, design: .monospaced))
                            .foregroundStyle(Tokens.textMuted)
                        if let label = credential.label {
                            Text(label)
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textDim)
                        }
                        Spacer(minLength: 4)
                        Button {
                            Task { await remove(driver: driver, credential: credential) }
                        } label: {
                            Image(systemName: "trash")
                                .foregroundStyle(Tokens.textMuted)
                        }
                        .buttonStyle(.borderless)
                        .duneFocusQuiet()
                    }
                }
            }
        }
        .listRowBackground(Tokens.surface)
        .padding(.vertical, 2)
    }

    private func reload() async {
        do {
            drivers = try await model.providerCredentials()
            failure = nil
        } catch {
            drivers = []
            failure = ProviderCopy.sentence(for: error)
        }
        loaded = true
    }

    private func remove(driver: ProviderDriver, credential: ProviderCredential) async {
        do {
            _ = try await model.deleteProviderCredential(driver: driver.driver,
                                                         provider: credential.provider)
            await reload()
        } catch {
            failure = ProviderCopy.sentence(for: error)
        }
    }
}

/// What the screens say about a host that is older than the routes.
enum ProviderCopy {
    static func sentence(for error: Error) -> String {
        if let botError = error as? BotEventsError, case .providersUnavailable = botError {
            return "This host does not take harness logins from an app yet. Update it (`duned` 0.10 or "
                + "newer) or run `duned auth set` on the host."
        }
        return error.localizedDescription
    }
}

/// The phone's sheet: a provider picker and one masked field.
///
/// The value is in `@State key` only until it is sent, and is cleared on the way out of `save` —
/// success or failure. It is never assigned to anything the model or the transcript can see.
struct ProviderCredentialSheet: View {
    let model: AppModel
    let driver: ProviderDriver
    let onSaved: () async -> Void

    @Environment(\.dismiss) private var dismiss

    @State private var provider = "anthropic"
    @State private var otherProvider = ""
    @State private var key = ""
    @State private var label = ""
    @State private var busy = false
    @State private var conflict = false
    @State private var failure: String?
    @State private var report: ProviderCredentialReport?

    private var typedProvider: String {
        ProviderCatalog.chosen(picked: provider, typed: otherProvider)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if let report {
                        Text(report.headline)
                            .font(TypeScale.font(TypeScale.md, weight: .medium))
                        Text(report.message)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                        // The id the host stored, verbatim — the key in `auth.json`.
                        Text("\(report.provider) · \(report.mask)")
                            .font(.system(.caption, design: .monospaced))
                            .foregroundStyle(Tokens.textMuted)
                    } else {
                        Picker("Provider", selection: $provider) {
                            ForEach(ProviderCatalog.common, id: \.self) { id in
                                Text(id).tag(id)
                            }
                        }
                        .duneFocusQuiet()
                        TextField("Or another provider id", text: $otherProvider)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        // The value's only home in this app.
                        SecureField("API key", text: $key)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                        TextField("Label (optional)", text: $label)
                    }
                    if let failure {
                        Text(failure)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(.red)
                    }
                } footer: {
                    Text("Every bot that runs \(driver.displayName) on this host uses this login.")
                        .font(TypeScale.font(TypeScale.caption))
                }
            }
            .navigationTitle(report == nil ? "Add a login" : "Saved")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") {
                        if report == nil { dismiss() } else { Task { await onSaved() } }
                    }
                    .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    if report == nil {
                        if conflict {
                            Button(busy ? "Replacing…" : "Replace") {
                                Task { await save(replace: true) }
                            }
                            .disabled(busy || key.isEmpty)
                            .duneFocusQuiet()
                        } else {
                            Button(busy ? "Saving…" : "Save") {
                                Task { await save(replace: false) }
                            }
                            .disabled(busy || key.isEmpty || typedProvider.isEmpty)
                            .duneFocusQuiet()
                        }
                    }
                }
            }
        }
    }

    private func save(replace: Bool) async {
        busy = true
        failure = nil
        conflict = false
        let typed = key
        do {
            report = try await model.setProviderCredential(driver: driver.driver,
                                                           provider: typedProvider,
                                                           key: typed,
                                                           label: label.isEmpty ? nil : label,
                                                           replace: replace)
        } catch {
            if let botError = error as? BotEventsError,
               case .rejected(let status, let detail) = botError, status == 409 {
                conflict = true
                failure = detail ?? "This host already holds a login for \(typedProvider)."
            } else {
                failure = ProviderCopy.sentence(for: error)
            }
        }
        key = ""
        busy = false
    }
}
