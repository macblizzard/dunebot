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

    // MARK: The grid's column stops

    // One set of stops for every row. The pane used to lay each driver out on its own `HStack`, so
    // the name, the `installed` pill, the mask and the buttons each started wherever that row's own
    // text ended: the button column was a ragged diagonal (reported with a screenshot,
    // 2026-12-01). The status and the two trailing columns are fixed widths; the name column takes
    // what is left and truncates in the middle. A number that moves here moves every row with it.
    private static let statusColumn: CGFloat = 84
    private static let maskColumn: CGFloat = 168
    private static let actionColumn: CGFloat = 92
    private static let columnGap: CGFloat = 10

    @State private var drivers: [ProviderDriver] = []
    @State private var failure: String?
    @State private var sheetDriver: ProviderDriver?
    @State private var removing: String?
    @State private var loaded = false

    private var model: AppModel { store.model }

    /// One line of the pane. A driver with two logins is three lines — its own, then one per login —
    /// so a mask always has a mask column to sit in and a `Remove` always has the same place.
    private struct Row: Identifiable {
        let id: String
        let driver: ProviderDriver
        /// `nil` on the driver's own line: that line carries the name, the path and `Add login`.
        let credential: ProviderCredential?
        let carriesName: Bool
    }

    private var rows: [Row] {
        drivers.flatMap { driver -> [Row] in
            var out = [Row(id: "\(driver.id)#driver", driver: driver, credential: nil, carriesName: true)]
            out += driver.credentials.map { credential in
                Row(id: "\(driver.id)#\(credential.id)", driver: driver,
                    credential: credential, carriesName: false)
            }
            return out
        }
    }

    var body: some View {
        Form {
            Section {
                if drivers.isEmpty {
                    Text(loaded ? "This host reported no harnesses." : "Reading the host's logins…")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                } else {
                    VStack(alignment: .leading, spacing: 2) {
                        ForEach(rows) { row in
                            self.row(row)
                                .padding(.top, row.carriesName ? 8 : 0)
                        }
                        footerNote
                    }
                }
                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } header: {
                Text("Harness logins · every bot")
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

    // MARK: One row, four cells

    private func row(_ row: Row) -> some View {
        HStack(alignment: .top, spacing: Self.columnGap) {
            statusCell(row)
                .frame(width: Self.statusColumn, alignment: .leading)

            // Name and path: one column, two lines, truncated in the middle so a long
            // `~/.config/...` path keeps both its root and its file name.
            VStack(alignment: .leading, spacing: 1) {
                if row.carriesName {
                    Text(row.driver.displayName)
                        .font(TypeScale.font(TypeScale.md, weight: .medium))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    if !row.driver.path.isEmpty {
                        Text(row.driver.path)
                            .font(.system(.caption2, design: .monospaced))
                            .foregroundStyle(Tokens.textDim)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                }
                // The row's own sentence — a harness that cannot take a login, or nothing — in the
                // text column. Never stretched under the buttons.
                if let sentence = note(for: row) {
                    Text(sentence)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            maskCell(for: row)
                .frame(width: Self.maskColumn, alignment: .leading)

            actionCell(for: row)
                .frame(width: Self.actionColumn, alignment: .trailing)
        }
        .padding(.vertical, 3)
    }

    /// The leading column: one dot, and whether the CLI is on the host. Drawn on the row that
    /// carries the driver's name; the login lines under it leave it empty so the column stays a
    /// column.
    @ViewBuilder
    private func statusCell(_ row: Row) -> some View {
        if row.carriesName {
            HStack(spacing: 6) {
                Circle()
                    .fill(row.driver.installed ? Tokens.success : Tokens.textDim)
                    .frame(width: 7, height: 7)
                Text(row.driver.installed ? "installed" : "not installed")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(row.driver.installed ? Tokens.textMuted : Tokens.textDim)
                    .lineLimit(1)
            }
        } else {
            Color.clear.frame(height: 1)
        }
    }

    /// The one form of a credential this app holds — and the provider id **once**.
    ///
    /// The old row printed the provider id, then the mask, then `credential.label` — and for a
    /// login the CLI wrote the label **was** the id: `opencode-go ••••qsYb opencode-go`.
    /// The id is drawn only when it says something the driver's own name does not, and the owner's
    /// label only when it says something neither does.
    static func maskLine(driver: ProviderDriver, credential: ProviderCredential) -> String {
        var parts: [String] = []
        if credential.provider != driver.displayName, credential.provider != driver.driver {
            parts.append(credential.provider)
        }
        parts.append(credential.mask)
        if let label = credential.label,
           !label.isEmpty,
           label != credential.provider,
           label != driver.displayName,
           label != driver.driver {
            parts.append(label)
        }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder
    private func maskCell(for row: Row) -> some View {
        if let credential = row.credential {
            // The mask is the only form of the key this app ever holds.
            Text(Self.maskLine(driver: row.driver, credential: credential))
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(Tokens.textMuted)
                .lineLimit(1)
                .truncationMode(.middle)
        } else if row.driver.supported, row.driver.credentials.isEmpty {
            Text("No login stored")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .lineLimit(1)
        }
    }

    @ViewBuilder
    private func actionCell(for row: Row) -> some View {
        if let credential = row.credential {
            Button(removing == credential.provider ? "Removing" : "Remove") {
                Task { await remove(driver: row.driver, credential: credential) }
            }
            .controlSize(.small)
            .disabled(removing != nil)
            .duneFocusQuiet()
        } else if row.driver.supported {
            Button("Add login") { sheetDriver = row.driver }
                .controlSize(.small)
                .duneFocusQuiet()
        }
    }

    /// What a row has to explain about itself, in its own column.
    ///
    /// The words are the **host's** (`GET /v1/harness/providers` → `lines`): the file it really
    /// reads, whether that file is there, which provider variables are set, and the command to run.
    /// An app that wrote this itself would be a fourth copy of a fact the host already knows — and
    /// the last copy is what told the owner `omp` had "nowhere to put a login".
    private func note(for row: Row) -> String? {
        guard row.carriesName else { return nil }
        let lines = row.driver.lines
        guard !lines.isEmpty else {
            // An older host sends no `lines`; it still told us whether it can write a login.
            return row.driver.supported
                ? nil
                : "This host did not say how this harness takes a login."
        }
        return lines.joined(separator: " ")
    }

    /// The pane's explanation, wrapped inside the text column.
    ///
    /// A `Section` footer spans the whole grouped row, which put these words under the buttons and
    /// under the masks — a paragraph with three unrelated columns printed across its middle. It is
    /// drawn here instead, with the same stops the rows use, so it can only ever wrap in the text
    /// column.
    private var footerNote: some View {
        HStack(alignment: .top, spacing: Self.columnGap) {
            Color.clear.frame(width: Self.statusColumn, height: 1)
            Text("One login per harness for this whole host — the single `opencode` account "
                 + "every bot uses. It is written owner-only where the CLI reads it and never "
                 + "shown again: this list only ever has a mask.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            Color.clear.frame(width: Self.maskColumn, height: 1)
            Color.clear.frame(width: Self.actionColumn, height: 1)
        }
        .padding(.top, 12)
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
                        Button(busy ? "Replacing" : "Replace the existing login") {
                            Task { await save(replace: true) }
                        }
                        .disabled(busy || key.isEmpty)
                        .duneFocusQuiet()
                    }
                    Button(busy ? "Saving" : "Save") {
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
