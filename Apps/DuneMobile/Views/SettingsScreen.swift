import SwiftUI
import UIKit
import DuneKit
import DuneAppKit
import DuneUI

/// Settings holds settings.
///
/// The sections, in the order the contract fixes (`docs/ENDLESS-CHAT.md` §4): the
/// connection, how the chat behaves, the devices the host will still talk to, and what this
/// build is. Device management is one row that opens its own screen — it used to be twenty
/// rows of toggles on this page, which buried the three settings anyone actually changes.
struct SettingsScreen: View {
    @ObservedObject var model: AppModel
    @EnvironmentObject private var app: AppEnvironment
    /// One object owns the permission and the badge, so the row reports what the system said
    /// rather than what the app wishes it had said.
    @ObservedObject private var notifier = MobileReplyNotifier.shared

    @State private var showUnpairConfirm = false
    /// The first step's installation commands, folded away — reachable here for the life of the
    /// app, because "how do I add another host" arrives months after the first install.
    @State private var showSetupInstructions = false
    @State private var copiedCommand: String?
    /// The connect page, presented by **this** sheet. Settings is itself a sheet on iOS, and a
    /// second page presented from the root while this one is up would be a sheet nobody can see.
    @State private var showAddHost = false
    /// The saved host being renamed, and what the alert's field holds.
    @State private var renamingHost: SavedHostRow?
    @State private var renameText = ""
    /// Whether the log sheet is up. The log is a tool, not a setting, so it opens from a row and
    /// closes with nothing remembered.
    @State private var showLog = false
    /// The bot list's size, dragged here. Same key the Mac uses.
    @AppStorage(BotListMetrics.storageKey) private var listScale = BotListMetrics.defaultScale
    /// Settings → Chat. The composer reads the same key, so the switch and the behaviour cannot
    /// disagree.
    @AppStorage(ComposerPreferences.dismissKeyboardOnSendKey)
    private var dismissKeyboardOnSend = ComposerPreferences.defaultDismissKeyboardOnSend

    /// The soul a new bot starts from, and a JSON copy of the whole roster. Both live on the host, so
    /// the phone and the Mac are editing the same thing (asked for 2026-11-15).
    private var rosterSection: some View {
        Section("Bots") {
            DefaultSoulPane(current: model.botDefaults.soul.text,
                            builtIn: model.botDefaults.builtIn,
                            present: model.botDefaults.soul.present,
                            readFailed: model.botDefaultsReadFailed,
                            isBusy: model.rosterBusy,
                            save: { await model.saveDefaultSoul($0) },
                            onChange: { await model.loadBotDefaults() })
                .listRowBackground(Tokens.surface)
            BackupPane(botCount: model.bots.count,
                       export: { await model.backupArchive() },
                       preview: { await model.previewImport($0, mode: $1) },
                       apply: { await model.applyImport($0, mode: $1) },
                                   prompt: { await model.importPromptText() })
                .listRowBackground(Tokens.surface)
        }
    }

    /// The owner's own accounts. One door, because the screen is the same one the Mac has.
    private var accountsSection: some View {
        Section("Accounts") {
            NavigationLink {
                IntegrationsScreen(model: model)
            } label: {
                Label("Integrations", systemImage: "link.badge.plus")
            }
            .listRowBackground(Tokens.surface)
            .duneFocusQuiet()
        }
    }

    /// The harness logins: one per driver for the whole host. Reachable from settings rather than
    /// from a bot's page because the login is not a bot's — every bot that runs that driver uses it.
    ///
    /// The row also carries the version board's one note at this level: how many harnesses the host
    /// says have an update. The pane behind it draws each version and its one update verb.
    private var providersSection: some View {
        Section {
            NavigationLink {
                ProviderLoginsScreen(model: model)
            } label: {
                HStack(spacing: 8) {
                    Label("Agent runtime sign-ins", systemImage: "key.horizontal")
                    Spacer(minLength: 8)
                    if harnessUpdateCount > 0 {
                        Text(harnessUpdateCount == 1 ? "1 update" : "\(harnessUpdateCount) updates")
                            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                            .foregroundStyle(Tokens.warning)
                            .accessibilityLabel(harnessUpdateCount == 1
                                                ? "1 harness update available"
                                                : "\(harnessUpdateCount) harness updates available")
                    }
                }
            }
            .listRowBackground(Tokens.surface)
            .duneFocusQuiet()
        } header: {
            Text("Agent runtimes")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)
                .textCase(nil)
        }
    }

    /// How many harnesses the host says have an update — read from `GET /v1/harness`, never counted
    /// by this app.
    private var harnessUpdateCount: Int {
        model.harnessBoard.filter(\.hasUpdate).count
    }

    /// The host's vault: one row, one tap, the same as Integrations above — the pane itself is
    /// `VaultScreen`, which lists names and never a value (asked for 2026-11-25).
    private var vaultSection: some View {
        Section {
            NavigationLink {
                VaultScreen(model: model)
            } label: {
                Label("Vault", systemImage: "lock.shield")
            }
            .listRowBackground(Tokens.surface)
            .duneFocusQuiet()
        } header: {
            sectionHeader("Secrets")
        }
    }

    /// Appearance: the same catalogue and the same swatches the Mac's Settings draws.
    private var appearanceSection: some View {
        Section("Appearance") {
            ThemePicker()
                .padding(.vertical, 4)
                .listRowBackground(Tokens.surface)

            // The bot list's own size: the face, the name and the line under it move together
            // (asked for 2026-11-15).
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Bot list size")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Spacer()
                    Text("\(Int((listScale * 100).rounded())) %")
                        .font(.system(size: TypeScale.caption, design: .monospaced))
                        .foregroundStyle(Tokens.textMuted)
                        .monospacedDigit()
                }
                Slider(value: $listScale,
                       in: BotListMetrics.minScale...BotListMetrics.maxScale,
                       step: 0.01) {
                    Text("Bot list size")
                }
                .accessibilityIdentifier("appearanceBotListScale")
                .duneFocusQuiet()
                BotListScalePreview(scale: listScale)
            }
            .padding(.vertical, 4)
            .listRowBackground(Tokens.surface)
        }
    }

    /// What this device keeps: one row into the cache's own screen, with the real total on it so the
    /// cost is visible without opening anything. The switches, the limit and the Reset button live
    /// on `CachingSettingsScreen`, which is also what the Mac's Caching tab shows.
    private var storageSection: some View {
        Section {
            NavigationLink {
                CachingSettingsScreen(model: model)
            } label: {
                HStack(spacing: 8) {
                    Text("Caching")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Spacer(minLength: 8)
                    Text(model.cacheUsageMeasured ? CacheFormat.size(model.cacheUsage.totalBytes) : "—")
                        .font(.system(size: TypeScale.caption, design: .monospaced))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                        .monospacedDigit()
                        .accessibilityLabel(model.cacheUsageMeasured
                            ? CacheFormat.size(model.cacheUsage.totalBytes)
                            : "Storage usage not measured yet")
                }
            }
            .listRowBackground(Tokens.surface)
            .duneFocusQuiet()
        } header: {
            sectionHeader("Storage")
        }
    }

    /// Banners and the icon badge, plus the one thing the app cannot decide: the system's answer.
    ///
    /// The toggle is stored in `AppModel` (so it matches the Mac's); the permission is per app and
    /// per device, which is why a denied permission is drawn here with the one door out of it.
    private var notificationsSection: some View {
        Section {
            PushRelaySettings(register: { url in try await model.registerPushRelay(url) },
                              sendTest: { try await model.sendTestPush() })

            Toggle(isOn: Binding(get: { model.replyNotificationsEnabled },
                                 set: { model.setReplyNotifications(enabled: $0) })) {
                Text("Notify me about replies")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textPrimary)
            }
            .tint(Tokens.accent)
            .duneFocusQuiet()

            switch notifier.authorization {
            case .denied:
                Button {
                    openNotificationSettings()
                } label: {
                    HStack(spacing: 8) {
                        Text("Notifications are off in iOS Settings")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textPrimary)
                        Spacer(minLength: 8)
                        Text("Open")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.accentText)
                    }
                }
                .duneFocusQuiet()
            case .notDetermined:
                Button {
                    notifier.requestAuthorizationIfNeeded()
                } label: {
                    Text("Allow notifications")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.accentText)
                }
                .duneFocusQuiet()
            default:
                EmptyView()
            }

            if model.replyNotificationsEnabled && !model.bots.isEmpty {
                NavigationLink {
                    QuietBotsScreen(model: model)
                } label: {
                    HStack(spacing: 8) {
                        Text("Quiet bots")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textPrimary)
                        Spacer(minLength: 8)
                        if !model.mutedNotificationBots.isEmpty {
                            Text("\(model.mutedNotificationBots.count)")
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.textMuted)
                        }
                    }
                }
                .duneFocusQuiet()
            }
        } header: {
            Text("Replies")
        }
    }

    /// One group's heading. The list's own section headers name the *content* ("Bots", "Storage");
    /// this names the group those sections sit in, so the four groups read as four groups.
    private func groupHeader(_ title: String) -> some View {
        Text(title.uppercased())
            .font(TypeScale.font(TypeScale.label, weight: .semibold))
            .foregroundStyle(Tokens.textGroupedSecondary)
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets(top: 20, leading: 4, bottom: 2, trailing: 4))
    }

    private func openNotificationSettings() {
        guard let url = URL(string: UIApplication.openSettingsURLString) else { return }
        UIApplication.shared.open(url)
    }

    var body: some View {
        // The same four groups the Mac's settings sidebar draws, in the same order — **Host first**,
        // because the window is about one host and the conversation panes below are about bots that
        // already exist. The phone has no sidebar, so each group is a heading over the sections that
        // belong to it: the host, the conversations, the owner's account, and this device.
        List {
            Section {
                HStack(spacing: 10) {
                    MobileConnectionPill(connection: app.visibleConnection,
                                         rttMS: model.latencyMS)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(app.hostLabel)
                            .font(TypeScale.font(TypeScale.md, weight: .semibold))
                            .foregroundStyle(Tokens.textPrimary)
                            .lineLimit(1)
                        Text(app.isPaired ? "Paired host · settings apply to this account or phone"
                                          : "Not signed in · connect a host to start")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textGroupedSecondary)
                            .lineLimit(2)
                    }
                    Spacer(minLength: 0)
                }
                .listRowBackground(Tokens.surface)
            } header: {
                Text("Current host")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .textCase(nil)
            }

            groupHeader("Host")
            Section {
                NavigationLink {
                    SettingsDetail(title: "Connection") {
                        connectionSection
                        desktopSection
                        savedHostsSection
                        setupInstructionsSection
                    }
                } label: {
                    Label("Connection & saved hosts", systemImage: "network")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    ProviderLoginsScreen(model: model)
                } label: {
                    HStack(spacing: 8) {
                        Label("Agent runtime sign-ins", systemImage: "key.horizontal")
                        Spacer(minLength: 8)
                        if model.harnessBoardMeasured,
                           model.harnessBoard.contains(where: { $0.hasUpdate }) {
                            Text("\(model.harnessBoard.filter(\.hasUpdate).count)")
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                .foregroundStyle(Tokens.warning)
                                .accessibilityLabel("\(model.harnessBoard.filter(\.hasUpdate).count) runtime updates available")
                        }
                    }
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    IntegrationsScreen(model: model)
                } label: {
                    Label("Integrations", systemImage: "link.badge.plus")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    VaultScreen(model: model)
                } label: {
                    Label("Secrets vault", systemImage: "lock.shield")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    DevicesScreen()
                } label: {
                    Label("Paired devices", systemImage: "laptopcomputer.and.iphone")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()
            }

            groupHeader("Conversations")
            Section {
                NavigationLink {
                    SettingsDetail(title: "Chat") { chatSection }
                        .task { await loadReasoning() }
                } label: {
                    Label("Chat", systemImage: "bubble.left.and.bubble.right")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Voice") { voiceSection }
                        .task { await loadVoice() }
                } label: {
                    Label("Voice", systemImage: "waveform")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Bots & backup") { rosterSection }
                        .task { await model.loadBotDefaults() }
                } label: {
                    Label("Bots & backup", systemImage: "shippingbox")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Approvals") { approvalsSection }
                        .task { await loadApprovals() }
                } label: {
                    Label("Approvals", systemImage: "checkmark.shield")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Scheduled jobs") { jobsSection }
                } label: {
                    Label("Scheduled jobs", systemImage: "clock.arrow.circlepath")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()
            }

            groupHeader("Account")
            Section {
                NavigationLink {
                    SettingsDetail(title: "Appearance") { appearanceSection }
                } label: {
                    Label("Appearance", systemImage: "paintpalette")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Notifications") { notificationsSection }
                } label: {
                    Label("Notifications", systemImage: "bell")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Storage") { storageSection }
                        .task { await model.loadCacheState() }
                } label: {
                    Label("Storage & cache", systemImage: "internaldrive")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()
            }

            groupHeader("This phone")
            Section {
                NavigationLink {
                    SettingsDetail(title: "Diagnostics") { diagnosticsSection }
                } label: {
                    Label("Diagnostics", systemImage: "stethoscope")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "Updates") { updateSection }
                } label: {
                    Label("Updates", systemImage: "arrow.down.circle")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()

                NavigationLink {
                    SettingsDetail(title: "About") { aboutSection }
                } label: {
                    Label("About", systemImage: "info.circle")
                }
                .listRowBackground(Tokens.surface)
                .duneFocusQuiet()
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .navigationTitle("Settings")
        .sheet(isPresented: $showLog) {
            ClientLogView(title: "Log", header: logHeader, uploader: model.clientLogUploader)
            .duneSheetChrome()
        }
        .mobileConnectionBanner(connection: app.visibleConnection,
                                turnRunning: model.isStreaming,
                                host: app.hostLabel,
                                cachedSince: model.cachedRosterSavedAt,
                                nextRetryAt: model.nextReconnectAt,
                                retry: { Task { await app.reconnect() } })
        .confirmationDialog("Sign out this phone?",
                            isPresented: $showUnpairConfirm,
                            titleVisibility: .visible) {
            Button("Sign out", role: .destructive) {
                Task { await app.unpair() }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) {}
            .duneFocusQuiet()
        } message: {
            Text(app.store.host?.account != nil
                 ? "The session is revoked on the host (best effort) and forgotten on this phone. Sign in again with your username and password to come back."
                 : "The saved device credential is deleted from this phone. The device stays in the host's list until you revoke it there.")
        }
        // **Connect a server**, and the SIGN IN on a saved-host row: the same connect page,
        // presented from here so it is never a sheet behind this one.
        .sheet(isPresented: $showAddHost) {
            OnboardingScreen(flow: .anotherHost)
                .duneSheetChrome()
        }
        // The row's name, edited where it is printed. An empty field goes back to the name the
        // host announced, which is what the store does with an empty string.
        .alert("Rename host", isPresented: Binding(get: { renamingHost != nil },
                                                   set: { if !$0 { renamingHost = nil } })) {
            TextField("Name", text: $renameText)
                .textInputAutocapitalization(.never)
            Button("Save") {
                if let row = renamingHost { app.renameSavedHost(row, to: renameText) }
                renamingHost = nil
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { renamingHost = nil }
                .duneFocusQuiet()
        } message: {
            Text("The name this phone calls the host — in this list and in the app. Its address and "
                 + "its sign-in are untouched.")
        }
    }

    // MARK: Approvals

    @State private var approvalSettings: ApprovalSettings?
    @State private var pendingApprovalMode: ApprovalMode?
    /// The host's Settings → Chat reasoning switch. `loaded` stays false until the host answers,
    /// so the row cannot show a made-up "off" on a screen that is still reading.
    @State private var reasoningOff = false
    @State private var reasoningLoaded = false

    /// Every bot's scheduled jobs in one place, with history and run-now/pause/delete.
    private var jobsSection: some View {
        Section {
            NavigationLink {
                JobsHubSheet(
                    load: { try await model.allRoutines() },
                    botName: { id in model.bots.first(where: { $0.id == id })?.displayName ?? id.capitalized },
                    setPaused: { routine, paused in
                        try await model.setRoutinePaused(routine.id, paused: paused, for: routine.bot)
                    },
                    runNow: { routine in try await model.runRoutineNow(routine.id, for: routine.bot) },
                    delete: { routine in try await model.deleteRoutine(routine.id, for: routine.bot) },
                    embedded: true)
                    .navigationTitle("Jobs")
            } label: {
                Label("Scheduled jobs", systemImage: "clock.arrow.circlepath")
            }
            .duneFocusQuiet()
        } footer: {
            Text("All bots' jobs: what needs attention, what's scheduled, paused or done.")
        }
    }

    private var approvalsSection: some View {
        Section {
            ForEach(ApprovalMode.allCases, id: \.self) { mode in
                Button {
                    if mode == .off {
                        pendingApprovalMode = mode
                    } else {
                        Task { await applyApprovalMode(mode) }
                    }
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: (approvalSettings?.mode ?? .recommended) == mode
                              ? "checkmark.circle.fill" : "circle")
                            .foregroundStyle((approvalSettings?.mode ?? .recommended) == mode
                                             ? Tokens.accent : Tokens.textTertiary)
                        VStack(alignment: .leading, spacing: 2) {
                            HStack(spacing: 6) {
                                Text(mode.title)
                                    .font(TypeScale.font(TypeScale.md))
                                    .foregroundStyle(Tokens.textPrimary)
                                if mode == .smart {
                                    Text("Recommended")
                                        .font(TypeScale.font(TypeScale.caption))
                                        .foregroundStyle(Tokens.accentText)
                                }
                            }
                            Text(mode.detail)
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.textMuted)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
            }
        } header: {
            Text("Approvals · all bots")
        } footer: {
            Text(approvalFooter)
                .font(TypeScale.font(TypeScale.label))
        }
        .confirmationDialog("Allow every guarded action?", isPresented: Binding(
            get: { pendingApprovalMode != nil },
            set: { if !$0 { pendingApprovalMode = nil } }
        ), titleVisibility: .visible) {
            Button("Allow always", role: .destructive) {
                if let mode = pendingApprovalMode { Task { await applyApprovalMode(mode) } }
                pendingApprovalMode = nil
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pendingApprovalMode = nil }
            .duneFocusQuiet()
        } message: {
            Text("Allow always runs every guarded action on every bot without asking. Auto is the safer default.")
        }
    }

    private var approvalFooter: String {
        guard let approvalSettings else { return "Reading the host's approval setting…" }
        if !approvalSettings.failed.isEmpty {
            return "\(approvalSettings.failed.count) bot(s) could not be updated."
        }
        // The count is the host's whole roster: one policy covers every bot, not only the bots
        // that happened to have a saved row.
        let bots = approvalSettings.coveredBots
        if bots == 0 { return "No bots on this host yet." }
        if approvalSettings.mode == nil {
            return "No approval mode is saved yet — choosing one applies it to all \(bots) bots on this host."
        }
        return "Applies to all \(bots) bots on this host."
    }

    private func loadApprovals() async {
        do {
            let answer = try await model.approvalSettings()
            approvalSettings = answer
            // First visit: write the recommended Auto mode to every bot once, so the highlighted
            // default is what the host actually enforces. Existing choices are left alone.
            if !answer.profiles.isEmpty, answer.unset.count == answer.profiles.count {
                approvalSettings = try await model.setApprovalMode(.recommended)
            }
        } catch { approvalSettings = nil }
    }

    private func applyApprovalMode(_ mode: ApprovalMode) async {
        do {
            approvalSettings = try await model.setApprovalMode(mode)
        } catch {
            approvalSettings = nil
        }
    }

    private func loadReasoning() async {
        do {
            reasoningOff = try await model.reasoningDisabled()
            reasoningLoaded = true
        } catch {
            reasoningLoaded = false
        }
    }

    /// Optimistic and reverted on failure: the toggle must move under the finger, but it may only
    /// stay where the host actually stored it.
    private func applyReasoning(_ off: Bool) async {
        let previous = reasoningOff
        reasoningOff = off
        do {
            reasoningOff = try await model.setReasoningDisabled(off)
        } catch {
            reasoningOff = previous
        }
    }

    // MARK: Connection

    /// Host, state, latency — the three facts that explain whether a message will get through — then
    /// the same **three** actions the Mac's Connection pane carries: connect a server, manage the
    /// host's devices, sign out.
    ///
    /// It used to be five: Disconnect, Sign in again…, Sign out, Sign out this phone and Connect a new
    /// server, because this pane was left behind when the Mac's was cut down (reported with a
    /// screenshot, 2026-12-01). Disconnect went because the wire redials by itself; Sign in again went
    /// because signing in **is** what Connect a server does for a host that is saved and signed out;
    /// and the second Sign out was the same verb twice — the one left is the one that ends this
    /// phone's pairing, which is what the Mac's Sign out does. Signing a saved host out while keeping
    /// its row is still in **Saved hosts**, one row down, and the banner's Retry is the reconnect.
    @ViewBuilder
    private var connectionSection: some View {
        Section {
            if let host = app.store.host {
                hostRow(host)

                LabeledContent {
                    Text(app.visibleConnection.label)
                        .foregroundStyle(connectionTint)
                        .monospacedDigit()
                } label: {
                    Text("State").font(TypeScale.font(TypeScale.md))
                }

                LabeledContent {
                    Text(latencyText)
                        .foregroundStyle(Tokens.textGroupedSecondary)
                        .monospacedDigit()
                } label: {
                    Text("Latency").font(TypeScale.font(TypeScale.md))
                }
            }

            // The connect page on its own, adding a host beside the first — or signing one back in:
            // the host is installed already, so step one is not repeated.
            Button {
                app.connectPrefill = nil
                showAddHost = true
            } label: {
                Label("Connect a server", systemImage: "plus.rectangle.on.rectangle")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.accentText)
            }
            .duneFocusQuiet()

            // `DevicesScreen` one push down, which is this platform's version of the Mac's
            // paired-devices window.
            NavigationLink {
                DevicesScreen()
            } label: {
                Label("Manage Devices", systemImage: "laptopcomputer.and.iphone")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(app.isPaired ? Tokens.accentText : Tokens.textTertiary)
            }
            .disabled(!app.isPaired)
            .duneFocusQuiet()

            if app.isPaired {
                Button(role: .destructive) {
                    showUnpairConfirm = true
                } label: {
                    Label("Sign out", systemImage: "iphone.slash")
                        .font(TypeScale.font(TypeScale.md))
                }
                .duneFocusQuiet()
            }
        } header: {
            sectionHeader("Connection")
        } footer: {
            Text(app.isPaired
                 ? "Signing out ends this phone's pairing."
                 : "Connect a server takes the host's address, an account and a password.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    private func hostRow(_ host: PairedHost) -> some View {
        HStack(spacing: 12) {
            Avatar(host.host, size: .large, presence: model.connection.isLive ? .running : .idle)

            VStack(alignment: .leading, spacing: 3) {
                Text(host.host)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)

                Text("\(host.deviceName) · paired \(RelativeTime.short(host.pairedAt))")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .lineLimit(1)
            }
        }
        .padding(.vertical, 2)
    }

    // MARK: Saved hosts

    /// Every host this phone knows, signed in or not.
    ///
    /// A signed-out row says so in the row itself — `signed out`, in the danger colour — and offers
    /// the one verb that fixes it. Tapping a signed-in row switches to it through the credential
    /// path, which is the same move the picker makes.
    @ViewBuilder
    private var savedHostsSection: some View {
        if app.savedRows.count > 1 || app.savedRows.contains(where: { !$0.signedIn }) {
            Section {
                ForEach(app.savedRows) { row in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) {
                            Text(row.display)
                                .font(TypeScale.font(TypeScale.md, weight: .medium))
                                .foregroundStyle(Tokens.textPrimary)
                            Text(row.reach.label)
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textMuted)
                                .padding(.horizontal, 5)
                                .padding(.vertical, 1)
                                .background(Capsule(style: .continuous).fill(Tokens.control))
                            Spacer(minLength: 4)
                            if row.origin == app.store.host?.baseURL.absoluteString {
                                Text("open")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.accentText)
                            }
                        }
                        Text("\(row.address) · \(row.statusLine)")
                            .font(TypeScale.font(TypeScale.label))
                            .foregroundStyle(row.signedIn ? Tokens.textGroupedSecondary : Tokens.danger)
                            .lineLimit(1)

                        HStack(spacing: 14) {
                            if row.signedIn {
                                Button("Sign out") {
                                    Task { await app.signOutSavedHost(row) }
                                }
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.accentText)
                                .buttonStyle(.plain)
                                .duneFocusQuiet()
                            } else {
                                Button("Sign in") {
                                    app.connectPrefill = row
                                    showAddHost = true
                                }
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.accentText)
                                .buttonStyle(.plain)
                                .duneFocusQuiet()
                            }
                            // The name is the row's own word for the host, so it is edited here
                            // rather than by typing the address again.
                            Button("Rename") {
                                renamingHost = row
                                renameText = row.display
                            }
                            .font(TypeScale.font(TypeScale.label))
                            .foregroundStyle(Tokens.textMuted)
                            .buttonStyle(.plain)
                            .duneFocusQuiet()
                            if row.origin != app.store.host?.baseURL.absoluteString {
                                Button("Forget") {
                                    app.forgetSavedHost(row)
                                }
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.textMuted)
                                .buttonStyle(.plain)
                                .duneFocusQuiet()
                            }
                        }
                    }
                    .padding(.vertical, 2)
                }
            } header: {
                sectionHeader("Saved hosts")
            }
        }
    }

    // MARK: Desktop

    /// The host's own desktop, drawn by the section both apps share.
    ///
    /// It sits directly under Connection because it is the same subject one step on: Connection says
    /// whether this phone can reach the host at all; Desktop says what that host has when it does.
    /// Neither the reading nor the words live here — `DesktopSettingsSection` owns both, so the Mac
    /// cannot end up saying something different about the same host.
    private var desktopSection: some View {
        // The client is a value; reading it here keeps the pairing lookup on the main actor, and the
        // read itself can then run wherever the section's task runs.
        let desktop = app.desktop
        return DesktopSettingsSection(load: { try await desktop.get() })
            .listRowBackground(Tokens.surface)
    }

    // MARK: How to set up a host

    /// Step one's instructions, kept where a person looks them up later.
    @ViewBuilder
    private var setupInstructionsSection: some View {
        Section {
            DisclosureGroup(isExpanded: $showSetupInstructions) {
                VStack(alignment: .leading, spacing: 10) {
                    Text(OnboardingGuide.installExplainer)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                    MobileSetupCommandRow(command: OnboardingGuide.composeCommand,
                                          caption: "Requires Docker.",
                                          copied: $copiedCommand)
                    Text(OnboardingGuide.firstOpenNote)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                    MobileSetupCommandRow(command: OnboardingGuide.setupURL,
                                          caption: nil,
                                          copied: $copiedCommand)
                    Text(OnboardingGuide.tailnetNote)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
                .padding(.vertical, 4)
            } label: {
                Label("Setting up a host", systemImage: "shippingbox")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textPrimary)
            }
        }
    }

    /// Only the states the host can actually be in; `.idle` means "we stopped trying", which
    /// is what Disconnect leaves behind.
    private var connectionTint: Color {
        switch model.connection {
        case .connected: return Tokens.success
        case .connecting, .reconnecting: return Tokens.warning
        case .failed: return Tokens.danger
        case .offline, .idle: return Tokens.textGroupedSecondary
        }
    }

    private var latencyText: String {
        guard let rtt = app.effectiveRTT else { return "—" }
        return "\(rtt) ms"
    }

    // MARK: Chat

    private var chatSection: some View {
        Section {
            Toggle(isOn: $dismissKeyboardOnSend) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Close keyboard after sending")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text("Puts the keyboard away when a message goes, so the reply is not half hidden.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
            }
            .tint(Tokens.success)
            .accessibilityIdentifier("chatCloseKeyboardAfterSend")
            .duneFocusQuiet()

            Toggle(isOn: $model.showReasoning) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Show reasoning")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text("The model's thinking, above each answer.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
            }
            .tint(Tokens.success)
            .duneFocusQuiet()

            Toggle(isOn: $model.reasoningExpandedByDefault) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Expand reasoning automatically")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text("Open the model's thinking on arrival instead of a tap.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
            }
            .tint(Tokens.success)
            .duneFocusQuiet()

            // One host-wide switch, not a per-bot effort level: the owner asked for every harness
            // and provider to stop thinking. The host writes it and every turn obeys it, so the
            // toggle reads the host's answer instead of keeping a local copy that could disagree.
            Toggle(isOn: Binding(get: { reasoningOff },
                                 set: { off in Task { await applyReasoning(off) } })) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Disable reasoning")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text("Turn the model's thinking off before it answers, wherever the harness offers it.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
            }
            .tint(Tokens.success)
            .disabled(!reasoningLoaded)
            .accessibilityIdentifier("chatDisableReasoning")
            .duneFocusQuiet()

            Toggle(isOn: $model.showToolCalls) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Show tool calls")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text("A card for every command the bot runs, with its result. Off hides them from the chat.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
            }
            .tint(Tokens.success)
            .duneFocusQuiet()

            // "Start a new chat after": the ceiling a bot's one conversation is rolled at. A menu
            // picker inside the row, the shape iOS uses for a short list of choices — and the
            // sentence under it says **moves**, because nothing is deleted.
            Picker(selection: Binding(get: { model.botChatCeiling },
                                      set: { model.botChatCeiling = $0 })) {
                ForEach(BotChatCeiling.choices, id: \.self) { choice in
                    Text(BotChatCeiling.label(choice)).tag(choice)
                }
            } label: {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Start a new chat after")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text(BotChatCeiling.explanation)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                }
            }
            .accessibilityIdentifier("chatCeilingPicker")
            .duneFocusQuiet()
        } header: {
            sectionHeader("Chat")
        }
    }

    // MARK: Voice

    /// The host's voice providers: which one hears, which one speaks, and the keys for each.
    ///
    /// The keys go *to the host* — `PUT /v1/settings/voice` writes the daemon's own `.env` — because
    /// the machine that calls Groq, ElevenLabs, OpenAI and Gemini is the daemon, not this phone. A
    /// field starts empty on every visit and is cleared the moment the host accepts, since the host
    /// never sends a key back: there is nothing here to seed it from, and nothing to leak.
    @State private var voice: VoiceSettings?
    @State private var voiceStt = ""
    @State private var voiceTts = ""
    @State private var voiceDrafts: [String: String] = [:]
    /// The speaking provider's catalogue. Empty leaves the picker away.
    @State private var voiceOptions: [VoiceOption] = []
    @State private var voiceBusy = false
    @State private var voiceError: String?

    private var voiceSection: some View {
        Section {
            if let settings = voice {
                Picker(selection: Binding(get: { voiceStt.isEmpty ? settings.sttProvider : voiceStt },
                                          set: { id in Task { await saveVoice(stt: id) } })) {
                    ForEach(settings.listeningProviders) { provider in
                        Text(provider.label).tag(provider.id)
                    }
                } label: {
                    voicePickerLabel("Hears", detail: "Turns your speech into text.")
                }
                .accessibilityIdentifier("voiceSttPicker")
                .duneFocusQuiet()

                Picker(selection: Binding(get: { voiceTts.isEmpty ? settings.ttsProvider : voiceTts },
                                          set: { id in Task { await saveVoice(tts: id) } })) {
                    ForEach(settings.speakingProviders) { provider in
                        Text(provider.label).tag(provider.id)
                    }
                } label: {
                    voicePickerLabel("Speaks", detail: "Reads the bot's replies aloud.")
                }
                .accessibilityIdentifier("voiceTtsPicker")
                .duneFocusQuiet()

                // The voice belongs to the provider that speaks, so the row appears only while
                // that provider holds a key. Empty catalogue means no picker: a host that cannot
                // list voices says nothing here rather than drawing an empty choice.
                if let provider = settings.provider(settings.ttsProvider),
                   provider.configured,
                   !voiceOptions.isEmpty {
                    Picker(selection: Binding(
                        get: { settings.ttsVoice.isEmpty ? (voiceOptions.first?.id ?? "") : settings.ttsVoice },
                        set: { id in Task { await saveVoice(ttsVoice: id) } })) {
                        ForEach(voiceOptions) { option in
                            Text(option.name).tag(option.id)
                        }
                    } label: {
                        voicePickerLabel("Voice", detail: "Which \(provider.label) voice reads aloud.")
                    }
                    .accessibilityIdentifier("voiceTtsVoicePicker")
                    .duneFocusQuiet()
                }

                ForEach(settings.providers) { provider in
                    voiceKeyRow(provider)
                }
            } else {
                HStack(spacing: 10) {
                    if voiceError == nil { ProgressView() }
                    Text(voiceError ?? "Reading the host's voice settings…")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(voiceError == nil ? Tokens.textGroupedSecondary : Tokens.danger)
                }
                .listRowBackground(Tokens.surface)
            }
        } header: {
            sectionHeader("Voice")
        } footer: {
            Text(voice?.detail ?? "Voice needs one key for hearing and one for speaking, both on the host.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    private func voicePickerLabel(_ title: String, detail: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(Tokens.textPrimary)
            Text(detail)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)
        }
    }

    /// One provider: what it can do, whether it holds a key, and the field that replaces it. The
    /// save button only exists while there is something typed, so an empty field cannot overwrite a
    /// stored key with nothing.
    @ViewBuilder
    private func voiceKeyRow(_ provider: VoiceProviderStatus) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(provider.label)
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textPrimary)
                Text(provider.configured ? "key set" : "no key")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(provider.configured ? Tokens.success : Tokens.textMuted)
                Spacer(minLength: 8)
                if provider.configured {
                    Button("Remove") { Task { await saveVoice(clear: provider.id) } }
                        .font(TypeScale.font(TypeScale.caption))
                        .buttonStyle(.plain)
                        .foregroundStyle(Tokens.danger)
                        .disabled(voiceBusy)
                        .duneFocusQuiet()
                }
            }
            Text(provider.stt && provider.tts ? "Speech to text and text to speech."
                 : provider.stt ? "Speech to text." : "Text to speech.")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)
            SecureField(provider.configured ? "Replace the key" : "Paste the key",
                        text: Binding(get: { voiceDrafts[provider.id] ?? "" },
                                      set: { voiceDrafts[provider.id] = $0 }))
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .textContentType(.password)
                .font(.system(size: TypeScale.md, design: .monospaced))
                .accessibilityIdentifier("voiceKey-\(provider.id)")
            if !(voiceDrafts[provider.id] ?? "").isEmpty {
                Button {
                    Task { await saveVoice(provider: provider.id) }
                } label: {
                    Text("Save \(provider.label) key")
                        .font(TypeScale.font(TypeScale.label, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                }
                .buttonStyle(.plain)
                .disabled(voiceBusy)
                .duneFocusQuiet()
            }
        }
        .listRowBackground(Tokens.surface)
    }

    private func loadVoice() async {
        do {
            let settings = try await model.voiceSettings()
            voice = settings
            voiceStt = settings.sttProvider
            voiceTts = settings.ttsProvider
            voiceError = nil
        } catch {
            voice = nil
            voiceError = "This host does not answer its voice settings — update the host to set keys here."
        }
        await loadVoiceOptions()
    }

    /// The active provider's voices. A provider whose list cannot be reached, or a host without
    /// the route, simply leaves the picker away.
    private func loadVoiceOptions() async {
        guard let settings = voice,
              let provider = settings.provider(settings.ttsProvider),
              provider.configured else {
            voiceOptions = []
            return
        }
        voiceOptions = (try? await model.voiceOptions()) ?? []
    }

    /// One save, one answer. The host returns what it now enforces, so the pane draws that instead
    /// of a local guess, and the typed key is dropped from this view the moment it is accepted.
    private func saveVoice(provider: String? = nil, clear: String? = nil,
                           stt: String? = nil, tts: String? = nil,
                           ttsVoice: String? = nil) async {
        guard !voiceBusy else { return }
        var keys: [String: String] = [:]
        if let provider,
           let typed = voiceDrafts[provider]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !typed.isEmpty {
            keys[provider] = typed
        }
        voiceBusy = true
        defer { voiceBusy = false }
        do {
            let updated = try await model.setVoiceSettings(keys: keys,
                                                           clear: clear.map { [$0] } ?? [],
                                                           sttProvider: stt,
                                                           ttsProvider: tts,
                                                           ttsVoice: ttsVoice)
            voice = updated
            voiceStt = updated.sttProvider
            voiceTts = updated.ttsProvider
            if let provider { voiceDrafts[provider] = "" }
            voiceError = nil
            // A provider change changes whose catalogue the picker shows.
            await loadVoiceOptions()
        } catch {
            voiceError = "The host did not accept that change."
        }
    }

    // MARK: Devices

    /// One row. The list itself lives on its own screen; it is reference material, not a
    /// setting.
    private var devicesSection: some View {
        Section {
            NavigationLink {
                DevicesScreen()
            } label: {
                HStack(spacing: 12) {
                    Image(systemName: "laptopcomputer.and.iphone")
                        .font(.system(size: 14, weight: .regular))
                        .foregroundStyle(Tokens.textMuted)
                        .frame(width: 26, height: 26)
                        .background(
                            RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                                .fill(Tokens.control)
                        )

                    VStack(alignment: .leading, spacing: 2) {
                        Text("Devices")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textPrimary)

                        Text(devicesDetail)
                            .font(TypeScale.font(TypeScale.label))
                            .foregroundStyle(Tokens.textGroupedSecondary)
                            .lineLimit(1)
                    }
                }
                .padding(.vertical, 2)
            }
            .duneFocusQuiet()
        } header: {
            sectionHeader("Devices")
        } footer: {
            Text("Every device the host still accepts. Revoking one is permanent.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    private var devicesDetail: String {
        guard app.isPaired else { return "Sign in to this phone’s host first" }
        if app.devicesLoading && app.devices.isEmpty { return "Loading…" }
        let active = app.devices.filter { !$0.revoked }.count
        if app.devices.isEmpty { return "None listed by the host" }
        return active == 1 ? "1 device with access" : "\(active) devices with access"
    }

    // MARK: Diagnostics

    /// Where the app explains itself.
    ///
    /// Every failure the user can see is a sentence in this app; the reason is in the log behind
    /// this row. It is one row because a log is a tool, not a setting — nothing here changes how
    /// the app behaves.
    private var diagnosticsSection: some View {
        Section {
            Button {
                showLog = true
            } label: {
                HStack(spacing: 12) {
                    Image(systemName: "doc.text.magnifyingglass")
                        .font(.system(size: 14, weight: .regular))
                        .foregroundStyle(Tokens.textMuted)
                        .frame(width: 26, height: 26)
                        .background(
                            RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                                .fill(Tokens.control)
                        )

                    VStack(alignment: .leading, spacing: 2) {
                        Text("View log")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textPrimary)

                        Text("What this app did, and where it failed.")
                            .font(TypeScale.font(TypeScale.label))
                            .foregroundStyle(Tokens.textGroupedSecondary)
                            .lineLimit(1)
                    }

                    Spacer(minLength: 8)

                    Image(systemName: "chevron.right")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Tokens.textTertiary)
                }
                .padding(.vertical, 2)
            }
            .duneFocusQuiet()
        } header: {
            sectionHeader("Diagnostics")
        } footer: {
            Text("When something goes wrong, copy the line at the time it happened.")
                .font(TypeScale.font(TypeScale.label))
        }
    }

    /// The facts a reader needs before the first log line: which build, on what, against which
    /// host, over which connection.
    private var logHeader: String {
        let version = bundleValue("CFBundleShortVersionString")
        let system = UIDevice.current.systemName + " " + UIDevice.current.systemVersion
        // One number, not two: the build IS the version's last part (0.1.732 = build 732), so a
        // header that printed both read as two facts that disagreed.
        return "Dunebot \(version)\n\(system) · host: \(app.hostLabel) · \(app.visibleConnection.label)"
    }

    // MARK: About

    /// The one row that asks the feed on demand.
    ///
    /// A manual check is never throttled and never suppressed by an earlier "not now", which is the
    /// whole point of the row: the user asking is the user overriding what the app decided for them.
    private var updateSection: some View {
        Section {
            CheckForUpdatesRow(updates: app.updates)
                .listRowBackground(Tokens.surface)
        } header: {
            sectionHeader("Updates")
        }
    }

    private var aboutSection: some View {
        Section {
            LabeledContent {
                Text(bundleValue("CFBundleShortVersionString"))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .monospacedDigit()
            } label: {
                Text("Version").font(TypeScale.font(TypeScale.md))
            }

            LabeledContent {
                Text(bundleValue("CFBundleVersion"))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .monospacedDigit()
            } label: {
                Text("Build").font(TypeScale.font(TypeScale.md))
            }

            LabeledContent {
                Text(protocolText)
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .monospacedDigit()
            } label: {
                Text("Protocol").font(TypeScale.font(TypeScale.md))
            }
        } header: {
            sectionHeader("About")
        }
    }

    /// `nil` when the key is missing (a preview or a test host), which is printed as "—"
    /// rather than a number this build does not have.
    private func bundleValue(_ key: String) -> String {
        guard let value = Bundle.main.infoDictionary?[key] as? String,
              !value.trimmingCharacters(in: .whitespaces).isEmpty else { return "—" }
        return value
    }

    /// `0` on the host side means "not reported", so it is not printed as a version.
    private var protocolText: String {
        guard let version = app.store.host?.protocolVersion, version > 0 else { return "—" }
        return "\(version)"
    }

    private func sectionHeader(_ text: String) -> some View {
        Text(text)
            .font(TypeScale.font(TypeScale.label))
            .foregroundStyle(Tokens.textGroupedSecondary)
            .textCase(nil)
    }
}

/// One settings subpage: the root is an index of tasks, and each section keeps the same grouped
/// List chrome it had when the root held everything.
private struct SettingsDetail<Content: View>: View {
    let title: String
    let content: Content

    init(title: String, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        List { content }
            .listStyle(.insetGrouped)
            .scrollContentBackground(.hidden)
            .background(Tokens.canvas)
            .navigationTitle(title)
    }
}

// MARK: - Check for Updates

/// The Settings row: the build this phone is running, and a way to ask the feed right now.
///
/// It observes the checker itself rather than the app environment, so a feed answer redraws one row
/// instead of the whole settings list.
struct CheckForUpdatesRow: View {
    @ObservedObject var updates: UpdateChecker

    var body: some View {
        Button {
            Haptics.impact()
            Task { await updates.check(manual: true) }
        } label: {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Check for Updates")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                    Text(detail)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textGroupedSecondary)
                        .monospacedDigit()
                }
                Spacer(minLength: 8)
                if updates.isChecking {
                    ProgressView()
                        .controlSize(.small)
                        .tint(Tokens.textMuted)
                }
            }
        }
        .accessibilityIdentifier("checkForUpdates")
        .duneFocusQuiet()
    }

    /// The build is always named: a person deciding about an update wants to know which one they
    /// have, and "up to date" alone never says that.
    ///
    /// Every finished check reports what it established, because the row used to answer the same
    /// thing — just the build — for five different facts: current, feed unreachable, newest entry
    /// not installable here, this build declined, or a press folded into a check already running.
    /// A press followed by "Build 692" reads as "up to date" whatever happened, which is how a real
    /// 693 went unnoticed. "Up to date" is now printed for exactly one case: a fresh document whose
    /// newest installable build is this one or older (see `UpdateChecker.CheckOutcome`).
    private var detail: String {
        if updates.isChecking { return "Checking…" }
        let mine = "this version (\(updates.currentBuild))"
        switch updates.outcome {
        case .offered(let available)?:
            return "\(available.version) available · \(mine)"
        case .upToDate?:
            return "Up to date · \(mine)"
        case .notInstallable(let advertised)?:
            return "Build \(advertised) is not installable here · \(mine)"
        case .unreachable?:
            return "Could not check · \(mine)"
        case .declined(let declined)?:
            return "Build \(declined) is being ignored · \(mine)"
        case nil:
            return "Build \(updates.currentBuild)"
        }
    }
}

// MARK: - Settings, as a sheet

/// Settings where the app actually presents it: as the bot list's sheet.
///
/// The stack is created **here**, at the presentation boundary, and not inside `SettingsScreen`.
/// A sheet is its own presentation context — it does not inherit the `NavigationStack` it was
/// presented from — so a `SettingsScreen` put into a sheet bare left every `NavigationLink` row
/// with no navigation container to resolve against. SwiftUI draws such a link disabled and a tap
/// does nothing, which is one report with two faces: "Storage/Caching is greyed out and cannot be
/// changed" and "Devices is greyed out and I cannot remove paired devices" (both rows had already
/// loaded their data — `.task` on the parent still runs — so they showed live subtitles while
/// being inert).
///
/// The Done button belongs to the sheet, not to the screen: `SettingsScreen` can push two levels
/// down (Caching, Devices), and a sheet whose only exit is the swipe gesture is a trap. Pushed
/// screens get the system's back button from this same stack.
struct SettingsSheet: View {
    @ObservedObject var model: AppModel
    @EnvironmentObject private var app: AppEnvironment
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            SettingsScreen(model: model)
                // The manual check is made in here, so the card it produces has to be presented in
                // here. Presented from the shell behind this sheet, it was queued and did not appear
                // until Settings was closed — the report that reads as "no download button, double
                // tap does nothing, and then the modal shows up after closing the pane".
                .updatePrompt(app.updates, host: .settings)
                .onDisappear {
                    // Settings went away while the card was still up: the offer continues over the
                    // app instead of disappearing with the sheet it was attached to. Nothing is
                    // recorded as "not now" here — the user did not answer.
                    app.updates.rehost(.root)
                }
                .toolbar {
                    ToolbarItem(placement: .topBarLeading) {
                        Button("Done") { dismiss() }
                            .accessibilityIdentifier("settings.done")
                            .duneFocusQuiet()
                    }
                }
        }
    }
}

// MARK: - Devices

/// The device list, one screen down.
///
/// Revoking is one-way on the bridge, so the row offers `Revoke` behind a confirmation and then
/// lands in a revoked state rather than pretending it can be switched back on. A revoked row offers
/// the other one-way verb, `Remove`, which deletes its record from the host.
struct DevicesScreen: View {
    @EnvironmentObject private var app: AppEnvironment

    /// The one confirmation this screen can be waiting on.
    ///
    /// One enum rather than two `confirmationDialog` modifiers on the same list: two dialogs
    /// attached to one view is a stacked-presentation hazard, and a screen that can only be waiting
    /// for one answer has no use for two flags.
    private enum Prompt {
        case revoke(PairedDevice)
        case remove(PairedDevice)
        case cleanup(PairedHost)

        var title: String {
            switch self {
            case .revoke(let device): return "Revoke \(device.name)?"
            case .remove(let device): return "Remove \(device.name)?"
            case .cleanup: return "Revoke and remove all other devices?"
            }
        }

        var message: String {
            switch self {
            case .revoke:
                return "The host deletes this device's refresh token immediately, and any open websocket ticket stops working."
            case .cleanup:
                return "Every other device signed in to this host will lose access and its saved record will be removed, including already revoked devices. This phone stays signed in. Uploaded files tied to removed sessions may also be deleted. Other devices must sign in again to reconnect."
            case .remove:
                return "Permanently remove this revoked device's record from the host. This does not remove any other devices."
            }
        }

        var confirmTitle: String {
            switch self {
            case .revoke: return "Revoke"
            case .remove: return "Remove device"
            case .cleanup: return "Revoke and remove others"
            }
        }

        var cancelTitle: String {
            switch self {
            case .revoke: return "Keep access"
            case .remove, .cleanup: return "Cancel"
            }
        }
    }

    @State private var prompt: Prompt?

    private var otherDeviceCount: Int {
        guard let current = app.store.host?.deviceID else { return 0 }
        return app.devices.filter { $0.deviceID != current }.count
    }

    private var canCleanUp: Bool {
        guard let current = app.store.host?.deviceID else { return false }
        return app.store.credentialSource?.identity == current
            && otherDeviceCount > 0 && app.devices.contains { $0.deviceID == current && !$0.revoked }
            && !app.devicesLoading && !app.removingDevice && !app.cleaningOtherDevices
    }

    var body: some View {
        List {
            Section {
                if let error = app.devicesError {
                    Label(error, systemImage: "exclamationmark.triangle")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.danger)
                        .padding(.vertical, 2)
                }

                ForEach(app.devices) { device in
                    deviceRow(device)
                        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                            if device.revoked {
                                Button("Remove", role: .destructive) {
                                    prompt = .remove(device)
                                }
                                .disabled(app.removingDevice || app.cleaningOtherDevices || app.store.host == nil)
                                .duneFocusQuiet()
                            }
                        }
                }

                if app.devices.isEmpty {
                    if app.devicesLoading {
                        HStack(spacing: 8) {
                            SpinningRing(color: Tokens.textMuted, size: 11, lineWidth: 1.5)
                            Text("Loading devices…")
                                .font(TypeScale.font(TypeScale.md))
                                .foregroundStyle(Tokens.textMuted)
                        }
                    } else {
                        Text(app.isPaired ? "The host listed no devices." : "Sign in to see this host’s devices.")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textMuted)
                    }
                }
            } footer: {
                Text("A signed-in device can use this host's bots and approvals. If a device is lost, revoke it here; revocation cannot be undone. To restore access, sign in again on that device. A revoked device can then be removed here for good.")
                    .font(TypeScale.font(TypeScale.label))
            }
            Section {
                Button(role: .destructive) {
                    if let host = app.store.host { prompt = .cleanup(host) }
                } label: {
                    Label(app.cleaningOtherDevices ? "Removing other devices…" : "Revoke and remove all other devices",
                          systemImage: "person.crop.circle.badge.minus")
                }
                .disabled(!canCleanUp)
                .accessibilityIdentifier("devices.removeAllOthers")
                .duneFocusQuiet()
                if let summary = app.deviceCleanupSummary {
                    Text(summary)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textMuted)
                        .accessibilityIdentifier("devices.cleanupSummary")
                }
            } footer: {
                Text("Keeps this phone signed in. Removes other active sessions and already revoked records from this host.")
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .navigationTitle("Devices")
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await app.loadDevices() }
        .task { await app.loadDevices() }
        // `presenting:` hands the dialog the prompt it was opened with, so the buttons do not
        // change underneath a dismissal.
        .confirmationDialog(prompt?.title ?? "Devices",
                            isPresented: Binding(get: { prompt != nil },
                                                 set: { if !$0 { prompt = nil } }),
                            titleVisibility: .visible,
                            presenting: prompt) { prompt in
            Button(prompt.confirmTitle, role: .destructive) { confirm(prompt) }
            .duneFocusQuiet()
            Button(prompt.cancelTitle, role: .cancel) { self.prompt = nil }
            .duneFocusQuiet()
        } message: { prompt in
            Text(prompt.message)
        }
    }

    /// One device, with the one verb that applies to it on the row.
    ///
    /// The verb used to be a `Toggle` — an access switch that could only ever go one way, since
    /// revoking is one-way on the bridge — and permanent removal existed only behind a trailing
    /// swipe, which is a gesture nobody is told about. Both actions now sit where the device is:
    /// `Revoke` while it still has access, `Remove` once it is revoked. Each one asks first.
    private func deviceRow(_ device: PairedDevice) -> some View {
        HStack(spacing: 12) {
            Image(systemName: device.platform.lowercased() == "ios" ? "iphone" : "desktopcomputer")
                .font(.system(size: 14, weight: .regular))
                .foregroundStyle(device.revoked ? Tokens.textTertiary : Tokens.textMuted)
                .frame(width: 26, height: 26)
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                        .fill(Tokens.control)
                )

            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(device.name)
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(device.revoked ? Tokens.textTertiary : Tokens.textPrimary)
                        .lineLimit(1)

                    if device.deviceID == app.store.host?.deviceID {
                        StatusChip("this phone", tone: .accent, size: .small)
                    }
                    if device.revoked {
                        StatusChip("revoked", tone: .danger, size: .small)
                    }
                }

                Text(subtitle(for: device))
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                    .lineLimit(1)

                // A refused Remove says why here, under the row it was pressed on, and the row
                // stays: the host still lists this device, so the screen must not pretend
                // otherwise.
                if let refusal = app.removeErrors[device.deviceID] {
                    Text(refusal)
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("devices.removeError.\(device.deviceID)")
                }
            }

            Spacer(minLength: 8)

            action(for: device)
        }
        .padding(.vertical, 2)
    }

    /// Revoke, or remove. Never both: a device with access has nothing to remove, and a revoked
    /// one has no access left to take away.
    @ViewBuilder
    private func action(for device: PairedDevice) -> some View {
        if device.revoked {
            Button("Remove") {
                Haptics.selection()
                prompt = .remove(device)
            }
            .buttonStyle(.borderless)
            .font(TypeScale.font(TypeScale.md))
            .foregroundStyle(Tokens.danger)
            .disabled(app.removingDevice || app.cleaningOtherDevices || app.store.host == nil)
            .accessibilityLabel("Remove \(device.name) permanently")
            .accessibilityIdentifier("devices.remove.\(device.deviceID)")
            .duneFocusQuiet()
        } else {
            Button("Revoke") {
                Haptics.selection()
                prompt = .revoke(device)
            }
            .buttonStyle(.borderless)
            .font(TypeScale.font(TypeScale.md))
            .foregroundStyle(Tokens.danger)
            .disabled(app.cleaningOtherDevices || app.removingDevice || app.store.host == nil)
            .accessibilityLabel("Revoke \(device.name)")
            .accessibilityIdentifier("devices.revoke.\(device.deviceID)")
            .duneFocusQuiet()
        }
    }

    private func subtitle(for device: PairedDevice) -> String {
        if device.revoked { return "No access · remove to clear its record" }
        let platform = device.platformLabel
        if let seen = device.lastSeenAt {
            return "\(platform) · seen \(RelativeTime.short(seen))"
        }
        return platform
    }

    /// Both verbs go through the bridge, and both end by re-reading the host's list.
    ///
    /// `AppEnvironment.revoke` flips the local row the moment the bridge answers, which is what
    /// makes the screen move immediately; the refresh after it is what turns this phone's optimism
    /// back into a fact about the host. `removeRevoked` already refreshes, so it needs nothing
    /// extra here.
    private func confirm(_ prompt: Prompt) {
        self.prompt = nil
        switch prompt {
        case .cleanup(let host):
            guard app.store.host == host else { return }
            Task { await app.revokeAndRemoveOtherDevices() }
        case .revoke(let device):
            Task {
                await app.revoke(device)
                // Revoking *this* phone unpairs it, which clears the list already; asking the host
                // for a device list we no longer have a token for would only print "not paired"
                // over the result.
                if app.isPaired { await app.loadDevices() }
            }
        case .remove(let device):
            Task { await app.removeRevoked(device) }
        }
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Settings · paired") {
    let environment = AppEnvironment.preview()
    NavigationStack {
        SettingsScreen(model: environment.model)
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
    .task { await environment.start() }
}
#endif

#if DEBUG
#Preview("Settings · unpaired") {
    let environment = AppEnvironment.preview(paired: false)
    NavigationStack {
        SettingsScreen(model: environment.model)
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
}
#endif

#if DEBUG
#Preview("Devices") {
    let environment = AppEnvironment.preview()
    NavigationStack {
        DevicesScreen()
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
    .task { await environment.start() }
}
#endif

/// The bots that never raise a banner. A quieted bot still counts on its row and in the badge —
/// the switch is about being interrupted, not about hiding that something is waiting.
struct QuietBotsScreen: View {
    @ObservedObject var model: AppModel

    var body: some View {
        List {
            Section {
                ForEach(model.bots) { bot in
                    Toggle(isOn: Binding(get: { !model.isNotificationMuted(bot.id) },
                                         set: { wantsBanners in
                                             if wantsBanners == model.isNotificationMuted(bot.id) {
                                                 Haptics.selection()
                                                 model.toggleNotificationMute(bot.id)
                                             }
                                         })) {
                        Text(bot.displayName)
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textPrimary)
                    }
                    .tint(Tokens.accent)
                    .listRowBackground(Tokens.surface)
                    .duneFocusQuiet()
                }
            }
        }
        .listStyle(.insetGrouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .navigationTitle("Quiet bots")
    }
}
