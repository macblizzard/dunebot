import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The host's harness logins, one per driver, from the Mac.
///
/// This is not inside a bot's settings, because the credential is not a bot's: `opencode` has **one**
/// API login on this machine and every bot that runs `opencode` uses it. The pane lists what the host
/// holds as masks, lets the owner add one, and lets them remove one.
///
/// The value the owner types exists in exactly one place — the `SecureField` in
/// [`ProviderCredentialSheet`] — and it is cleared the moment it is sent. Nothing here stores it, logs
/// it, puts it in a notification, or draws it after the save.
struct ProvidersSettingsTab: View {
    @ObservedObject var store: WorkspaceStore

    @State private var drivers: [ProviderDriver] = []
    @State private var failure: String?
    @State private var sheetDriver: ProviderDriver?
    @State private var removing: String?
    @State private var loaded = false

    private var model: AppModel { store.model }

    var body: some View {
        Form {
            Section {
                if drivers.isEmpty {
                    Text(loaded ? "This host reported no harnesses." : "Reading the host's logins…")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
                ForEach(drivers) { driver in
                    driverSection(driver)
                }
                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            } header: {
                Text("Harness logins · every bot")
            } footer: {
                Text("One login per harness for this whole host — the single `opencode` account "
                     + "every bot uses. It is written owner-only where the CLI reads it and never "
                     + "shown again: this list only ever has a mask.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }
        }
        .task { await reload() }
        .sheet(item: $sheetDriver) { driver in
            ProviderCredentialSheet(model: model, driver: driver) {
                await reload()
                sheetDriver = nil
            }
            .duneSheetChrome()
        }
    }

    @ViewBuilder
    private func driverSection(_ driver: ProviderDriver) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Text(driver.displayName)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Text(driver.installed ? "installed" : "not installed")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(driver.installed ? Tokens.textMuted : Tokens.textDim)
                Spacer(minLength: 4)
                if driver.supported {
                    Button("Add login") { sheetDriver = driver }
                        .controlSize(.small)
                        .duneFocusQuiet()
                }
            }
            if !driver.supported {
                Text("This harness reads no credential file this build knows about, so there is "
                     + "nowhere to put a login. Configure it with its own CLI.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } else if driver.credentials.isEmpty {
                Text("No login stored for this harness yet.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } else {
                ForEach(driver.credentials) { credential in
                    HStack(spacing: 8) {
                        Text(credential.provider)
                            .font(TypeScale.font(TypeScale.caption, weight: .medium))
                            .foregroundStyle(Tokens.textPrimary)
                        // The mask is the only form of the key this app ever holds.
                        Text(credential.mask)
                            .font(.system(.caption, design: .monospaced))
                            .foregroundStyle(Tokens.textMuted)
                        if let label = credential.label {
                            Text(label)
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textDim)
                        }
                        Spacer(minLength: 4)
                        Button(removing == credential.provider ? "Removing…" : "Remove") {
                            Task { await remove(driver: driver, credential: credential) }
                        }
                        .controlSize(.small)
                        .disabled(removing != nil)
                        .duneFocusQuiet()
                    }
                }
            }
            Text(driver.path)
                .font(.system(.caption2, design: .monospaced))
                .foregroundStyle(Tokens.textDim)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.vertical, 2)
    }

    private func reload() async {
        do {
            drivers = try await model.providerCredentials()
            failure = nil
        } catch {
            drivers = []
            failure = Self.sentence(for: error)
        }
        loaded = true
    }

    private func remove(driver: ProviderDriver, credential: ProviderCredential) async {
        removing = credential.provider
        defer { removing = nil }
        do {
            _ = try await model.deleteProviderCredential(driver: driver.driver,
                                                         provider: credential.provider)
            await reload()
        } catch {
            failure = Self.sentence(for: error)
        }
    }

    /// A host older than these routes is not a failure the person can fix here, so the sentence says
    /// what to do about it instead of showing a status code.
    static func sentence(for error: Error) -> String {
        if let botError = error as? BotEventsError, case .providersUnavailable = botError {
            return "This host does not take harness logins from an app yet. Update it (`duned` 0.10 or "
                + "newer) or run `duned auth set` on the host."
        }
        return error.localizedDescription
    }
}

/// The form. One masked field, one provider picker, one button.
///
/// The value lives in `@State key` for as long as it takes to send, and is emptied on the way out —
/// success or failure — so a field left behind cannot be re-read off the screen.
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
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: "lock.shield")
                    .foregroundStyle(Tokens.accent)
                Text("\(driver.displayName) login for this host")
                    .font(.headline)
                Spacer()
            }
            Text("Every bot that runs \(driver.displayName) on this host uses this one login.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)

            if let report {
                Text(report.headline)
                    .font(TypeScale.font(TypeScale.caption, weight: .medium))
                    .foregroundStyle(report.configured ? Tokens.accent : Tokens.textPrimary)
                // The id the host actually stored, verbatim: it is the key in `auth.json`, and a
                // display name here would hide whether the save landed under `opencode-go` or
                // something else.
                Text("\(report.provider) · \(report.mask)")
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                Text(report.message)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                HStack {
                    Spacer()
                    Button("Done") {
                        Task { await onSaved() }
                    }
                    .keyboardShortcut(.defaultAction)
                    .duneFocusQuiet()
                }
            } else {
                Picker("Provider", selection: $provider) {
                    ForEach(ProviderCatalog.common, id: \.self) { id in
                        Text(id).tag(id)
                    }
                }
                .duneFocusQuiet()
                TextField("Or another provider id", text: $otherProvider)
                    .textFieldStyle(.roundedBorder)
                    .autocorrectionDisabled()
                // The only place the key is typed. Masked by the platform, never echoed back.
                SecureField("API key", text: $key)
                    .textFieldStyle(.roundedBorder)
                TextField("Label (optional)", text: $label)
                    .textFieldStyle(.roundedBorder)
                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(.red)
                }
                HStack {
                    Text("Written owner-only to \(driver.path)")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .lineLimit(2)
                    Spacer()
                    Button("Cancel") { dismiss() }
                        .keyboardShortcut(.cancelAction)
                        .duneFocusQuiet()
                    if conflict {
                        Button(busy ? "Replacing…" : "Replace the existing login") {
                            Task { await save(replace: true) }
                        }
                        .disabled(busy || key.isEmpty)
                        .duneFocusQuiet()
                    }
                    Button(busy ? "Saving…" : "Save") {
                        Task { await save(replace: false) }
                    }
                    .keyboardShortcut(.defaultAction)
                    .disabled(busy || key.isEmpty || typedProvider.isEmpty)
                    .duneFocusQuiet()
                }
            }
        }
        .padding(20)
        .frame(width: 420)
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
            // A second entry for a provider the host already holds is refused on purpose; the fix
            // is one deliberate press, not a retype of the key.
            if let botError = error as? BotEventsError,
               case .rejected(let status, let detail) = botError, status == 409 {
                conflict = true
                failure = detail ?? "This host already holds a login for \(typedProvider)."
            } else {
                failure = ProvidersSettingsTab.sentence(for: error)
            }
        }
        key = ""
        busy = false
    }
}
