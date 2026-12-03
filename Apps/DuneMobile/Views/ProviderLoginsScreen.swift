import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The host's three harnesses — `opencode`, `omp`, `codex` — and each one's login, on the phone.
///
/// The same one-login-per-harness rule as the Mac pane: `opencode` has one API login on this machine
/// and every bot that runs it uses that one, so this is a host-level screen reached from Settings —
/// not a row inside a bot, because the login is not a bot's.
///
/// Three rows, and each row's LOGIN line is its **true state**: *not signed in*, *waiting for you*
/// (with the URL or code and a copy button), or *signed in as X*. The actions are derived from that
/// state — **Sign in**, **Replace** and **Remove**, or **Continue** and **Cancel** while a flow waits
/// — and the screen polls while anything is pending, so an approval made in the browser flips the row
/// without a pull-to-refresh.
///
/// The sheet is the repo's secure-entry pattern: a `SecureField`, a value that never reaches a log, a
/// chat message or a transcript, and a mask afterwards. A host that answers `404`/`405` (older than
/// these routes) is told so honestly rather than shown an error code.
struct ProviderLoginsScreen: View {
    @ObservedObject var model: AppModel

    @State private var drivers: [ProviderDriver] = []
    @State private var failure: String?
    @State private var sheetDriver: ProviderDriver?
    @State private var removing: String?
    @State private var loaded = false

    /// How often a waiting row asks the host again. The same pace as the Mac pane.
    private static let pollInterval: UInt64 = 2_000_000_000

    var body: some View {
        List {
            ForEach(drivers) { driver in
                rows(for: driver)
            }
            if let failure {
                Text(failure)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .listRowBackground(Tokens.surface)
                    .accessibilityIdentifier("providersFailure")
            }
            // The version board's own read: one line when it failed, and no numbers, because there
            // are none to stand behind.
            if let boardError = model.harnessBoardError {
                Text(boardError)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .listRowBackground(Tokens.surface)
                    .accessibilityIdentifier("harnessBoardFailure")
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .navigationTitle("Providers")
        .overlay {
            if drivers.isEmpty {
                Text(loaded ? "This host reported no harnesses." : "Reading the host's harnesses…")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }
        }
        .task { await reload() }
        // The version board is its own read: `GET /v1/providers` carries no version.
        .task { await model.refreshHarnesses() }
        // A job id survives this screen; its polling does not. Reopening asks the host again, which
        // names a job still running in its own sentence.
        .onDisappear { model.stopHarnessUpdatePolls() }
        .task(id: stateSignature) { await pollWhilePending() }
        .sheet(item: $sheetDriver) { driver in
            HarnessSignInSheet(model: model, driver: driver) {
                await reload()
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
                if let version = driver.version {
                    Text("v\(version)")
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundStyle(Tokens.textDim)
                }
                Spacer(minLength: 4)
                statusWord(driver)
            }

            if !driver.installed {
                Text("Not installed on this host")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textDim)
            }

            loginLine(driver)

            versionBlock(driver)

            actionLine(driver)
        }
        .listRowBackground(Tokens.surface)
        .padding(.vertical, 2)
        .accessibilityIdentifier("harnessRow.\(driver.driver)")
    }

    /// The status column's word, as a small pill rather than a dot: a phone row has no column grid,
    /// so the state has to be visible beside the name.
    @ViewBuilder
    private func statusWord(_ driver: ProviderDriver) -> some View {
        HStack(spacing: 5) {
            Circle()
                .fill(driver.installed ? Tokens.success : Tokens.textDim)
                .frame(width: 6, height: 6)
            Text(driver.login.summary)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(driver.login.isPending ? Tokens.warning : Tokens.textMuted)
                .lineLimit(1)
        }
    }

    /// The row's true state, in one of three shapes — and for a waiting flow, the thing to carry.
    @ViewBuilder
    private func loginLine(_ driver: ProviderDriver) -> some View {
        if driver.login.isReady {
            VStack(alignment: .leading, spacing: 2) {
                if let account = driver.login.account {
                    Text("Signed in as \(account)")
                        .font(TypeScale.font(TypeScale.caption, weight: .medium))
                        .foregroundStyle(Tokens.textSecondary)
                }
                // An older host answers masks and no state; a mask is the only form of the key this
                // app ever holds, and the only form it prints.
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
                    }
                }
                if let provider = driver.login.setup?.providers.first(where: { $0.hasKey })?.id,
                   driver.credentials.isEmpty {
                    Text(provider)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(Tokens.textMuted)
                }
            }
        } else if driver.login.isPending {
            VStack(alignment: .leading, spacing: 2) {
                Text("Waiting for you")
                    .font(TypeScale.font(TypeScale.caption, weight: .medium))
                    .foregroundStyle(Tokens.warning)
                if let code = driver.login.setup?.code {
                    HarnessSetupLine(label: "code", value: code, monospaced: true)
                } else if let url = driver.login.setup?.url {
                    HarnessSetupLine(label: "link", value: url)
                } else {
                    Text("Finish it in the harness")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                }
            }
        } else if !driver.supported {
            // The host's own sentences: the paths it reads, what is present, and the command — not
            // this app's guess at them (`credentials::auth_lines`), and not one sentence that has to
            // cover three harnesses. Fall back to the short form for a host that sent none.
            if driver.lines.isEmpty {
                Text("No app login: configure it with its own CLI on the host.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } else {
                ForEach(driver.lines, id: \.self) { line in
                    Text(line)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            }
        } else {
            Text("Not signed in")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
        }
    }

    /// The verbs, derived from the state — the same rule as the Mac table's ACTION column.
    @ViewBuilder
    private func actionLine(_ driver: ProviderDriver) -> some View {
        HStack(spacing: 10) {
            // The version verb first: it is about the binary, the rest are about a login. Drawn only
            // where the host says it can install a package for this driver.
            if let harness = harnessRow(driver), harness.hasUpdate, harness.updatable {
                Button(updateIsRunning(driver) ? "Updating" : "Update") {
                    Task { await model.startHarnessUpdate(driver: driver.driver) }
                }
                .buttonStyle(.borderless)
                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                .foregroundStyle(Tokens.accentText)
                .disabled(updateIsRunning(driver))
                .duneFocusQuiet()
                .accessibilityIdentifier("harnessUpdateButton.\(driver.driver)")
            }

            if driver.login.isPending {
                Button("Continue") { sheetDriver = driver }
                    .buttonStyle(.borderless)
                    .disabled(removing != nil)
                    .duneFocusQuiet()
                Button(removing == driver.driver ? "Cancelling…" : "Cancel") {
                    Task { await cancel(driver: driver) }
                }
                .buttonStyle(.borderless)
                .foregroundStyle(Tokens.textMuted)
                .disabled(removing != nil)
                .duneFocusQuiet()
            } else if driver.hasLogin {
                Button("Replace") { sheetDriver = driver }
                    .buttonStyle(.borderless)
                    .disabled(removing != nil)
                    .duneFocusQuiet()
                Button {
                    Task { await remove(driver: driver) }
                } label: {
                    Text(removing == driver.driver ? "Removing…" : "Remove")
                        .foregroundStyle(Tokens.danger)
                }
                .buttonStyle(.borderless)
                .disabled(removing != nil)
                .duneFocusQuiet()
            } else if driver.supported {
                Button("Sign in") { sheetDriver = driver }
                    .buttonStyle(.borderless)
                    .duneFocusQuiet()
            }
            Spacer(minLength: 0)
        }
    }

    // MARK: The version board

    /// What the host says this binary is, and whether the image's pin has moved past it — the same
    /// facts the Mac row draws, in the phone's two-line shape. A driver the board does not list
    /// (an older host) draws nothing, because nothing here may invent a version.
    @ViewBuilder
    private func versionBlock(_ driver: ProviderDriver) -> some View {
        if let harness = harnessRow(driver) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(versionLine(harness))
                        .font(.system(.caption2, design: .monospaced))
                        .foregroundStyle(Tokens.textDim)
                        .lineLimit(1)
                    if harness.hasUpdate {
                        HStack(spacing: 3) {
                            Image(systemName: "arrow.up.circle.fill")
                                .font(.system(size: 9))
                            Text("Update available")
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        }
                        .foregroundStyle(Tokens.warning)
                        .accessibilityIdentifier("harnessUpdateAvailable.\(driver.driver)")
                    } else if harness.isUpToDate {
                        Text("Up to date")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.success)
                    } else {
                        // `update_available` was null: the image published no pin. Unknown, not
                        // up to date.
                        Text("No image version to compare against")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textDim)
                    }
                    Spacer(minLength: 0)
                }

                if let sentence = harness.notUpdatableSentence {
                    Text(sentence)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                }

                updateLine(driver)
            }
            .accessibilityIdentifier("harnessVersion.\(driver.driver)")
        }
    }

    private func harnessRow(_ driver: ProviderDriver) -> HostHarness? {
        model.harnessBoard.first { $0.id == driver.driver }
    }

    private func updateIsRunning(_ driver: ProviderDriver) -> Bool {
        model.harnessUpdate(for: driver.driver).isRunning
    }

    /// `v0.4.1 · image 0.4.2`, with the image's pin only when it published one.
    private func versionLine(_ harness: HostHarness) -> String {
        var parts: [String] = [harness.version.map { "v\($0)" } ?? harness.installedVersion]
        if let built = harness.builtVersion { parts.append("image \(built)") }
        return parts.joined(separator: " · ")
    }

    /// The install, in place of the button that started it: progress while it runs, `from → to`
    /// when it lands, the host's own sentence when it is refused.
    @ViewBuilder
    private func updateLine(_ driver: ProviderDriver) -> some View {
        let state = model.harnessUpdate(for: driver.driver)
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
            }
            .accessibilityIdentifier("harnessUpdateRunning.\(driver.driver)")
        case .done:
            Text(state.finishedSentence ?? "Updated.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.success)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("harnessUpdateDone.\(driver.driver)")
        case .refused(let sentence):
            // The host's sentence, verbatim — a code here would be a puzzle, not an answer.
            Text(sentence)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.danger)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("harnessUpdateRefused.\(driver.driver)")
        }
    }

    // MARK: Reading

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

    /// A string that changes whenever a row's state does — the polling task's id, so a change
    /// restarts the loop rather than leaving a stale one asleep.
    private var stateSignature: String {
        drivers.map { "\($0.driver):\($0.login.state.rawValue)" }.joined(separator: ",")
    }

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
        let fallback: [String] = driver.login.setup?.kind == .chatgpt ? ["chatgpt"]
            : driver.credentials.map(\.provider)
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
            failure = ProviderCopy.sentence(for: error)
        }
    }

    private func cancel(driver: ProviderDriver) async {
        removing = driver.driver
        defer { removing = nil }
        do {
            try await model.cancelHarnessLogin(driver: driver.driver)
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

/// The phone's sign-in sheet: the same three flows as the Mac's, in a `Form`.
///
/// * **chatgpt** — start, carry the URL and code to the browser, and watch the status route until the
///   host says the login is ready; closing while it waits cancels it.
/// * **provider-picker** — a provider picker, a field for another id and one masked key field; the
///   host's mask comes back and the key is gone from this app.
/// * **config-file** — a sentence, not a form.
///
/// The value is in `@State key` only until it is sent, and is cleared on the way out of `save` —
/// success or failure. It is never assigned to anything the model or the transcript can see.
struct HarnessSignInSheet: View {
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
        NavigationStack {
            Form {
                Section {
                    switch setupKind {
                    case .chatgpt:
                        chatGPTFlow
                    case .providerPicker:
                        providerFlow
                    case .configFile:
                        configFlow
                    }
                } footer: {
                    Text("Every bot that runs \(driver.displayName) on this host uses this login.")
                        .font(TypeScale.font(TypeScale.caption))
                }

                if let failure {
                    Section {
                        Text(failure)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.danger)
                            .accessibilityIdentifier("signInFailure")
                    }
                }
            }
            .navigationTitle(reportTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Close") { close() }
                        .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    if showsSave {
                        Button(busy ? "Saving…" : "Save") { Task { await save() } }
                            .disabled(busy || key.isEmpty || typedProvider.isEmpty)
                            .duneFocusQuiet()
                    }
                }
            }
        }
        .task { await resumeIfWaiting() }
    }

    /// One rule for the Save verb: a picker flow, nothing written yet, and no flow waiting. A
    /// `chatgpt` sheet has no key to save, and a `config-file` harness has nowhere to write one.
    private var showsSave: Bool {
        guard write == nil, ticket == nil, state != .pending else { return false }
        return setupKind == .providerPicker
    }

    private var reportTitle: String {
        if write != nil { return "Saved" }
        return state == .ready ? "Signed in" : "Sign in"
    }

    // MARK: Codex

    @ViewBuilder
    private var chatGPTFlow: some View {
        if state == .ready {
            Text(account.map { "Signed in as \($0)" } ?? "Signed in")
                .font(TypeScale.font(TypeScale.md, weight: .medium))
            Text("Signing in again replaces this login; every bot that runs this harness picks the new "
                 + "one up on its next turn.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
            Button(busy ? "Starting…" : "Sign in again") { Task { await start() } }
                .disabled(busy)
                .duneFocusQuiet()
        } else if let ticket {
            if let url = ticket.url ?? driver.login.setup?.url {
                HarnessSetupLine(label: "URL", value: url)
            }
            if let code = ticket.code ?? driver.login.setup?.code {
                HarnessSetupLine(label: "Code", value: code, monospaced: true)
            }
            Text(ticket.instructions ?? driver.login.setup?.instructions
                 ?? "Enter the code on that page. This screen notices when the login finishes.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textSecondary)
            HStack(spacing: 8) {
                if waiting { ProgressView().controlSize(.small) }
                Text(waiting ? "Waiting for you…" : "Not finished yet.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }
            Button("Cancel sign-in") { Task { await cancel() } }
                .foregroundStyle(Tokens.danger)
                .disabled(busy)
                .duneFocusQuiet()
        } else {
            Text(driver.login.setup?.instructions
                 ?? "Sign in with the ChatGPT account this host's \(driver.displayName) uses.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textSecondary)
            Button(busy ? "Starting…" : "Start sign-in") { Task { await start() } }
                .disabled(busy)
                .duneFocusQuiet()
        }
    }

    // MARK: opencode and omp

    @ViewBuilder
    private var providerFlow: some View {
        if let write {
            Text("Saved — \(write.provider)")
                .font(TypeScale.font(TypeScale.md, weight: .medium))
            // The host's mask, echoed: never the key, and never a mask this app composed.
            Text("\(write.provider) · \(write.mask)")
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(Tokens.textMuted)
                .accessibilityIdentifier("savedMask")
            Text("Every bot that runs \(driver.displayName) uses it from its next turn.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
        } else {
            Picker("Provider", selection: $provider) {
                ForEach(choices) { choice in
                    Text(choice.hasKey ? "\(choice.label) — key stored" : choice.label)
                        .tag(choice.id)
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
                .accessibilityIdentifier("harnessKeyField")
        }
    }

    // MARK: config-file

    @ViewBuilder
    private var configFlow: some View {
        Text(driver.login.setup?.instructions
             ?? "\(driver.displayName) reads its own config file, which this app does not write. "
             + "Configure it with its own CLI on the host; its login is not something an app can set.")
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.textSecondary)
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
            failure = ProviderCopy.sentence(for: error)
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
            failure = ProviderCopy.sentence(for: error)
        }
        busy = false
    }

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
                failure = ProviderCopy.sentence(for: error)
                return
            }
        }
    }

    /// A flow this app did not start has no `login_id` here, so the driver list is what is asked.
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
            failure = ProviderCopy.sentence(for: error)
        }
        ticket = nil
        await onChanged()
    }

    /// Closing a sheet that is still waiting cancels the flow: nothing should stay pending for a
    /// person who has walked away.
    private func close() {
        let stillWaiting = ticket != nil
        dismiss()
        guard stillWaiting else { return }
        Task { try? await model.cancelHarnessLogin(driver: driver.driver) }
    }
}
