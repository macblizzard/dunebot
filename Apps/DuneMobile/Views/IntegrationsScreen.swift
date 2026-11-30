import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The phone's Integrations screen: the same six services the Mac shows, connected the same way.
///
/// Connect hands the owner to Composio's hosted page in Safari. The app cannot see what happens there, so
/// it polls until the service reports connected and keeps saying "Waiting" until then — the tap does not
/// finish the job.
struct IntegrationsScreen: View {
    let model: AppModel

    @Environment(\.openURL) private var openURL
    @State private var state: IntegrationsState?
    @State private var busy: String?
    @State private var waiting: String?
    @State private var error: String?
    /// A name being typed: for a new account, or for renaming an existing one.
    @State private var naming: String?
    @State private var namingAccount: IntegrationAccount?
    @State private var namingText = ""
    /// The key-based service whose sheet is open, and what Composio asked it for.
    @State private var keyService: IntegrationService?
    @State private var keyFields: [IntegrationKeyField] = []
    @State private var keyValues: [String: String] = [:]

    /// The two host-level keys this screen can set: the host's status for each, what is being typed
    /// into an unset one, and the host's answer after a save. The typed value is cleared on success.
    @State private var keys: [String: IntegrationKeyState] = [:]
    @State private var keyDrafts: [String: String] = [:]
    @State private var keyBusy: String?
    @State private var keyAnswer: String?

    private let columns = [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("Let your bots read and act in your own accounts. The connection is made on Composio's "
                     + "page — this app and your bots never see a password or a token.")
                    .font(.callout)
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)

                // The two keys the app itself can set, above the services they enable.
                keysSection

                if let keyAnswer {
                    Text(keyAnswer)
                        .font(.caption)
                        .foregroundStyle(Tokens.textMuted)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(10)
                        .background(Tokens.surface, in: RoundedRectangle(cornerRadius: 10))
                }

                if let state {
                    if !state.configured {
                        Text("No Composio key on this host yet — add one above, then pull to refresh.")
                            .font(.caption)
                            .foregroundStyle(.orange)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(10)
                            .background(Tokens.surface, in: RoundedRectangle(cornerRadius: 10))
                    }
                    LazyVGrid(columns: columns, spacing: 12) {
                        ForEach(state.services) { service in
                            card(service, configured: state.configured)
                        }
                    }
                } else {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Checking…").foregroundStyle(Tokens.textMuted)
                    }
                }

                if let error {
                    Text(error).font(.caption).foregroundStyle(.red)
                }
            }
            .padding(16)
        }
        .background(Tokens.canvas)
        .alert(namingAccount == nil ? "Name this account" : "Rename account",
               isPresented: Binding(get: { naming != nil || namingAccount != nil },
                                    set: { if !$0 { naming = nil; namingAccount = nil } })) {
            TextField("work, personal", text: $namingText)
            Button("Cancel", role: .cancel) { naming = nil; namingAccount = nil }
            .duneFocusQuiet()
            Button("Save") {
                let wanted = namingText
                let account = namingAccount
                let slug = naming ?? ""
                naming = nil
                namingAccount = nil
                Task {
                    if let account, let service = state?.services.first(where: { $0.accounts.contains(account) }) {
                        await rename(service, account, wanted)
                    } else if !slug.isEmpty, let service = state?.services.first(where: { $0.slug == slug }) {
                        await connect(service, alias: wanted)
                    }
                }
            }
            .duneFocusQuiet()
        }
        .sheet(item: $keyService) { service in
            keySheet(service)
        }
        .navigationTitle("Integrations")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable {
            await refresh()
            await loadKeys()
        }
        .task {
            await refresh()
            await loadKeys()
        }
    }

    // MARK: - The two keys

    /// The two host-level keys as cards: a secure field while unset, the host's mask and a Remove
    /// once set, and the host's own answer after a save.
    private var keysSection: some View {
        VStack(spacing: 12) {
            ForEach(Self.keyEntries) { entry in
                keyCard(entry)
            }
        }
    }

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

    private func keyCard(_ entry: KeyEntry) -> some View {
        let state = keys[entry.name]
        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: entry.icon)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Tokens.textSecondary)
                Text(entry.title)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer(minLength: 0)
                if let state, state.configured {
                    Text(state.mask ?? "••••")
                        .font(.system(size: TypeScale.caption, design: .monospaced))
                        .foregroundStyle(Tokens.textMuted)
                }
            }

            Text(entry.blurb)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            if let state, state.configured {
                Text(state.sourceSentence)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                HStack(spacing: 8) {
                    Text(state.path)
                        .font(.system(size: TypeScale.label, design: .monospaced))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 4)
                    Button("Remove") {
                        Haptics.selection()
                        Task { await removeKey(entry) }
                    }
                    .buttonStyle(.plain)
                    .font(TypeScale.font(TypeScale.label, weight: .semibold))
                    .foregroundStyle(Tokens.accentText)
                    .disabled(keyBusy != nil)
                    .duneFocusQuiet()
                }
            } else {
                SecureField("Paste the key", text: Binding(
                    get: { keyDrafts[entry.name] ?? "" },
                    set: { keyDrafts[entry.name] = $0 }
                ))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .font(.system(size: TypeScale.sm, design: .monospaced))
                .padding(10)
                .background(Tokens.canvas, in: RoundedRectangle(cornerRadius: 8))
                Button(keyBusy == entry.name ? "Saving…" : "Save key") {
                    Haptics.selection()
                    Task { await saveKey(entry) }
                }
                .buttonStyle(.plain)
                .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                .foregroundStyle((keyDrafts[entry.name] ?? "").isEmpty ? Tokens.textDim : Tokens.accentText)
                .disabled(keyBusy != nil || (keyDrafts[entry.name] ?? "").isEmpty)
                .duneFocusQuiet()
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.surface, in: RoundedRectangle(cornerRadius: 12))
    }

    private func loadKeys() async {
        for entry in Self.keyEntries {
            if let state = try? await model.integrationKey(entry.name) {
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
            let state = try await model.setIntegrationKey(entry.name, key: typed)
            keys[entry.name] = state
            keyDrafts[entry.name] = ""
            keyAnswer = "\(state.label): saved \(state.mask ?? "••••") — "
                + "\(state.sourceSentence.lowercased())."
            await refresh()
        } catch {
            keyAnswer = "\(entry.title) was not saved: \(error.localizedDescription)"
        }
    }

    private func removeKey(_ entry: KeyEntry) async {
        keyBusy = entry.name
        defer { keyBusy = nil }
        do {
            let state = try await model.removeIntegrationKey(entry.name)
            keys[entry.name] = state
            keyAnswer = state.configured
                ? "\(state.label): the stored key was removed — \(state.sourceSentence.lowercased()) is still in force."
                : "\(state.label): the key was removed."
            await refresh()
        } catch {
            keyAnswer = "\(entry.title): \(error.localizedDescription)"
        }
    }

    private func keySheet(_ service: IntegrationService) -> some View {
        NavigationStack {
            Form {
                Section {
                    Text("The key goes to Composio through your host. It is not kept by the app and never appears "
                         + "in a chat or a log.")
                        .font(.caption)
                        .foregroundStyle(Tokens.textMuted)
                }
                Section {
                    ForEach(keyFields) { field in
                        if field.secret {
                            SecureField(field.label + (field.required ? "" : " (optional)"),
                                        text: Binding(get: { keyValues[field.name] ?? "" },
                                                      set: { keyValues[field.name] = $0 }))
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                        } else {
                            TextField(field.label + (field.required ? "" : " (optional)"),
                                      text: Binding(get: { keyValues[field.name] ?? "" },
                                                    set: { keyValues[field.name] = $0 }))
                                .textInputAutocapitalization(.never)
                                .autocorrectionDisabled()
                        }
                    }
                }
                if let error {
                    Section { Text(error).font(.caption).foregroundStyle(.red) }
                }
            }
            .duneSheetChrome()
            .navigationTitle(service.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { closeKeySheet() }
                    .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(busy == service.slug ? "Connecting…" : "Connect") {
                        Task { await submitKey(service) }
                    }
                    .disabled(busy != nil || keyFields.contains { $0.required && (keyValues[$0.name] ?? "").isEmpty })
                    .duneFocusQuiet()
                }
            }
            .task { await loadKeyFields(service) }
        }
    }

    private func closeKeySheet() {
        keyService = nil
        keyValues = [:]
        keyFields = []
    }

    private func loadKeyFields(_ service: IntegrationService) async {
        keyFields = []
        keyValues = [:]
        do {
            keyFields = try await model.integrationKeyFields(slug: service.slug)
        } catch {
            self.error = "Could not ask the host what \(service.name) needs."
        }
    }

    private func submitKey(_ service: IntegrationService) async {
        busy = service.slug
        defer { busy = nil }
        do {
            try await model.connectIntegrationWithKey(slug: service.slug, values: keyValues)
            closeKeySheet()
            await refresh()
        } catch {
            self.error = "\(service.name) did not accept that key."
        }
    }

    private func card(_ service: IntegrationService, configured: Bool) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image("brand-\(service.slug)")
                    .resizable()
                    .interpolation(.high)
                    .aspectRatio(contentMode: .fit)
                    .frame(width: 20, height: 20)
                    .opacity(service.available ? 1 : 0.4)
                Text(service.name)
                    .font(.subheadline.weight(.medium))
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
            }

            HStack(spacing: 5) {
                Circle()
                    .fill(service.connected ? Color.green : Color.secondary.opacity(0.35))
                    .frame(width: 6, height: 6)
                Text(service.accounts.count > 1 ? "\(service.accounts.count) accounts"
                     : (service.connected ? "Connected" : (service.available ? "Not connected" : "Unavailable")))
                    .font(.caption2)
                    .foregroundStyle(Tokens.textMuted)
            }

            Text(service.blurb)
                .font(.caption2)
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            Spacer(minLength: 0)

            action(service, configured: configured)
        }
        .padding(12)
        .frame(maxWidth: .infinity, minHeight: 140, alignment: .topLeading)
        .background(Tokens.surface, in: RoundedRectangle(cornerRadius: Tokens.radiusGrouped))
        .overlay(
            RoundedRectangle(cornerRadius: Tokens.radiusGrouped)
                .strokeBorder(service.connected ? Color.green.opacity(0.35) : Color.clear, lineWidth: 1)
        )
    }

    @ViewBuilder
    private func action(_ service: IntegrationService, configured: Bool) -> some View {
        if !service.accounts.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(service.accounts) { account in
                    HStack(spacing: 6) {
                        Text(account.label).font(.caption2).lineLimit(1)
                        Spacer(minLength: 4)
                        Button("Rename") {
                            namingAccount = account
                            namingText = account.label
                        }
                        .font(.caption2)
                        .buttonStyle(.borderless)
                        .disabled(busy != nil)
                        .duneFocusQuiet()
                        Button("Remove", role: .destructive) { Task { await disconnect(service, account) } }
                            .font(.caption2)
                            .buttonStyle(.borderless)
                            .disabled(busy != nil)
                            .duneFocusQuiet()
                    }
                }
                Button("Add another") {
                    namingAccount = nil
                    namingText = ""
                    naming = service.slug
                }
                .font(.caption2)
                .buttonStyle(.borderless)
                .disabled(busy != nil || !configured || !service.available)
                .duneFocusQuiet()
            }
        } else if waiting == service.slug {
            HStack(spacing: 6) {
                ProgressView().controlSize(.mini)
                Text("Waiting…").font(.caption2).foregroundStyle(Tokens.textMuted)
            }
        } else {
            if service.keyBased {
                Button("Connect with a key") { keyService = service }
                    .font(.caption.weight(.semibold))
                    .disabled(busy != nil || !configured || !service.available)
                    .duneFocusQuiet()
            } else {
                Button("Connect") { Task { await connect(service) } }
                    .font(.caption)
                    .buttonStyle(.borderedProminent)
                    .controlSize(.mini)
                    .disabled(busy != nil || !configured || !service.available)
                    .duneFocusQuiet()
            }
        }
    }

    private func refresh() async {
        do {
            state = try await model.integrations()
            error = nil
        } catch {
            self.error = "Could not load integrations — \(error.localizedDescription)"
        }
    }

    private func rename(_ service: IntegrationService, _ account: IntegrationAccount, _ alias: String) async {
        let wanted = alias.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !wanted.isEmpty else { return }
        busy = service.slug
        defer { busy = nil }
        do {
            try await model.renameIntegration(slug: service.slug, accountID: account.id, alias: wanted)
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
            let link = try await model.connectIntegration(slug: service.slug,
                                                          alias: clean.isEmpty ? nil : clean)
            guard let url = URL(string: link) else {
                error = "The host returned a link that is not a URL."
                return
            }
            openURL(url)
            waiting = service.slug
            defer { waiting = nil }
            for _ in 0..<20 {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                await refresh()
                if state?.services.first(where: { $0.slug == service.slug })?.connected == true { return }
            }
            error = "Still not connected — finish in Safari, then pull to refresh."
        } catch {
            self.error = "Could not start the connection."
        }
    }

    private func disconnect(_ service: IntegrationService, _ account: IntegrationAccount) async {
        busy = service.slug
        defer { busy = nil }
        do {
            try await model.disconnectIntegration(slug: service.slug, accountID: account.id)
            await refresh()
        } catch {
            self.error = "Could not disconnect."
        }
    }
}
