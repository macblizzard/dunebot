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
/// It is drawn as a **table**, because its facts are columns: `STATUS · HARNESS · LOGIN · ACTIONS` in
/// one header row, one row per harness under it, a hairline between rows. Until 2026-12-01 it was a
/// stack of `HStack`s with no header and no rules, so the masked login floated in the middle of the
/// row at no column's x, `Add login` sat beside a login that already existed, and the host-wide note
/// was indented under the last harness and read as that harness's explanation (reported with a
/// screenshot). One set of stops now serves the header and every row, and the actions are derived
/// from whether a login exists rather than laid out per driver.
///
/// The value the owner types exists in exactly one place — the `SecureField` in
/// [`ProviderCredentialSheet`] — and it is cleared the moment it is sent. Nothing here stores it, logs
/// it, puts it in a notification, or draws it after the save.
struct ProvidersSettingsTab: View {
    @ObservedObject var store: WorkspaceStore

    // MARK: The table's stops

    /// One set of stops for the header and every row, so a column is a column and not a diagonal.
    /// Status is the dot and its word; login holds an account name over its mask; actions holds
    /// **Replace** and **Remove** on one baseline, or **Sign in** alone. A number that moves here
    /// moves the header with it.
    private static let statusColumn: CGFloat = 84
    private static let loginColumn: CGFloat = 132
    private static let actionColumn: CGFloat = 156
    private static let columnGap: CGFloat = 12

    /// The pane's one inset — the same 20 pt `Integrations`, `Vault` and `Appearance` draw at
    /// (`Geometry.settingsPaneInset`), so switching panes never shifts the text sideways. The old
    /// pane sat flush against the window's edges: no horizontal inset, no top inset, and rows whose
    /// text touched their own dividers (reported with a screenshot, 2026-12-01).
    private static let panelInset: CGFloat = Geometry.settingsPaneInset
    /// Room under the window's title bar, above the header row.
    private static let topInset: CGFloat = 18
    /// Room above and below every row's text, so a hairline never touches type.
    private static let rowPadding: CGFloat = 11
    /// The measure for anything that is a sentence rather than a cell: past ~460 pt one line of
    /// explanation runs the panel's whole width and stops being readable.
    private static let noteMaxWidth: CGFloat = 460

    @State private var drivers: [ProviderDriver] = []
    @State private var failure: String?
    @State private var sheetDriver: ProviderDriver?
    @State private var removing: String?
    @State private var loaded = false

    private var model: AppModel { store.model }

    /// One harness, one row.
    ///
    /// The host holds **one** login per harness, so a row is a line of the table rather than a
    /// driver with its logins hanging underneath it — the shape that put `Remove` on a different
    /// baseline from `Add login`. A host that answers with more than one (it should not) says so in
    /// the login column, and the actions act on the first.
    private struct Row: Identifiable {
        /// The row's place in the table: the wash on every other row is drawn from it.
        let index: Int
        let driver: ProviderDriver
        let credential: ProviderCredential?
        let extraLogins: Int
        var id: String { driver.id }
    }

    private var rows: [Row] {
        drivers.enumerated().map { index, driver in
            Row(index: index,
                driver: driver,
                credential: driver.credentials.first,
                extraLogins: max(0, driver.credentials.count - 1))
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Harness logins")
                .font(TypeScale.font(TypeScale.lg, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .padding(.bottom, 10)

            if drivers.isEmpty {
                Text(loaded ? "This host reported no harnesses." : "Reading the host's logins…")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.vertical, Self.rowPadding)
            } else {
                // The table scrolls inside the pane, so a short window scrolls rather than clipping
                // the last harness's actions off the bottom edge.
                ScrollView(.vertical) {
                    VStack(alignment: .leading, spacing: 0) {
                        headerRow
                        hairline
                        ForEach(rows) { row in
                            rowView(row)
                                // A wash on every other row: it is what makes eight two-line rows
                                // read as one table at a glance.
                                .background(row.index.isMultiple(of: 2)
                                            ? Color.clear
                                            : Tokens.surface.opacity(0.35))
                            hairline
                        }
                        footerNote
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }

            if let failure {
                Text(failure)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 12)
            }
        }
        // The one padding container: every cell, every divider and the footer are inset by this,
        // and nothing inside adds a horizontal inset of its own.
        .padding(.horizontal, Self.panelInset)
        .padding(.top, Self.topInset)
        .padding(.bottom, Self.panelInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Tokens.canvas)
        .task { await reload() }
        .sheet(item: $sheetDriver) { driver in
            ProviderCredentialSheet(model: model, driver: driver) {
                await reload()
                sheetDriver = nil
            }
            .duneSheetChrome()
        }
    }

    // MARK: The header row

    /// The four column names, in the four columns, in the settings window's own small-caps voice:
    /// 10 pt semibold with the tracking the sidebar's group headings use.
    private var headerRow: some View {
        HStack(alignment: .firstTextBaseline, spacing: Self.columnGap) {
            headerLabel("STATUS")
                .frame(width: Self.statusColumn, alignment: .leading)
            headerLabel("HARNESS")
                .frame(maxWidth: .infinity, alignment: .leading)
            headerLabel("LOGIN")
                .frame(width: Self.loginColumn, alignment: .leading)
            headerLabel("ACTIONS")
                .frame(width: Self.actionColumn, alignment: .trailing)
        }
        .padding(.vertical, 8)
    }

    private func headerLabel(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 10, weight: .semibold))
            .tracking(0.7)
            .foregroundStyle(Tokens.textMuted)
            .lineLimit(1)
    }

    private var hairline: some View {
        Rectangle()
            .fill(Tokens.borderGrouped)
            .frame(height: 1)
    }

    // MARK: One row, four cells, one baseline

    private func rowView(_ row: Row) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: Self.columnGap) {
            statusCell(row)
                .frame(width: Self.statusColumn, alignment: .leading)

            harnessCell(row)
                .frame(maxWidth: .infinity, alignment: .leading)

            loginCell(row)
                .frame(width: Self.loginColumn, alignment: .leading)

            actionCell(row)
                .frame(width: Self.actionColumn, alignment: .trailing)
        }
        .padding(.vertical, Self.rowPadding)
    }

    /// The leading column: a dot and whether the CLI is on the host.
    private func statusCell(_ row: Row) -> some View {
        HStack(spacing: 6) {
            Circle()
                .fill(row.driver.installed ? Tokens.success : Tokens.textDim)
                .frame(width: 7, height: 7)
            Text(row.driver.installed ? "installed" : "not installed")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(row.driver.installed ? Tokens.textMuted : Tokens.textDim)
                .lineLimit(1)
        }
    }

    /// Name, credential path, and — for a harness that cannot take a login — the reason, clamped to
    /// two lines inside the text column rather than wrapped across the panel.
    private func harnessCell(_ row: Row) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.driver.displayName)
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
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
            if let sentence = note(for: row) {
                Text(sentence)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: Self.noteMaxWidth, alignment: .leading)
            }
        }
    }

    /// The account a login belongs to: the provider id the CLI stored, and the owner's label only
    /// when it says something the id does not. Drawn once, above its mask — the old row printed
    /// `opencode-go ••••qsYb opencode-go`, because the label the CLI wrote *was* the id.
    static func accountLine(driver: ProviderDriver, credential: ProviderCredential) -> String {
        if let label = credential.label,
           !label.isEmpty,
           label != credential.provider,
           label != driver.displayName,
           label != driver.driver {
            return "\(credential.provider) · \(label)"
        }
        return credential.provider
    }

    /// The login column: the account over its mask, both inside the one fixed stop, so a mask can
    /// never float between the name and the buttons.
    @ViewBuilder
    private func loginCell(_ row: Row) -> some View {
        if let credential = row.credential {
            VStack(alignment: .leading, spacing: 1) {
                Text(Self.accountLine(driver: row.driver, credential: credential))
                    .font(TypeScale.font(TypeScale.caption, weight: .medium))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                // The mask is the only form of the key this app ever holds.
                Text(credential.mask)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)
                if row.extraLogins > 0 {
                    Text("+\(row.extraLogins) more")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .lineLimit(1)
                }
            }
        } else if row.driver.supported {
            Text("No login")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .lineLimit(1)
        } else {
            Text("—")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .lineLimit(1)
        }
    }

    /// The verbs, derived from what the row holds: **Sign in** alone when there is no login,
    /// **Replace** and a destructive **Remove** when there is one, and nothing at all for a harness
    /// that cannot take a login — its own row says why instead.
    @ViewBuilder
    private func actionCell(_ row: Row) -> some View {
        if let credential = row.credential {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Button("Replace") { sheetDriver = row.driver }
                    .controlSize(.small)
                    .disabled(removing != nil)
                    .duneFocusQuiet()
                RemoveAction(title: removing == credential.provider ? "Removing" : "Remove",
                             enabled: removing == nil) {
                    Task { await remove(driver: row.driver, credential: credential) }
                }
            }
        } else if row.driver.supported {
            Button("Sign in") { sheetDriver = row.driver }
                .controlSize(.small)
                .buttonStyle(.borderedProminent)
                .tint(Tokens.accent)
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

    /// The pane's one host-wide fact: below the last row, behind the hairline that closes it.
    ///
    /// It is a footer of the table, not a cell of a row and not a `Section` footer. Indented under
    /// the last harness it read as that harness's explanation (`omp`'s, in the report), and a
    /// grouped section footer spans the whole row, which printed the paragraph under the buttons
    /// and the masks — three unrelated columns across the middle of one sentence.
    private var footerNote: some View {
        Text("One login per harness for this whole host — the single `opencode` account every bot "
             + "uses. It is written owner-only where the CLI reads it and never shown again: this "
             + "list only ever has a mask.")
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.textDim)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: Self.noteMaxWidth, alignment: .leading)
            .padding(.top, 14)
            .padding(.bottom, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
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

/// A destructive verb that shares a baseline with its neighbours.
///
/// `Button(role: .destructive)` in a bordered style draws a full-weight control beside **Replace**,
/// and the two then read as a choice of equals. This one is text: red at rest, on a soft red wash
/// under the pointer, and quiet to the keyboard like every other control in the window.
private struct RemoveAction: View {
    let title: String
    let enabled: Bool
    let action: () -> Void

    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(TypeScale.font(TypeScale.caption, weight: .medium))
                .foregroundStyle(enabled ? Tokens.danger : Tokens.textDim)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(hovering ? Tokens.dangerSoft : Color.clear,
                            in: RoundedRectangle(cornerRadius: 6))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .disabled(!enabled)
        .duneFocusQuiet()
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
