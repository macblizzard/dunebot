import AppKit
import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// Settings → Integrations: connect a Google account to this host through Composio.
///
/// A card per service, with the service's own mark, because a list of names is unreadable at a glance
/// when six of them are Google. The screen never sees a token: Connect asks the bridge for Composio's
/// hosted page, opens it in the browser, and then polls until the service reports connected — the tap
/// does not finish the job, and the card says so rather than pretending.
struct IntegrationsTab: View {
    @ObservedObject var store: WorkspaceStore

    @State private var state: IntegrationsState?
    @State private var busy: String?
    @State private var error: String?
    @State private var waiting: String?
    /// A name the owner is typing for a new account, per service — "work", "personal".
    @State private var naming: [String: String] = [:]
    /// The account being renamed, and what they are typing.
    @State private var renaming: String?
    @State private var renameText = ""
    /// The key-based service whose sheet is open, the inputs Composio asked for, and what the owner typed.
    @State private var keyService: IntegrationService?
    @State private var keyFields: [IntegrationKeyField] = []
    @State private var keyValues: [String: String] = [:]

    /// The two host-level keys this panel owns: what the host says about each, and what is being
    /// typed into an unset one. The typed value is never stored here after a save — the host answers
    /// with a mask, and the field is cleared.
    @State private var keys: [String: IntegrationKeyState] = [:]
    @State private var keyDrafts: [String: String] = [:]
    @State private var keyBusy: String?
    @State private var keyAnswer: String?

    private let columns = [GridItem(.adaptive(minimum: 232), spacing: 12)]

    /// The two keys, in the order the cards draw them.
    private struct KeyEntry: Identifiable {
        let name: String
        let title: String
        let icon: String
        let blurb: String
        var id: String { name }
    }

    private static let keyEntries = [
        KeyEntry(name: "composio", title: "Composio key", icon: "puzzlepiece.extension",
                 blurb: "One project key for this host — it powers the services below (Gmail, "
                      + "Calendar, Drive, Cloudflare, Vercel)."),
        KeyEntry(name: "tailscale", title: "Tailscale API key", icon: "network",
                 blurb: "Lets this host read and manage your tailnet's devices for the network "
                      + "features that come later. Stored now; nothing uses it yet."),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            header

            // The two keys the app itself can set. Above the services because a missing Composio
            // key is the reason they are all unavailable, and the fix belongs on this screen.
            keyGrid

            if let keyAnswer {
                notice(keyAnswer)
            }

            if let state, !state.configured {
                notice("No Composio key on this host yet — add one above, then press Refresh.")
            }

            // The grid scrolls; the header and the footer stay put. Twelve services at this card height do
            // not fit a settings window, and without a scroll view the first and last rows were simply
            // clipped — there was no ScrollView in this tab at all, on a screen the phone version already
            // had one on.
            ScrollView(.vertical) {
                if let state {
                    LazyVGrid(columns: columns, alignment: .leading, spacing: 12) {
                        ForEach(state.services) { service in
                            card(service, configured: state.configured)
                        }
                    }
                    .padding(.bottom, 2)
                } else {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Checking…").foregroundStyle(Tokens.textMuted)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 8)
                }
            }
            .frame(minHeight: 200)

            if let error {
                Text(error).font(.caption).foregroundStyle(.red)
            }

            HStack {
                Button("Refresh") { Task { await refresh() } }
                    .disabled(busy != nil)
                    .duneFocusQuiet()
                Spacer()
                if let state, state.services.contains(where: \.connected) {
                    Text("Connections are held by Composio, never by this app.")
                        .font(.caption2)
                        .foregroundStyle(Tokens.textMuted)
                }
            }
        }
        .padding(Geometry.settingsPaneInset)
        .frame(minWidth: 560, alignment: .leading)
        .task {
            await refresh()
            await loadKeys()
        }
        .sheet(item: $keyService) { service in
            keySheet(service)
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Integrations")
                .font(.title3.weight(.semibold))
            Text("Let your bots read and act in your own accounts. The connection is made on Composio's page — "
                 + "this app and your bots never see a password or a token.")
                .font(.callout)
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - The two keys

    /// The two host-level keys, each a card: a secure field while unset, the host's mask and a
    /// Remove once set. Nothing typed here is kept by the app — the host answers with a mask, and
    /// that answer is what the card redraws from.
    private var keyGrid: some View {
        LazyVGrid(columns: columns, alignment: .leading, spacing: 12) {
            ForEach(Self.keyEntries) { entry in
                keyCard(entry)
            }
        }
    }

    private func keyCard(_ entry: KeyEntry) -> some View {
        let state = keys[entry.name]
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: entry.icon)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Tokens.textSecondary)
                Text(entry.title)
                    .font(.body.weight(.medium))
                    .lineLimit(1)
                Spacer(minLength: 0)
                if let state, state.configured {
                    Text(state.mask ?? "••••")
                        .font(Tokens.mono)
                        .foregroundStyle(Tokens.textMuted)
                }
            }

            Text(entry.blurb)
                .font(.caption)
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            if let state, state.configured {
                Text(state.sourceSentence)
                    .font(.caption2)
                    .foregroundStyle(Tokens.textMuted)
                HStack(spacing: 8) {
                    Text(state.path)
                        .font(.caption2)
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 4)
                    Button("Remove") { Task { await removeKey(entry) } }
                        .buttonStyle(.link)
                        .font(.caption2)
                        .disabled(keyBusy != nil)
                        .duneFocusQuiet()
                }
            } else {
                SecureField("Paste the key", text: Binding(
                    get: { keyDrafts[entry.name] ?? "" },
                    set: { keyDrafts[entry.name] = $0 }
                ))
                .textFieldStyle(.roundedBorder)
                .font(.caption)
                .onSubmit { Task { await saveKey(entry) } }
                HStack {
                    Spacer(minLength: 0)
                    Button(keyBusy == entry.name ? "Saving" : "Save") {
                        Task { await saveKey(entry) }
                    }
                    .controlSize(.small)
                    .disabled(keyBusy != nil || (keyDrafts[entry.name] ?? "").isEmpty)
                    .duneFocusQuiet()
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .background(Tokens.surface, in: RoundedRectangle(cornerRadius: Tokens.radiusGrouped))
    }

    /// Read both keys' status. A host older than these routes answers 404, which leaves the card in
    /// its "not set" shape with the typed field — the same thing a host with no key says.
    private func loadKeys() async {
        for entry in Self.keyEntries {
            if let state = try? await store.model.integrationKey(entry.name) {
                keys[entry.name] = state
            }
        }
    }

    private func saveKey(_ entry: KeyEntry) async {
        let typed = (keyDrafts[entry.name] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty else { return }
        keyBusy = entry.name
        defer { keyBusy = nil }
        do {
            let state = try await store.model.setIntegrationKey(entry.name, key: typed)
            keys[entry.name] = state
            keyDrafts[entry.name] = ""
            keyAnswer = "\(state.label): saved \(state.mask ?? "••••") — "
                + "\(state.sourceSentence.lowercased())."
            // The services below are answered by the Composio key, so a save re-reads them.
            await refresh()
        } catch {
            keyAnswer = "\(entry.title) was not saved: \(error.localizedDescription)"
        }
    }

    private func removeKey(_ entry: KeyEntry) async {
        keyBusy = entry.name
        defer { keyBusy = nil }
        do {
            let state = try await store.model.removeIntegrationKey(entry.name)
            keys[entry.name] = state
            keyAnswer = state.configured
                ? "\(state.label): the stored key was removed — \(state.sourceSentence.lowercased()) is still in force."
                : "\(state.label): the key was removed."
            await refresh()
        } catch {
            keyAnswer = "\(entry.title): \(error.localizedDescription)"
        }
    }

    // MARK: - One service

    private func card(_ service: IntegrationService, configured: Bool) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                mark(for: service)
                Text(service.name)
                    .font(.body.weight(.medium))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                Spacer(minLength: 0)
            }

            statusDot(service)

            Text(service.blurb)
                .font(.caption)
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)

            Spacer(minLength: 0)

            footer(service, configured: configured)
        }
        .padding(12)
        .frame(minHeight: 148, alignment: .topLeading)
        .background(Tokens.surface, in: RoundedRectangle(cornerRadius: Tokens.radiusGrouped))
        .overlay(
            RoundedRectangle(cornerRadius: Tokens.radiusGrouped)
                .strokeBorder(service.connected ? Color.green.opacity(0.35) : Color.clear, lineWidth: 1)
        )
    }

    /// The service's own mark, from the asset catalog (`brand-<slug>`). A missing logo would be an empty
    /// box, so the size and aspect are fixed here rather than left to whatever the bundle happens to hold.
    private func mark(for service: IntegrationService) -> some View {
        Image("brand-\(service.slug)")
            .resizable()
            .interpolation(.high)
            .aspectRatio(contentMode: .fit)
            .frame(width: 22, height: 22)
            .opacity(service.available ? 1 : 0.4)
            .accessibilityHidden(true)
    }

    private func statusDot(_ service: IntegrationService) -> some View {
        HStack(spacing: 5) {
            Circle()
                .fill(service.connected ? Color.green : Color.secondary.opacity(0.35))
                .frame(width: 7, height: 7)
            Text(statusText(service))
                .font(.caption2)
                .foregroundStyle(Tokens.textMuted)
        }
    }

    private func statusText(_ service: IntegrationService) -> String {
        if service.accounts.count > 1 { return "\(service.accounts.count) accounts" }
        return service.connected ? "Connected" : (service.available ? "Not connected" : "Unavailable")
    }

    @ViewBuilder
    private func footer(_ service: IntegrationService, configured: Bool) -> some View {
        if !service.accounts.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                ForEach(service.accounts) { account in
                    HStack(spacing: 6) {
                        if renaming == account.id {
                            TextField("Name", text: $renameText)
                                .textFieldStyle(.roundedBorder)
                                .font(.caption)
                                .frame(width: 130)
                                .onSubmit { Task { await rename(service, account) } }
                            Button("Save") { Task { await rename(service, account) } }
                                .buttonStyle(.link).font(.caption2)
                                .duneFocusQuiet()
                            Button("Cancel") { renaming = nil }.buttonStyle(.link).font(.caption2)
                            .duneFocusQuiet()
                        } else {
                            Text(account.label).font(.caption).lineLimit(1)
                            Spacer(minLength: 4)
                            Button("Rename") { renaming = account.id; renameText = account.label }
                                .buttonStyle(.link).font(.caption2).disabled(busy != nil)
                                .duneFocusQuiet()
                            Button("Remove") { Task { await disconnect(service, account) } }
                                .buttonStyle(.link)
                                .font(.caption2)
                                .disabled(busy != nil)
                                .duneFocusQuiet()
                        }
                    }
                }
                HStack(spacing: 6) {
                    TextField("Name it (work, personal)", text: Binding(
                        get: { naming[service.slug] ?? "" },
                        set: { naming[service.slug] = $0 }
                    ))
                    .textFieldStyle(.roundedBorder)
                    .font(.caption)
                    .frame(width: 150)
                    Button("Add another") { Task { await connect(service, alias: naming[service.slug]) } }
                        .controlSize(.mini)
                        .disabled(busy != nil || !configured || !service.available)
                        .duneFocusQuiet()
                }
            }
        } else if busy == service.slug || waiting == service.slug {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text("Waiting for the browser…").font(.caption2).foregroundStyle(Tokens.textMuted)
            }
        } else if service.keyBased {
            Button("Connect with a key") {
                keyService = service
            }
            .controlSize(.small)
            .disabled(busy != nil || !configured || !service.available)
            .duneFocusQuiet()
        } else {
            // The ordinary Composio service: one press, the browser opens, the host hears the answer.
            // This button is what a whole card was missing — the branch had lost it and left only a
            // stray modifier chain, so Gmail and Calendar drew no control at all.
            Button("Connect") {
                Task { await connect(service, alias: naming[service.slug]) }
            }
            .controlSize(.small)
            .disabled(busy != nil || !configured || !service.available)
            .duneFocusQuiet()
        }
        if !configured {
            Text("Add a Composio key above first — it is what connects these.")
                .font(.caption2)
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        } else if !service.available {
            Text("This host does not offer \(service.name) yet.")
                .font(.caption2)
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func notice(_ text: String) -> some View {
        Text(text)
            .font(.caption)
            .foregroundStyle(Color.orange)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
            .background(Tokens.surface, in: RoundedRectangle(cornerRadius: 8))
    }

    // MARK: - Actions

    @ViewBuilder
    private func keySheet(_ service: IntegrationService) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Connect \(service.name)").font(.headline)
            Text("The key goes to Composio through this host. It is not kept by the app and never appears in a "
                 + "chat or a log.")
                .font(.caption)
                .foregroundStyle(Tokens.textMuted)
            if keyFields.isEmpty {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Asking the host…").font(.caption) }
            }
            ForEach(keyFields) { field in
                VStack(alignment: .leading, spacing: 3) {
                    Text(field.label).font(.caption)
                    if field.secret {
                        SecureField(field.required ? "Required" : "Optional",
                                    text: Binding(get: { keyValues[field.name] ?? "" },
                                                  set: { keyValues[field.name] = $0 }))
                            .textFieldStyle(.roundedBorder)
                    } else {
                        TextField(field.required ? "Required" : "Optional",
                                  text: Binding(get: { keyValues[field.name] ?? "" },
                                                set: { keyValues[field.name] = $0 }))
                            .textFieldStyle(.roundedBorder)
                    }
                }
            }
            if let error { Text(error).font(.caption).foregroundStyle(.red) }
            HStack {
                Button("Cancel") { keyService = nil; keyValues = [:] }
                .duneFocusQuiet()
                Spacer()
                Button(busy == service.slug ? "Connecting" : "Connect") {
                    Task { await submitKey(service) }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(busy != nil || keyFields.contains { $0.required && (keyValues[$0.name] ?? "").isEmpty })
                .duneFocusQuiet()
            }
        }
        .padding(20)
        .frame(width: 420)
        .duneSheetChrome()
        .task { await loadKeyFields(service) }
    }

    private func loadKeyFields(_ service: IntegrationService) async {
        keyFields = []
        keyValues = [:]
        error = nil
        do {
            keyFields = try await store.model.integrationKeyFields(slug: service.slug)
        } catch {
            self.error = "Could not ask the host what \(service.name) needs."
        }
    }

    /// Submit the key. Nothing is stored here afterwards: a success closes the sheet and refreshes the grid, a
    /// failure says so and keeps what was typed so a typo is fixable rather than retyped.
    private func submitKey(_ service: IntegrationService) async {
        busy = service.slug
        defer { busy = nil }
        do {
            try await store.model.connectIntegrationWithKey(slug: service.slug, values: keyValues)
            keyService = nil
            keyValues = [:]
            await refresh()
        } catch {
            self.error = "\(service.name) did not accept that key."
        }
    }

    private func refresh() async {
        do {
            state = try await store.model.integrations()
            error = nil
        } catch {
            self.error = "Could not load integrations — \(error.localizedDescription)"
        }
    }

    private func rename(_ service: IntegrationService, _ account: IntegrationAccount) async {
        let wanted = renameText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !wanted.isEmpty else { renaming = nil; return }
        busy = service.slug
        defer { busy = nil; renaming = nil }
        do {
            try await store.model.renameIntegration(slug: service.slug, accountID: account.id, alias: wanted)
            await refresh()
        } catch {
            self.error = "Could not rename that account."
        }
    }

    private func connect(_ service: IntegrationService, alias: String? = nil) async {
        busy = service.slug
        error = nil
        defer { busy = nil }
        do {
            let clean = (alias ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let link = try await store.model.connectIntegration(slug: service.slug,
                                                                alias: clean.isEmpty ? nil : clean)
            guard let url = URL(string: link) else {
                error = "The bridge returned a link that is not a URL."
                return
            }
            NSWorkspace.shared.open(url)
            waiting = service.slug
            defer { waiting = nil }
            // The sign-in happens in the browser, where this app cannot see it. Poll for a minute so the
            // card flips on its own instead of asking the owner to come back and press Refresh.
            for _ in 0..<20 {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                await refresh()
                if state?.services.first(where: { $0.slug == service.slug })?.connected == true { return }
            }
            error = "Still not connected — finish the page in your browser, then press Refresh."
        } catch {
            self.error = "Could not start the connection."
        }
    }

    private func disconnect(_ service: IntegrationService, _ account: IntegrationAccount) async {
        busy = service.slug
        defer { busy = nil }
        do {
            try await store.model.disconnectIntegration(slug: service.slug, accountID: account.id)
            await refresh()
        } catch {
            self.error = "Could not disconnect."
        }
    }
}
