import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The host's three harnesses — `opencode`, `omp`, `codex` — and the login each one holds, from the Mac.
///
/// This is not inside a bot's settings, because the credential is not a bot's: `opencode` has **one**
/// API login on this machine and every bot that runs `opencode` uses it. The pane lists what the host
/// holds, lets the owner sign a harness in, replace that login, or remove it.
///
/// It is drawn as a **table**, because its facts are columns: `STATUS · HARNESS · LOGIN · ACTIONS` in
/// one header row, one row per harness under it, a hairline between rows. The table arrived on
/// 2026-12-01 (before it was a stack of `HStack`s with no header and no rules); the three-state
/// LOGIN column arrived with the harness contract — `GET /v1/providers` answers a `login` object per
/// driver, so a row can say *not signed in*, *waiting for you* (with the URL or code and a copy
/// button) or *signed in as X*, instead of only "a mask exists or nothing does".
///
/// While any row is pending the pane polls, so a flow the owner is approving in a browser flips this
/// table to "Signed in as …" on its own — no manual refresh, and no second sheet to reopen.
///
/// The value the owner types exists in exactly one place — the `SecureField` in
/// [`ProviderSignInSheet`] — and it is cleared the moment it is sent. Nothing here stores it, logs
/// it, puts it in a notification, or draws it after the save; the only form of a key this file can
/// print is the mask the host answered with.
struct ProvidersSettingsTab: View {
    @ObservedObject var store: WorkspaceStore

    // MARK: The table's stops

    /// One set of stops for the header and every row, so a column is a column and not a diagonal.
    /// Status is the dot and its word; login holds the state — an account, a waiting code, or "Not
    /// signed in"; actions holds **Replace** and **Remove**, or **Sign in** alone. A number that
    /// moves here moves the header with it.
    private static let statusColumn: CGFloat = 78
    private static let loginColumn: CGFloat = 176
    private static let actionColumn: CGFloat = 208
    private static let columnGap: CGFloat = 10

    /// The pane's one inset — the same 20 pt `Integrations`, `Vault` and `Appearance` draw at
    /// (`Geometry.settingsPaneInset`), so switching panes never shifts the text sideways.
    private static let panelInset: CGFloat = Geometry.settingsPaneInset
    /// Room under the window's title bar, above the header row.
    private static let topInset: CGFloat = 18
    /// Room above and below every row's text, so a hairline never touches type.
    private static let rowPadding: CGFloat = 11
    /// The measure for anything that is a sentence rather than a cell: past ~460 pt one line of
    /// explanation runs the panel's whole width and stops being readable.
    private static let noteMaxWidth: CGFloat = 460
    /// How often a pending row asks the host again. Two seconds is the pace of a browser approval —
    /// fast enough to feel like the app noticed, slow enough to be nothing on the host.
    private static let pollInterval: UInt64 = 2_000_000_000

    @State private var drivers: [ProviderDriver] = []
    @State private var failure: String?
    @State private var sheetDriver: ProviderDriver?
    @State private var removing: String?
    @State private var loaded = false

    private var model: AppModel { store.model }

    /// One harness, one row.
    private struct Row: Identifiable {
        /// The row's place in the table: the wash on every other row is drawn from it.
        let index: Int
        let driver: ProviderDriver
        var id: String { driver.driver }

        /// Whether this row is the one that prints the harness's name — and so the one that may
        /// carry the harness's own sentence underneath it.
        ///
        /// One row per harness is the table's shape now that the LOGIN column holds the state, so
        /// every row carries the name. The guard in `note(for:)` stays because the sentence belongs
        /// to the harness and not to a credential: a table that ever splits one harness across rows
        /// again — as it did when it drew one row per stored mask — must not repeat it.
        var carriesName: Bool { true }
    }

    private var rows: [Row] {
        drivers.enumerated().map { index, driver in Row(index: index, driver: driver) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Harness logins")
                .font(TypeScale.font(TypeScale.lg, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .padding(.bottom, 10)

            if drivers.isEmpty {
                Text(loaded ? "This host reported no harnesses." : "Reading the host's harnesses…")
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
                                // A wash on every other row: it is what makes three two-line rows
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
                    .accessibilityIdentifier("providersFailure")
            }

            // The version board's own read, in one line when it failed — and no numbers, because
            // there are none to stand behind. An observing subview, because this pane's body
            // follows the store and the board is the model's.
            HarnessBoardNote(model: store.model)
        }
        // The one padding container: every cell, every divider and the footer are inset by this,
        // and nothing inside adds a horizontal inset of its own.
        .padding(.horizontal, Self.panelInset)
        .padding(.top, Self.topInset)
        .padding(.bottom, Self.panelInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Tokens.canvas)
        .task { await reload() }
        // The version board is its own read; the logins route does not carry a version. Asking on
        // arrival keeps a row that was updated on another device honest the moment it is opened.
        .task { await store.model.refreshHarnesses() }
        // A job's id survives this pane; the polling does not. A window nobody has open should not
        // keep a host answering — and reopening asks again, which the host answers with its own
        // registration of a job still running.
        .onDisappear { store.model.stopHarnessUpdatePolls() }
        // The pending row keeps asking until it is not pending — and the loop is restarted whenever
        // a state changes, so a flow that finishes while this pane is open is seen here first.
        .task(id: stateSignature) { await pollWhilePending() }
        .sheet(item: $sheetDriver) { driver in
            ProviderSignInSheet(model: model, driver: driver) {
                await reload()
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
        .accessibilityIdentifier("harnessRow.\(row.driver.driver)")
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

    /// Name, what the harness says about itself, and — for a harness that cannot take a login — the
    /// reason, clamped to two lines inside the text column rather than wrapped across the panel.
    private func harnessCell(_ row: Row) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(row.driver.displayName)
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .lineLimit(1)
                .truncationMode(.middle)
            if let detail = detailLine(row.driver) {
                Text(detail)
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

            // What the host says the binary is, and what it says about moving it on. A row that
            // the board does not list draws nothing here: an older host never lashes a guessed
            // version onto a harness it did not describe.
            HarnessVersionCell(model: store.model, driver: row.driver.driver)
        }
    }

    /// `transport` when the host sent it, else the credential path an operator asks for next. The
    /// version is **not** repeated here: `HarnessVersionCell` below is its one line, and printing
    /// `vopencode v2.4.3 · acp` above `v2.4.3 · image 2.4.3` was the same fact twice, the first
    /// time glued to a raw line that already carried the tool's name.
    private func detailLine(_ driver: ProviderDriver) -> String? {
        if let transport = driver.transport { return transport }
        return driver.path.isEmpty ? nil : driver.path
    }

    /// The account a login belongs to: the provider id the CLI stored, and the owner's label only
    /// when it says something the id does not.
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

    /// The login column: the row's **true state**, in one of three shapes.
    ///
    /// * **signed in** — the host's account sentence; an older host's mask list underneath, because
    ///   that is all it ever answered;
    /// * **waiting for you** — the code (short) or the URL, with the copy button beside it, because
    ///   the owner's next move is somewhere else and retyping a code is how they get it wrong;
    /// * **not signed in** — plainly, so the ACTION column's **Sign in** has something to answer.
    @ViewBuilder
    private func loginCell(_ row: Row) -> some View {
        if row.driver.login.isReady {
            VStack(alignment: .leading, spacing: 1) {
                Text(row.driver.login.summary)
                    .font(TypeScale.font(TypeScale.caption, weight: .medium))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                // Against the older host shape there is no account, only masks — and a mask is the
                // only form of the key this app ever holds.
                if let credential = row.driver.credentials.first {
                    Text(Self.accountLine(driver: row.driver, credential: credential))
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Text(credential.mask)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                } else if let provider = keyedProvider(row.driver) {
                    Text(provider)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                }
            }
        } else if row.driver.login.isPending {
            VStack(alignment: .leading, spacing: 1) {
                Text(row.driver.login.summary)
                    .font(TypeScale.font(TypeScale.caption, weight: .medium))
                    .foregroundStyle(Tokens.warning)
                    .lineLimit(1)
                pendingDetail(row.driver)
            }
        } else if row.driver.supported {
            Text("Not signed in")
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

    /// A waiting flow's one thing to carry: the code when the host gave one, else the URL.
    @ViewBuilder
    private func pendingDetail(_ driver: ProviderDriver) -> some View {
        if let code = driver.login.setup?.code {
            HarnessSetupLine(label: "code", value: code, monospaced: true)
        } else if let url = driver.login.setup?.url {
            HarnessSetupLine(label: "link", value: url)
        } else {
            Text("Finish it in the harness")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .lineLimit(1)
        }
    }

    /// The provider a ready picker login is for, when the host names one with a key.
    private func keyedProvider(_ driver: ProviderDriver) -> String? {
        driver.login.setup?.providers.first(where: { $0.hasKey })?.id
    }

    /// The verbs, derived from what the row holds: **Sign in** alone when there is no login,
    /// **Replace** and a destructive **Remove** when there is one, **Continue** and **Cancel** while
    /// a flow waits, and nothing at all for a harness that cannot take a login — its own row says
    /// why instead.
    @ViewBuilder
    private func actionCell(_ row: Row) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            // The version verb comes first: it is about the binary, and the rest are about a login.
            HarnessUpdateButton(model: store.model, driver: row.driver.driver)
            loginActions(row)
        }
    }

    @ViewBuilder
    private func loginActions(_ row: Row) -> some View {
        if row.driver.login.isPending {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Button("Continue") { sheetDriver = row.driver }
                    .controlSize(.small)
                    .duneFocusQuiet()
                Button(removing == row.driver.driver ? "Cancelling" : "Cancel") {
                    Task { await cancel(driver: row.driver) }
                }
                .controlSize(.small)
                .disabled(removing != nil)
                .duneFocusQuiet()
            }
        } else if row.driver.hasLogin {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Button("Replace") { sheetDriver = row.driver }
                    .controlSize(.small)
                    .disabled(removing != nil)
                    .duneFocusQuiet()
                RemoveAction(title: removing == row.driver.driver ? "Removing" : "Remove",
                             enabled: removing == nil) {
                    Task { await remove(driver: row.driver) }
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
        // The host's own words first: the file it really reads, whether that file is there, and the
        // command to run. This is the sentence the owner needs, and the host is the only place that
        // knows it for a harness that keeps its logins outside a credential file.
        let lines = row.driver.lines
        if !lines.isEmpty { return lines.joined(separator: " ") }
        // An older host sends no `lines`. It still told us whether it can write a login at all: a
        // harness that reads a config file this build cannot write says so in its own words, and one
        // that can take a login but did not explain is honest that the host was silent.
        guard !row.driver.supported else {
            return "This host did not say how this harness takes a login."
        }
        return "This harness reads its own config file, so there is no login to give it from here. "
            + "Configure it with its own CLI on the host."
    }

    /// The pane's one host-wide fact: below the last row, behind the hairline that closes it.
    private var footerNote: some View {
        Text("One login per harness for this whole host — the single `opencode` account every bot "
             + "uses. A key is written owner-only where the CLI reads it and never shown again: this "
             + "list only ever has the host's mask.")
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.textDim)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: Self.noteMaxWidth, alignment: .leading)
            .padding(.top, 14)
            .padding(.bottom, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: Reading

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

    /// A string that changes whenever a row's state does — the id of the polling task, so a state
    /// change restarts the loop instead of leaving a stale one asleep.
    private var stateSignature: String {
        drivers.map { "\($0.driver):\($0.login.state.rawValue)" }.joined(separator: ",")
    }

    /// Ask the host again every couple of seconds while any row waits.
    ///
    /// A `chatgpt` flow finishes on somebody else's web page; the only way this table can say so
    /// without a refresh button is to keep asking. It stops the moment nothing is pending, and it is
    /// cancelled with the view.
    private func pollWhilePending() async {
        while !Task.isCancelled, drivers.contains(where: { $0.login.isPending }) {
            try? await Task.sleep(nanoseconds: Self.pollInterval)
            if Task.isCancelled { return }
            await reload()
        }
    }

    private func remove(driver: ProviderDriver) async {
        removing = driver.driver
        defer { removing = nil }
        let keyed = driver.login.setup?.providers.filter(\.hasKey).map(\.id) ?? []
        let legacy = driver.credentials.map(\.provider)
        // A `chatgpt` login's key is the `chatgpt` provider the host named in its setup, so removing
        // it is the same DELETE with that one id rather than a route of its own.
        let fallback: [String] = driver.login.setup?.kind == .chatgpt ? ["chatgpt"] : legacy
        let targets = keyed.isEmpty ? fallback : keyed
        guard !targets.isEmpty else {
            failure = "This host did not say which provider holds \(driver.displayName)'s login, so "
                + "there is nothing to remove from here."
            return
        }
        do {
            for provider in targets {
                _ = try await model.deleteHarnessProviderKey(driver: driver.driver, provider: provider)
            }
            await reload()
        } catch {
            failure = Self.sentence(for: error)
        }
    }

    private func cancel(driver: ProviderDriver) async {
        removing = driver.driver
        defer { removing = nil }
        do {
            try await model.cancelHarnessLogin(driver: driver.driver)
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
        // The host's own sentence, verbatim: a refusal is written for the person, and a rewrite here
        // would hide which rule it was.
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

/// The sign-in sheet, which is **one sheet for three flows**.
///
/// The host names the shape (`login.setup.kind`), and this draws it:
///
/// * **chatgpt** (Codex) — a **Start sign-in** button; the host answers a URL and a code, which is
///   shown with a copy button; the sheet then polls `GET /v1/providers/:id/login/:login_id` every
///   two seconds and flips to *signed in* on its own when the browser approval lands. Closing the
///   sheet while it waits cancels the flow on the host.
/// * **provider-picker** (`opencode`, `omp`) — a picker of the providers this driver knows, a field
///   for another id, and one masked field for the key. The key is written with
///   `PUT /v1/providers/:id/providers/:provider` (write-only) and the host's mask is echoed back —
///   never the key, and never a mask this app composed.
/// * **config-file** — no form at all: the harness reads a file this build cannot write, and the
///   sheet says to configure it with its own CLI instead of offering a field that would go nowhere.
///
/// The typed value lives in `@State key` for as long as it takes to send, and is emptied on the way
/// out — success or failure — so a field left behind cannot be re-read off the screen.
struct ProviderSignInSheet: View {
    let model: AppModel
    let driver: ProviderDriver
    let onChanged: () async -> Void

    @Environment(\.dismiss) private var dismiss

    @State private var provider: String = ""
    @State private var otherProvider = ""
    @State private var key = ""
    @State private var busy = false
    @State private var failure: String?
    @State private var write: HarnessProviderWrite?
    @State private var ticket: HarnessLoginTicket?
    @State private var state: HarnessLoginState
    @State private var account: String?
    @State private var waiting = false

    init(model: AppModel, driver: ProviderDriver, onChanged: @escaping () async -> Void) {
        self.model = model
        self.driver = driver
        self.onChanged = onChanged
        let choices = driver.login.setup?.providers ?? []
        _provider = State(initialValue: choices.first?.id ?? "")
        _state = State(initialValue: driver.login.state)
        _account = State(initialValue: driver.login.account)
    }

    /// The flow the host named — and, when it named none (an older host answered no `login` at all),
    /// what this build knows about that driver's sign-in rather than a guess.
    private var setupKind: HarnessLoginSetupKind {
        driver.login.setup?.kind ?? HarnessContract.kind(for: driver.driver) ?? .configFile
    }

    private var typedProvider: String {
        ProviderCatalog.chosen(picked: provider, typed: otherProvider)
    }

    private var choices: [HarnessProviderChoice] {
        let listed = driver.login.setup?.providers ?? []
        if !listed.isEmpty { return listed }
        return ProviderCatalog.common.map { HarnessProviderChoice(id: $0) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: "lock.shield")
                    .foregroundStyle(Tokens.accent)
                Text("\(driver.displayName) sign-in for this host")
                    .font(.headline)
                Spacer()
            }
            Text("Every bot that runs \(driver.displayName) on this host uses this one login.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)

            switch setupKind {
            case .chatgpt:
                chatGPTFlow
            case .providerPicker:
                providerFlow
            case .configFile:
                configFlow
            }

            if let failure {
                Text(failure)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.danger)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("signInFailure")
            }

            HStack {
                Text(driver.path.isEmpty ? "" : "Written owner-only to \(driver.path)")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textDim)
                    .lineLimit(2)
                Spacer()
                Button("Close") { close() }
                    .keyboardShortcut(.cancelAction)
                    .duneFocusQuiet()
            }
        }
        .padding(20)
        .frame(width: 460)
        // Resumed from a flow this app did not start (started on the phone, say): ask the host what
        // it holds until the row stops saying otherwise.
        .task { await resumeIfWaiting() }
    }

    // MARK: Codex — a browser page and a code

    @ViewBuilder
    private var chatGPTFlow: some View {
        if state == .ready {
            Text(account.map { "Signed in as \($0)" } ?? "Signed in")
                .font(TypeScale.font(TypeScale.caption, weight: .medium))
                .foregroundStyle(Tokens.accent)
            Text("This host already holds a ChatGPT login for \(driver.displayName). Signing in again "
                 + "replaces it; every bot that runs this harness picks the new one up on its next turn.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(busy ? "Starting" : "Sign in again") { Task { await start() } }
                    .disabled(busy)
                    .duneFocusQuiet()
            }
        } else if let ticket {
            VStack(alignment: .leading, spacing: 6) {
                Text(ticket.instructions ?? driver.login.setup?.instructions
                     ?? "Open the page below and enter the code. This window will notice when it is done.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                if let url = ticket.url ?? driver.login.setup?.url {
                    HarnessSetupLine(label: "URL", value: url)
                }
                if let code = ticket.code ?? driver.login.setup?.code {
                    HarnessSetupLine(label: "Code", value: code, monospaced: true)
                }
                HStack(spacing: 8) {
                    if waiting { ProgressView().controlSize(.small) }
                    Text(waiting ? "Waiting for you — nothing to press here." : "Not finished yet.")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            }
            HStack {
                Spacer()
                Button("Cancel sign-in") { Task { await cancel() } }
                    .disabled(busy)
                    .duneFocusQuiet()
            }
        } else {
            Text(driver.login.setup?.instructions
                 ?? "Sign in with the ChatGPT account this host's \(driver.displayName) uses. The host "
                 + "opens its own page; the code it prints goes there, not here.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(busy ? "Starting" : "Start sign-in") { Task { await start() } }
                    .disabled(busy)
                    .keyboardShortcut(.defaultAction)
                    .duneFocusQuiet()
            }
        }
    }

    // MARK: opencode and omp — a provider and one key

    @ViewBuilder
    private var providerFlow: some View {
        if let write {
            Text("Saved — \(write.provider)")
                .font(TypeScale.font(TypeScale.caption, weight: .medium))
                .foregroundStyle(Tokens.accent)
            // The only form of the key that reaches this app: the mask the host wrote.
            Text("\(write.provider) · \(write.mask)")
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(Tokens.textMuted)
                .accessibilityIdentifier("savedMask")
            Text("Every bot that runs \(driver.displayName) uses it from its next turn. The key is not "
                 + "kept anywhere in this app.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
            HStack {
                Spacer()
                Button("Done") { close() }
                    .keyboardShortcut(.defaultAction)
                    .duneFocusQuiet()
            }
        } else {
            Picker("Provider", selection: $provider) {
                ForEach(choices) { choice in
                    Text(choice.hasKey ? "\(choice.label) — key stored" : choice.label)
                        .tag(choice.id)
                }
            }
            .duneFocusQuiet()
            TextField("Or another provider id", text: $otherProvider)
                .textFieldStyle(.roundedBorder)
                .autocorrectionDisabled()
            // The only place the key is typed. Masked by the platform, never echoed back.
            SecureField("API key", text: $key)
                .textFieldStyle(.roundedBorder)
                .accessibilityIdentifier("harnessKeyField")
            HStack {
                Spacer()
                Button(busy ? "Saving" : "Save key") { Task { await save() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(busy || key.isEmpty || typedProvider.isEmpty)
                    .duneFocusQuiet()
            }
        }
    }

    // MARK: A harness with no app login

    @ViewBuilder
    private var configFlow: some View {
        Text(driver.login.setup?.instructions
             ?? "\(driver.displayName) reads its own config file, which this app does not write. "
             + "Configure it with its own CLI on the host; its login is not something an app can set.")
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.textSecondary)
            .fixedSize(horizontal: false, vertical: true)
    }

    // MARK: Doing it

    private func save() async {
        busy = true
        failure = nil
        let typed = key
        do {
            write = try await model.setHarnessProviderKey(driver: driver.driver,
                                                          provider: typedProvider,
                                                          key: typed)
            await onChanged()
        } catch {
            failure = ProvidersSettingsTab.sentence(for: error)
        }
        // Emptied on the way out, success or failure.
        key = ""
        busy = false
    }

    private func start() async {
        busy = true
        failure = nil
        do {
            let started = try await model.startHarnessLogin(driver: driver.driver)
            ticket = started
            await onChanged()
            await poll(loginID: started.loginID)
        } catch {
            failure = ProvidersSettingsTab.sentence(for: error)
        }
        busy = false
    }

    /// Ask the host how the flow is going, every two seconds, until it is done or the sheet closes.
    private func poll(loginID: String) async {
        waiting = true
        defer { waiting = false }
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            if Task.isCancelled { return }
            do {
                let status = try await model.harnessLoginStatus(driver: driver.driver,
                                                                loginID: loginID)
                state = status.state
                account = status.account
                if status.isReady {
                    ticket = nil
                    await onChanged()
                    return
                }
                if status.state == .none {
                    ticket = nil
                    if let detail = status.detail { failure = detail }
                    await onChanged()
                    return
                }
            } catch {
                failure = ProvidersSettingsTab.sentence(for: error)
                return
            }
        }
    }

    /// A flow this app did not start has no `login_id` here, so the sheet asks the driver list
    /// instead of the status route: the same answer, without an id it was never given.
    private func resumeIfWaiting() async {
        guard driver.login.isPending else { return }
        waiting = true
        defer { waiting = false }
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            if Task.isCancelled { return }
            guard let fresh = try? await model.providerCredentials(),
                  let row = fresh.first(where: { $0.driver == driver.driver })
            else { continue }
            state = row.login.state
            account = row.login.account
            if row.login.state != .pending {
                await onChanged()
                return
            }
        }
    }

    private func cancel() async {
        busy = true
        defer { busy = false }
        do {
            try await model.cancelHarnessLogin(driver: driver.driver)
        } catch {
            failure = ProvidersSettingsTab.sentence(for: error)
        }
        ticket = nil
        await onChanged()
    }

    /// Closing a sheet that is still waiting is a cancel: a flow nobody is watching should not stay
    /// pending on the host.
    private func close() {
        let stillWaiting = ticket != nil
        dismiss()
        guard stillWaiting else { return }
        Task { try? await model.cancelHarnessLogin(driver: driver.driver) }
    }
}

// MARK: - The version board, one row at a time

/// One harness's version facts, under its name: what the binary says it is, how that stands against
/// the pin the image was built with, and what this row is doing about an update.
///
/// **Observes the model, not the store.** The board and the update states are the model's, and the
/// store does not forward its model's changes — a cell reading them through the store would draw
/// its first answer and never the install that followed. A harness the board does not list (an
/// older host) draws nothing: no invented version, ever.
private struct HarnessVersionCell: View {
    @ObservedObject var model: AppModel
    let driver: String

    /// The measure for a sentence under a name: past ~460 pt one line runs the panel's whole width
    /// and stops being readable.
    private static let measure: CGFloat = 460

    @ViewBuilder
    var body: some View {
        if let harness = boardRow {
            VStack(alignment: .leading, spacing: 2) {
                Text(versionLine(harness))
                    .font(.system(.caption2, design: .monospaced))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)

                statusLine(harness)

                // A driver the image bakes has no npm package to install, and — only when it is
                // actually behind — the row says where it comes from rather than leaving a missing
                // button unexplained. In step, there is nothing to explain.
                if harness.hasUpdate, let sentence = harness.notUpdatableSentence {
                    Text(sentence)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: Self.measure, alignment: .leading)
                }

                updateLine
            }
            .padding(.top, 2)
            .accessibilityIdentifier("harnessVersion.\(driver)")
        }
    }

    private var boardRow: HostHarness? {
        model.harnessBoard.first { $0.id == driver }
    }

    /// `v2.4.3 · image 2.4.3` — the host's normalised number first, the image's pin beside it only
    /// when the image published one. The number already carries its single `v`; the raw
    /// `--version` line never gets one bolted on.
    private func versionLine(_ harness: HostHarness) -> String {
        var parts: [String] = [harness.installedVersion]
        if let built = harness.builtVersion { parts.append("image \(built)") }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder
    private func statusLine(_ harness: HostHarness) -> some View {
        if harness.hasUpdate {
            HStack(spacing: 4) {
                Image(systemName: "arrow.up.circle.fill")
                    .font(.system(size: 9))
                Text("Update available")
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
            }
            .foregroundStyle(Tokens.warning)
            .accessibilityIdentifier("harnessUpdateAvailable.\(driver)")
        } else if harness.isUpToDate {
            Text("Up to date")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.success)
        } else {
            // `update_available` was null: the image published no pin. Unknown, not up to date.
            Text("No image version to compare against")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
        }
    }

    /// The update itself, in place of the button that started it: progress while it runs, the two
    /// versions when it lands, the host's own sentence when it is refused.
    @ViewBuilder
    private var updateLine: some View {
        let state = model.harnessUpdate(for: driver)
        switch state {
        case .idle:
            EmptyView()
        case .running(let progress):
            HStack(spacing: 5) {
                ProgressView()
                    .controlSize(.small)
                Text(progress.line)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(1)
            }
            .accessibilityIdentifier("harnessUpdateRunning.\(driver)")
        case .done:
            Text(state.finishedSentence ?? "Updated.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.success)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("harnessUpdateDone.\(driver)")
        case .refused(let sentence):
            // The host's sentence, verbatim. A status code here would be a puzzle, not an answer.
            Text(sentence)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.danger)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("harnessUpdateRefused.\(driver)")
        }
    }
}

/// The row's one version verb. Drawn only where the host says it can install a package for this
/// driver — a button that exists to be refused is a worse answer than the sentence beside it.
private struct HarnessUpdateButton: View {
    @ObservedObject var model: AppModel
    let driver: String

    var body: some View {
        if draws {
            Button {
                Task { await model.startHarnessUpdate(driver: driver) }
            } label: {
                Text(running ? "Updating" : "Update")
            }
            .controlSize(.small)
            .buttonStyle(.borderedProminent)
            .tint(Tokens.accent)
            .disabled(running)
            .duneFocusQuiet()
            .accessibilityIdentifier("harnessUpdateButton.\(driver)")
        }
    }

    /// `updatable`, `hasUpdate` and no dismiss in flight — the three facts that decide the button,
    /// in one place so the drawn control and the refused press cannot disagree.
    private var draws: Bool {
        guard let harness = model.harnessBoard.first(where: { $0.id == driver }) else { return false }
        return harness.hasUpdate && harness.updatable
    }

    private var running: Bool {
        model.harnessUpdate(for: driver).isRunning
    }
}

/// One line when the version board could not be read — and nothing else.
///
/// A failed read must not look like a set of harnesses with no versions: the sentence names the
/// reason (an older host, a refused route, no host at all), and no number is drawn beside it.
private struct HarnessBoardNote: View {
    @ObservedObject var model: AppModel

    var body: some View {
        if let sentence = model.harnessBoardError {
            Text(sentence)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 10)
                .accessibilityIdentifier("harnessBoardFailure")
        }
    }
}
