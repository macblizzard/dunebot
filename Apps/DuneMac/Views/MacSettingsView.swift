import Foundation
import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The Mac's Settings window — `⌘,`, a real `Settings` scene, not another sheet.
///
/// Three tabs, in the order the contract fixes (`docs/ENDLESS-CHAT.md` §4): how the chat behaves,
/// which bots exist, and the connection this Mac holds. The phone's Settings screen is the same
/// list of facts at a different size.
struct MacSettingsView: View {
    @ObservedObject var store: WorkspaceStore

    /// The updater action from `DuneMacApp`, forwarded to the About tab. Explicit rather than a
    /// default so a new caller has to decide what pressing "Check for Updates" does.
    let checkForUpdates: () -> Void

    @Environment(\.openWindow) private var openWindow

    /// The bot whose settings sheet is open *from this window*. Kept local rather than reusing
    /// `store.botSettingsBot`, so a sheet opened from the panel and one opened here can never
    /// fight over the same presentation slot.
    @State private var botForSettings: Bot?

    /// Which pane the sidebar has selected. The list is `SettingsSection.allCases`, so the sidebar
    /// and the switch below cannot disagree about what exists.
    @State private var section: SettingsSection = .chat

    var body: some View {
        // A vertical sidebar, not a tab strip. Thirteen panes in a horizontal bar pushed the last
        // ones behind a disclosure control — a settings window whose contents depended on its width.
        // The sidebar scrolls, the window resizes, and every pane is one click away at any size.
        HStack(spacing: 0) {
            sidebar
            Rectangle()
                .fill(Tokens.borderGrouped)
                .frame(width: 1)
            detail
                .frame(minWidth: 460, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .frame(minWidth: 820, minHeight: 500)
        .background(Tokens.canvas)
        // Settings is a separate window, so it carries its own direction: the window title, the tab
        // bar, section headers and the small buttons are drawn by AppKit and were staying dark on a
        // light palette (reported with a screenshot: white title and invisible tab labels on cream).
        .duneThemeChrome()
        // Escape and a click outside both close this window, the way every other surface in the
        // app closes. Before this, Escape here did nothing to the window and closed the sidebar
        // behind it instead (reported 2026-11-14).
        .onExitCommand {
            NSApp.keyWindow?.performClose(nil)
        }
        .background(ClosesOnResignKey().frame(width: 0, height: 0))
        .sheet(item: $botForSettings) { bot in
            MacBotSettingsSheet(model: store.model,
                                store: store,
                                bot: bot,
                                conversationIsOpen: store.model.selectedBotID == bot.id)
            .duneSheetChrome()
        }
        // Settings is its own window, outside the workspace root's environment, so the Bots tab's
        // rows and the settings sheet it opens would otherwise draw the old shape face for a bot
        // that has an avatar. Same library, same source: the store the window already observes.
        .environment(\.botAvatars, BotAvatarLibrary(avatars: store.botAvatars))
        // The version board is read once the window opens, beside the panes that read their own
        // facts on arrival. Cheap by construction — `refreshHarnesses()` drops a second call while
        // one is running — so opening Settings twice does not double the host's work.
        .task { await store.model.refreshHarnesses() }
    }
}

// MARK: - The settings model

/// Every pane in this window, with its group, its title and its icon.
///
/// One list, in three places at once: the sidebar draws it, `detail` switches on it (exhaustively,
/// so a pane cannot be added without a view), and the selection is one of its cases. A pane is
/// therefore reachable by construction — no bar can hide a pane and no case can be forgotten.
enum SettingsSection: String, CaseIterable, Identifiable {
    case chat, bots, approvals
    // The host's panes, Connection first: it is the pane a person opens to change where the app
    // points, and it is the one the sidebar's Host group starts on.
    case connection, providers, integrations, computer, desktop
    case vault, appearance, notifications, caching, jobs
    case shortcuts, about

    var id: String { rawValue }

    var title: String {
        switch self {
        case .chat: return "Chat"
        case .bots: return "Bots"
        case .approvals: return "Approvals"
        case .jobs: return "Jobs"
        case .providers: return "Agent runtimes"
        case .integrations: return "Integrations"
        case .computer: return "Computer"
        case .connection: return "Connection"
        case .desktop: return "Desktop"
        case .vault: return "Vault"
        case .appearance: return "Appearance"
        case .notifications: return "Notifications"
        case .caching: return "Caching"
        case .shortcuts: return "Shortcuts"
        case .about: return "About"
        }
    }

    var icon: String {
        switch self {
        case .chat: return "bubble.left.and.bubble.right"
        case .bots: return "person.2"
        case .approvals: return "checkmark.shield"
        case .jobs: return "clock.arrow.circlepath"
        case .providers: return "key.horizontal"
        case .integrations: return "link.badge.plus"
        case .computer: return "desktopcomputer"
        case .connection: return "bolt.horizontal"
        case .desktop: return "display"
        case .vault: return "lock.shield"
        case .appearance: return "circle.lefthalf.filled"
        case .notifications: return "bell"
        case .caching: return "internaldrive"
        case .shortcuts: return "keyboard"
        case .about: return "info.circle"
        }
    }

    var group: SettingsGroup {
        switch self {
        case .chat, .bots, .approvals: return .conversations
        case .connection, .providers, .integrations, .computer, .desktop: return .host
        case .vault, .appearance, .notifications, .caching, .jobs: return .account
        case .shortcuts, .about: return .thisMac
        }
    }
}

/// The headings the sidebar groups its rows under. The order of the cases is the order on screen.
///
/// **Host leads.** The window is about one host: its providers, its integrations, its computer and
/// the connection to it are what a person comes here to change, and the conversation panes below are
/// about the bots that already exist. Connection is the first row under it (the enum's own order),
/// because that is the pane the other four are read against.
enum SettingsGroup: String, CaseIterable, Identifiable {
    case host = "Host"
    case conversations = "Conversations"
    case account = "Account"
    case thisMac = "This Mac"

    var id: String { rawValue }
}

// MARK: - The sidebar

extension MacSettingsView {

    var sidebar: some View {
        ScrollView(.vertical) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(SettingsGroup.allCases) { group in
                    Text(group.rawValue.uppercased())
                        .font(.system(size: 10, weight: .semibold))
                        .tracking(0.7)
                        .foregroundStyle(Tokens.textMuted)
                        .padding(.horizontal, 14)
                        .padding(.top, 14)
                        .padding(.bottom, 4)

                    ForEach(SettingsSection.allCases.filter { $0.group == group }) { item in
                        sidebarRow(item)
                    }
                }
            }
            .padding(.bottom, Geometry.settingsSidebarBottomInset)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        // The window is borderless and edge-to-edge, so content that ends at the scroll view's last
        // point ends under the window's own bottom edge: the last row was cut off at the minimum
        // height (reported 2026-12-01). This is scrollable clearance — the content slides above it
        // rather than growing a gap — so every row is reachable at every window size.
        .contentMargins(.bottom, Geometry.settingsSidebarBottomInset, for: .scrollContent)
        .frame(width: 200)
        .background(Tokens.surface)
    }

    /// One row: icon and label, the selected one marked with the brand accent — a soft wash behind
    /// it and an ember rule at its leading edge, so the mark survives a theme whose accent is pale.
    private func sidebarRow(_ item: SettingsSection) -> some View {
        let selected = item == section
        return Button {
            section = item
        } label: {
            HStack(spacing: 9) {
                Image(systemName: item.icon)
                    .font(.system(size: 12, weight: .medium))
                    .frame(width: 17, alignment: .center)
                Text(item.title)
                    .font(TypeScale.font(Tokens.textSM, weight: selected ? .semibold : .regular))
                    .lineLimit(1)
                // The version board's one note at this level: how many harnesses the host says have
                // an update, beside the pane that lists them. A person who never opens the pane
                // still learns there is one waiting.
                if item == .providers {
                    HarnessUpdateBadge(model: store.model)
                }
                Spacer(minLength: 0)
            }
            .foregroundStyle(selected ? Tokens.accentText : Tokens.textSecondary)
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .background(selected ? Tokens.accentSoft : Color.clear,
                        in: RoundedRectangle(cornerRadius: 7))
            .overlay(alignment: .leading) {
                if selected {
                    RoundedRectangle(cornerRadius: 1.5)
                        .fill(Tokens.accent)
                        .frame(width: 3, height: 14)
                        .padding(.leading, 2)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 8)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
        .duneFocusQuiet()
    }

    /// The selected pane. The `switch` is exhaustive on purpose: a new case without a view is a
    /// compile error, not a blank window.
    @ViewBuilder
    var detail: some View {
        switch section {
        case .chat:
            ChatSettingsTab(store: store)
        case .bots:
            BotsSettingsTab(store: store,
                            model: store.model,
                            botForSettings: $botForSettings)
        case .approvals:
            // One switch for every bot's approval policy: about what the bots may *do*.
            ApprovalSettingsTab(store: store)
        case .jobs:
            JobsSettingsTab(store: store)
        case .providers:
            // Agent runtime sign-ins: one per driver for the whole host.
            ProvidersSettingsTab(store: store)
        case .integrations:
            // The owner's own accounts and the two host-level keys that enable them.
            IntegrationsTab(store: store)
        case .computer:
            // The Mac as a local computer: a toggle, no inbound port, no SSH.
            LocalComputerSettingsView(store: store)
        case .connection:
            ConnectionSettingsTab(store: store,
                                  openDevices: { openWindow(id: "paired-devices") })
        case .desktop:
            // The host's own desktop: what its image carries, whether the accessibility sidecar is
            // wired, and the command that changes it. A pane of its own rather than a row in
            // Connection because the command is the content, and it needs the whole width.
            DesktopSettingsPane(store: store)
        case .vault:
            // The host's vault, by name — secrets that are never shown, only named.
            VaultSettingsTab(store: store)
        case .appearance:
            AppearanceSettingsTab()
        case .notifications:
            // The *permission* is the system's, not the chat's, so it lives beside Appearance.
            NotificationsSettingsTab(store: store)
        case .caching:
            CachingSettingsTab(store: store)
        case .shortcuts:
            ShortcutsSettingsTab(center: store.shortcuts)
        case .about:
            AboutSettingsTab(store: store, checkForUpdates: checkForUpdates)
        }
    }
}

// MARK: - Chat

/// The three preferences `AppModel` persists, written straight back to it.
private struct ChatSettingsTab: View {
    @ObservedObject var store: WorkspaceStore

    /// The host's reasoning switch, read on appear and written straight through. The host owns the
    /// answer — a local preference here would let this Mac show "off" while the host still thinks.
    @State private var reasoningOff = false
    @State private var reasoningLoaded = false

    var body: some View {
        Form {
            Section {
                Toggle("Show reasoning", isOn: reasoningBinding)
                    .tint(Tokens.success)
                    .duneFocusQuiet()
                Text("The model's thinking, above each answer.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)

                Toggle("Expand reasoning automatically", isOn: reasoningExpandedBinding)
                    .tint(Tokens.success)
                    .duneFocusQuiet()
                Text("Open the model's thinking on arrival instead of a click.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)

                Toggle("Show tool calls", isOn: toolCallsBinding)
                    .tint(Tokens.success)
                    .duneFocusQuiet()
                Text("A card for every command, with its result. Off hides them from the chat.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } header: {
                Text("What the chat draws")
            }

            // One host-wide switch, not a per-bot effort level: every harness and provider stops
            // thinking before it answers. It lives beside the chat switches because that is where
            // the owner looks, but the host stores it and every turn obeys it.
            Section {
                Toggle("Disable reasoning", isOn: reasoningBinding)
                    .tint(Tokens.success)
                    .duneFocusQuiet()
                    .disabled(!reasoningLoaded)
                    .accessibilityIdentifier("chatDisableReasoning")
                Text("Turn the model's thinking off before it answers, wherever the harness offers it.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } header: {
                Text("Reasoning")
            }

            // The ceiling on one Bot Chat. Its own section because it is the one chat preference
            // that is about the conversation's *size* rather than what a row draws, and because the
            // sentence underneath is the whole reassurance: nothing is deleted.
            Section {
                Picker("Start a new chat after", selection: ceilingBinding) {
                    ForEach(BotChatCeiling.choices, id: \.self) { choice in
                        Text(BotChatCeiling.label(choice)).tag(choice)
                    }
                }
                .duneFocusQuiet()
                Text(BotChatCeiling.explanation)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            } header: {
                Text("Long conversations")
            }
            // The host's voice providers, the same section the phone's Settings → Chat draws: which
            // one hears and which one speaks, plus the keys. The keys belong to the host because the
            // daemon is what calls the providers, so both apps are writing the same `.env`.
            Section {
                if let voice {
                    Picker("Hears", selection: sttBinding(for: voice)) {
                        ForEach(voice.listeningProviders) { provider in
                            Text(provider.label).tag(provider.id)
                        }
                    }
                    .duneFocusQuiet()
                    Text("Which provider turns your speech into text.")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)

                    Picker("Speaks", selection: ttsBinding(for: voice)) {
                        ForEach(voice.speakingProviders) { provider in
                            Text(provider.label).tag(provider.id)
                        }
                    }
                    .duneFocusQuiet()
                    Text("Which provider reads the bot's replies aloud.")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)

                    // The voice belongs to the provider that speaks, so the picker appears only
                    // while that provider has a key. ElevenLabs lists the account's own voices;
                    // OpenAI and Gemini have fixed catalogues. A host that cannot list them draws
                    // no picker rather than an empty one.
                    if let provider = voice.provider(voice.ttsProvider),
                       provider.configured,
                       !voiceOptions.isEmpty {
                        Picker("Voice", selection: voiceBinding(for: voice)) {
                            ForEach(voiceOptions) { option in
                                Text(option.name).tag(option.id)
                            }
                        }
                        .duneFocusQuiet()
                        Text("Which \(provider.label) voice reads aloud.")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                    }

                    ForEach(voice.providers) { provider in
                        voiceKeyRow(provider)
                    }
                    if let voiceError {
                        Text(voiceError)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.danger)
                    }
                    Text(voice.detail)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Text(voiceError ?? "Reading the host's voice settings…")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(voiceError == nil ? Tokens.textMuted : Tokens.danger)
                }
            } header: {
                Text("Voice")
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        .task { await loadReasoning() }
        .task { await loadVoice() }
    }

    // MARK: Voice

    /// The host's answer: which provider hears and which speaks, and whether each has a key.
    @State private var voice: VoiceSettings?
    /// One field per provider, holding only what was typed in this window. Nothing seeds it — the
    /// host never sends a key back — and it is cleared the moment the host accepts.
    @State private var voiceDrafts: [String: String] = [:]
    /// The speaking provider's catalogue, fetched when the section loads and after a save. Empty
    /// means "no picker", not "no voices": a host that cannot list them draws nothing.
    @State private var voiceOptions: [VoiceOption] = []
    @State private var voiceBusy = false
    @State private var voiceError: String?

    @ViewBuilder
    private func voiceKeyRow(_ provider: VoiceProviderStatus) -> some View {
        // Fixed label and state columns, one flexible field, and a reserved slot for the buttons:
        // the field is the same width on every row. Letting the buttons take their width out of the
        // HStack made a row with "Remove" draw a shorter field than one without, and the four rows
        // read as a staircase.
        HStack(spacing: 8) {
            Text(provider.label)
                .frame(width: 90, alignment: .leading)
            Text(provider.configured ? "key set" : "no key")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(provider.configured ? Tokens.success : Tokens.textMuted)
                .frame(width: 56, alignment: .leading)
            SecureField(provider.configured ? "Replace the key" : "Paste the key",
                        text: Binding(get: { voiceDrafts[provider.id] ?? "" },
                                      set: { voiceDrafts[provider.id] = $0 }))
                .textFieldStyle(.roundedBorder)
                .font(.system(size: TypeScale.sm, design: .monospaced))
                .frame(maxWidth: .infinity)
                .accessibilityIdentifier("voiceKey-\(provider.id)")
            // The slot keeps the buttons off the field's width, and `minWidth` lets it grow if a
            // large text size needs more than the reserved room rather than overlapping the field.
            HStack(spacing: 8) {
                if !(voiceDrafts[provider.id] ?? "").isEmpty {
                    Button("Save") { Task { await saveVoice(provider: provider.id) } }
                        .disabled(voiceBusy)
                        .duneFocusQuiet()
                }
                if provider.configured {
                    Button("Remove") { Task { await saveVoice(clear: provider.id) } }
                        .disabled(voiceBusy)
                        .duneFocusQuiet()
                }
            }
            .frame(minWidth: 152, alignment: .trailing)
        }
        Text(provider.stt && provider.tts ? "Speech to text and text to speech."
             : provider.stt ? "Speech to text." : "Text to speech.")
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.textMuted)
    }

    private func sttBinding(for settings: VoiceSettings) -> Binding<String> {
        Binding(get: { settings.sttProvider },
                set: { id in Task { await saveVoice(stt: id) } })
    }

    private func ttsBinding(for settings: VoiceSettings) -> Binding<String> {
        Binding(get: { settings.ttsProvider },
                set: { id in Task { await saveVoice(tts: id) } })
    }

    private func voiceBinding(for settings: VoiceSettings) -> Binding<String> {
        Binding(get: { settings.ttsVoice.isEmpty ? (voiceOptions.first?.id ?? "") : settings.ttsVoice },
                set: { id in Task { await saveVoice(ttsVoice: id) } })
    }

    private func loadVoice() async {
        do {
            voice = try await store.model.voiceSettings()
            voiceError = nil
        } catch {
            voice = nil
            voiceError = "This host does not answer its voice settings — update the host to set keys here."
        }
        await loadVoiceOptions()
    }

    /// The active provider's catalogue. Failure is not an error box: a provider whose list cannot
    /// be reached (or a host that predates the route) simply leaves the picker away.
    private func loadVoiceOptions() async {
        guard let settings = voice,
              let provider = settings.provider(settings.ttsProvider),
              provider.configured else {
            voiceOptions = []
            return
        }
        voiceOptions = (try? await store.model.voiceOptions()) ?? []
    }

    /// One write, one answer from the host, and the typed key dropped from this window either way —
    /// a failure is reported in a sentence, never retried silently with the key still in a field.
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
            voice = try await store.model.setVoiceSettings(keys: keys,
                                                           clear: clear.map { [$0] } ?? [],
                                                           sttProvider: stt,
                                                           ttsProvider: tts,
                                                           ttsVoice: ttsVoice)
            if let provider { voiceDrafts[provider] = "" }
            voiceError = nil
            // A provider change changes whose catalogue the picker shows.
            await loadVoiceOptions()
        } catch {
            voiceError = "The host did not accept that change."
        }
    }

    private var reasoningBinding: Binding<Bool> {
        Binding(get: { reasoningOff },
                set: { off in Task { await applyReasoning(off) } })
    }

    private func loadReasoning() async {
        do {
            reasoningOff = try await store.model.reasoningDisabled()
            reasoningLoaded = true
        } catch {
            reasoningLoaded = false
        }
    }

    /// Optimistic, then the host's answer: a failed write snaps the switch back rather than leaving
    /// a state the host never accepted.
    private func applyReasoning(_ off: Bool) async {
        let previous = reasoningOff
        reasoningOff = off
        do {
            reasoningOff = try await store.model.setReasoningDisabled(off)
        } catch {
            reasoningOff = previous
        }
    }

    private var reasoningExpandedBinding: Binding<Bool> {
        Binding(get: { store.model.reasoningExpandedByDefault },
                set: { store.model.reasoningExpandedByDefault = $0 })
    }

    private var toolCallsBinding: Binding<Bool> {
        Binding(get: { store.model.showToolCalls },
                set: { store.model.showToolCalls = $0 })
    }

    /// The ceiling, read and written straight through the model: the key is the app's own
    /// `UserDefaults` document, and the roll reads the property, so a change applies on the next
    /// open without a restart.
    private var ceilingBinding: Binding<Int> {
        Binding(get: { store.model.botChatCeiling },
                set: { store.model.botChatCeiling = $0 })
    }

}

// MARK: - Bots

/// The bot settings entry point.
///
/// The panel's context menu already opens a bot's sheet; this tab is the same door with the list
/// in front of you, plus the pin/hide switches that shape the panel's order.
private struct BotsSettingsTab: View {
    @ObservedObject var store: WorkspaceStore
    /// The model is observed in its own right, not reached through `store.model`.
    ///
    /// The host's default soul is loaded in this tab's `.task`, after the first render. A view
    /// that only observed the store would never be told the answer arrived, so the box stayed
    /// empty even though `botDefaults` had the text (reported with a screenshot, 2026-12-03).
    @ObservedObject var model: AppModel
    @Binding var botForSettings: Bot?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if model.bots.isEmpty {
                emptyState
            } else {
                List {
                    ForEach(model.orderedBots) { bot in
                        row(bot)
                    }
                    if !hiddenBots.isEmpty {
                        Section("Hidden") {
                            ForEach(hiddenBots) { bot in
                                row(bot)
                            }
                        }
                    }
                    // The roster as a whole, below the bots themselves: what a new bot starts from,
                    // and a file that can rebuild all of this on another host (asked for 2026-11-15).
                    //
                    // The section header is the pane's *only* heading. The pane used to draw its own
                    // "What a new bot starts from" under a header saying "New bots start from", so
                    // the same thing was said twice (reported with a screenshot, 2026-12-01);
                    // `showsHeading: false` leaves the one in the list.
                    Section("What a new bot starts from") {
                        DefaultSoulPane(current: model.botDefaults.soul.text,
                                        builtIn: model.botDefaults.builtIn,
                                        present: model.botDefaults.soul.present,
                                        readFailed: model.botDefaultsReadFailed,
                                        isBusy: model.rosterBusy,
                                        showsHeading: false,
                                        save: { await model.saveDefaultSoul($0) },
                                        onChange: { await model.loadBotDefaults() })
                    }
                    Section("Backup") {
                        BackupPane(botCount: model.bots.count,
                                   export: { await model.backupArchive() },
                                   preview: { await model.previewImport($0, mode: $1) },
                                   apply: { await model.applyImport($0, mode: $1) },
                                   prompt: { await model.importPromptText() })
                    }
                }
                .scrollContentBackground(.hidden)
            }
        }
        .background(Tokens.canvas)
        .task { await model.loadBotDefaults() }
    }

    private var hiddenBots: [Bot] {
        model.bots.filter { model.isHidden(botID: $0.id) }
    }

    private func row(_ bot: Bot) -> some View {
        HStack(spacing: 10) {
            // A bot always has a face — the one stored for it, or the body its id draws — so this
            // row never falls back to initials.
            BotAvatarView(identity: bot.id, color: store.botFaces[bot.id]?.raw, size: 24, animates: false)

            VStack(alignment: .leading, spacing: 1) {
                Text(bot.displayName)
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                Text(subtitle(for: bot))
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)
            }

            Spacer(minLength: 8)

            if model.isHidden(botID: bot.id) {
                TextButton("Show", tone: Tokens.accentText) { model.toggleHidden(botID: bot.id) }
            } else {
                Toggle("Pinned", isOn: Binding(
                    get: { model.isPinned(botID: bot.id) },
                    set: { _ in model.togglePin(botID: bot.id) }))
                    .toggleStyle(.checkbox)
                    .duneFocusQuiet()
            }

            Button("Settings") { botForSettings = bot }
            .duneFocusQuiet()
        }
        .padding(.vertical, 2)
    }

    private func subtitle(for bot: Bot) -> String {
        if let description = bot.description, !description.isEmpty { return description }
        return bot.id == bot.displayName ? "Dunebot profile" : bot.id
    }

    private var emptyState: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(store.isPaired ? "No bots listed yet." : "Not signed in.")
                .font(TypeScale.font(Tokens.textMD, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)
            Text(store.isPaired
                 ? "Connect to the host, or check again if it answered with no profiles."
                 : "Sign in to your host; its bots are what this app talks to.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

// MARK: - Connection

/// Host, state, latency — the facts that explain whether a message gets through — then **three**
/// actions: connect a server, manage the host's devices, sign out.
///
/// It used to be six: Disconnect, Connect, Connect a new server…, Sign in…, Manage Devices… and
/// Sign out, stacked in one ragged column where two of them were the same door (reported with a
/// screenshot, 2026-12-01). Disconnect went because the wire redials by itself and the menu bar
/// still carries the command; Sign in went because signing in **is** what Connect a server does
/// when the host is saved but signed out — that step lists the saved hosts beside the address
/// field. Device management is one button: the list is reference material on its own window, and
/// it has to be readable while the socket is down.
private struct ConnectionSettingsTab: View {
    @ObservedObject var store: WorkspaceStore
    let openDevices: () -> Void

    @State private var confirmingUnpair = false
    /// The connect step on its own, adding a host beside the first — or signing one back in. The
    /// host is installed already, so step one is not repeated.
    @State private var showAddHost = false
    /// The saved host being renamed, and what the alert's field holds. `nil` closes the alert.
    @State private var renamingHost: SavedHostRow?
    @State private var renameText = ""
    /// Whether this Mac holds the container the app installs. Only that host can be removed from
    /// here: a host somebody runs by hand is not this pane's to delete.
    @State private var localHostExists = false
    @State private var confirmingRemove = false
    @State private var removingLocalHost = false
    /// Why a removal failed, in the Mac's own words — Docker's last line is the useful one.
    @State private var removalFailure: String?
    /// Copied-command feedback for the instructions folded away at the bottom.
    @State private var copied: String?
    @State private var showSetupInstructions = false

    private var host: String { store.pairing?.displayHost ?? store.model.hostName }

    var body: some View {
        Form {
            Section {
                HStack(spacing: 10) {
                    Avatar(host, size: .small, presence: presence)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(host).foregroundStyle(Tokens.textPrimary)
                        Text(store.model.connection.label)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                    }
                    Spacer(minLength: 8)
                    Text(latencyText)
                        .font(Tokens.mono)
                        .foregroundStyle(Tokens.textMuted)
                }
                // One press takes the host away again, and only for the host this app installed on
                // this Mac: the container is the whole host, so its row is where that lives. The
                // pressure is a confirmation, not this control — the dialog says what survives.
                if localHostExists && isThisMacHost {
                    Button(removingLocalHost ? "Removing" : "Remove this host",
                           role: .destructive) { confirmingRemove = true }
                    .disabled(removingLocalHost)
                    .duneFocusQuiet()
                    .accessibilityIdentifier("connectionRemoveHost")
                }
            } header: {
                Text("Host")
            } footer: {
                Text(store.isPaired
                     ? (store.pairing?.isAccount == true
                        ? "Signed in with an account."
                        : "Signed in with a device credential saved before pairing was removed.")
                     : "Not signed in. Enter the host's address, a username and a password.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            // The pane's whole set of verbs, and nothing else.
            Section {
                Button("Connect a server") {
                    store.connectPrefill = nil
                    showAddHost = true
                }
                .duneFocusQuiet()

                Button("Manage Devices", action: openDevices)
                    .disabled(!store.isPaired)
                    .duneFocusQuiet()

                if store.isPaired {
                    Button(store.pairing?.isAccount == true ? "Sign out" : "Sign out this device",
                           role: .destructive) { confirmingUnpair = true }
                    .duneFocusQuiet()
                }
            } header: {
                Text("This Mac")
            }

            // Every host this Mac knows, signed in or not. The active one is the app; the others are
            // one press away, and a signed-out row says so instead of looking connected. A row is a
            // door, not a button pile: its one quiet control forgets the host.
            if !store.hostRows.isEmpty {
                Section("Saved hosts") {
                    ForEach(store.hostRows) { row in
                        savedHostRow(row)
                    }
                }
            }

            // The host-installation instructions, still where a person looks later. Folded away
            // because this screen is used for connecting, not for re-reading an installation. Not
            // an action row: it is a disclosure, and it is why the pane has three buttons rather
            // than four.
            Section {
                DisclosureGroup("Setting up a host", isExpanded: $showSetupInstructions) {
                    VStack(alignment: .leading, spacing: 10) {
                        Text(OnboardingGuide.installExplainer)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                        SetupCommandRow(command: OnboardingGuide.composeCommand,
                                        caption: "Requires Docker.",
                                        copied: $copied)
                        Text(OnboardingGuide.firstOpenNote)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                        SetupCommandRow(command: OnboardingGuide.setupURL,
                                        caption: nil,
                                        copied: $copied)
                        Text(OnboardingGuide.tailnetNote)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.vertical, 4)
                }
            }

        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
        // Read once per visit: whether this Mac holds the container the app installs. It decides
        // whether "Remove this host" is on the card at all.
        .task {
            localHostExists = await LocalHostInstaller.localHostContainerExists()
        }
        // Step two only: the host is installed already, so the connect form is the whole of it.
        .sheet(isPresented: $showAddHost) {
            OnboardingView(store: store, flow: .anotherHost)
                .frame(minWidth: 520, minHeight: 520)
                .duneSheetChrome()
        }
        .alert("Rename host", isPresented: Binding(get: { renamingHost != nil },
                                                   set: { if !$0 { renamingHost = nil } })) {
            TextField("Name", text: $renameText)
            Button("Save") { renameSavedHost() }
                .duneFocusQuiet()
            Button("Cancel", role: .cancel) { renamingHost = nil }
                .duneFocusQuiet()
        } message: {
            Text("The name this Mac calls the host — in the saved list, the sidebar and the window. "
                 + "Its address and its sign-in are untouched.")
        }
        .confirmationDialog("Remove the host from this Mac?",
                            isPresented: $confirmingRemove,
                            titleVisibility: .visible) {
            Button("Remove host", role: .destructive) { Task { await removeLocalHost() } }
                .duneFocusQuiet()
            Button("Cancel", role: .cancel) {}
                .duneFocusQuiet()
        } message: {
            Text("Docker deletes the \(LocalHostInstaller.container) container, its "
                 + "\(LocalHostInstaller.volume) volume — every bot, the account and every "
                 + "conversation — and the cached image. This Mac signs out and forgets the host. "
                 + "There is no undo.")
        }
        .alert("Could not remove the host",
               isPresented: Binding(get: { removalFailure != nil },
                                    set: { if !$0 { removalFailure = nil } })) {
            Button("OK") { removalFailure = nil }
                .duneFocusQuiet()
        } message: {
            Text(removalFailure ?? "")
        }
        .confirmationDialog(store.pairing?.isAccount == true ? "Sign out?" : "Unpair this Mac?",
                            isPresented: $confirmingUnpair,
                            titleVisibility: .visible) {
            Button("Sign out",
                   role: .destructive) { Task { await store.unpair() } }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) {}
            .duneFocusQuiet()
        } message: {
            Text(store.pairing?.isAccount == true
                 ? "The session is revoked on the host and forgotten on this Mac. The host stays in the saved list, signed out."
                 : "The refresh token is deleted from this Mac. The device stays in the host's list until you revoke it there.")
        }
    }

    /// One host in the list: pressing it opens that host — switching to it, reconnecting to it, or,
    /// when it is signed out, opening the connect step filled in with what is known. Exactly what
    /// the launch-time picker does, because a saved host should not behave differently depending on
    /// which screen it is listed on.
    private func savedHostRow(_ row: SavedHostRow) -> some View {
        HStack(spacing: 8) {
            Button {
                guard row.signedIn else {
                    // This window's own sheet: `isAddHostPresented` presents on the workspace
                    // behind Settings, where nobody would see it.
                    store.connectPrefill = row
                    showAddHost = true
                    return
                }
                Task { _ = await store.activate(row) }
            } label: {
                HStack(spacing: 6) {
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 6) {
                            Text(row.display)
                                .foregroundStyle(Tokens.textPrimary)
                            HostBadge(reach: row.reach)
                        }
                        Text("\(row.address) · \(row.statusLine)")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(row.signedIn ? Tokens.textMuted : Tokens.danger)
                    }
                    Spacer(minLength: 8)
                    Image(systemName: row.signedIn ? "chevron.right" : "person.crop.circle.badge.exclamationmark")
                        .font(.system(size: 10))
                        .foregroundStyle(Tokens.textTertiary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(row.display), \(row.address), \(row.statusLine)")
            .duneFocusQuiet()

            if let record = store.savedHosts.first(where: { $0.originString == row.origin }) {
                // The row's words are the app's own name for the host, so the name is where it is
                // edited — beside Forget, because both are about this row and nothing else.
                TextButton("Rename", tone: Tokens.textTertiary) {
                    renamingHost = row
                    renameText = row.display
                }
                TextButton("Forget", tone: Tokens.textTertiary) { store.forgetSavedHost(record) }
            }
        }
        .contextMenu {
            if let record = store.savedHosts.first(where: { $0.originString == row.origin }),
               row.signedIn, store.pairing?.originString != row.origin {
                // Signing out a host that is not on screen: the row stays, the credential goes.
                Button("Sign out") {
                    Task { await store.signOutSavedHost(record) }
                }
            }
        }
    }

    /// Whether the open host is the container this app installs on this Mac — the only host whose
    /// container this window may delete. Read from the origin, not from the address text: another
    /// service on loopback is a different host.
    private var isThisMacHost: Bool {
        guard let pairing = store.pairing, let origin = try? pairing.apiOrigin() else { return false }
        return origin == LocalHostInstaller.origin
    }

    /// Save the typed name on the row the alert was opened for. Empty means "back to the name the
    /// host announced", which is the store's rule for the same field.
    private func renameSavedHost() {
        guard let row = renamingHost,
              let record = store.savedHosts.first(where: { $0.originString == row.origin }) else {
            renamingHost = nil
            return
        }
        store.renameSavedHost(record, to: renameText)
        renamingHost = nil
    }

    /// Delete the host's container, then sign out and forget the row: a saved host whose container
    /// is gone is a row that can only ever say "can't reach the host".
    private func removeLocalHost() async {
        removingLocalHost = true
        defer { removingLocalHost = false }
        do {
            try await LocalHostInstaller.removeInstalledHost()
            localHostExists = false
            await store.unpair()
        } catch {
            removalFailure = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
        }
    }

    private var presence: Avatar.Presence {
        if store.model.hasPendingRequests { return .needsYou }
        if store.model.connection.isLive { return .running }
        return .idle
    }

    private var latencyText: String {
        guard let ms = store.model.latencyMS else { return "rtt —" }
        return "rtt \(ms) ms"
    }
}

// MARK: - Desktop

/// The Mac's wrapper for the shared Desktop section.
///
/// The section itself is `DesktopSettingsSection` in `Sources/DuneUI`, because the phone draws the
/// same rows from the same answer; this pane only supplies the `Form` the Mac's Settings window
/// groups its panes in, and the client the section reads through.
private struct DesktopSettingsPane: View {
    @ObservedObject var store: WorkspaceStore

    var body: some View {
        // Resolved here, on the main actor, then handed over as a value: the store's client reads
        // the pairing and the credential, and the section's read may run off the main actor.
        let desktop = store.desktop
        Form {
            // Read on every visit: the section caches nothing, and what it reports changes when
            // someone runs a command on the host, not when this app does anything.
            DesktopSettingsSection(load: { try await desktop.get() })
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
    }
}

// MARK: - The version board's one note

/// How many harnesses the host says have an update, beside the pane that lists them.
///
/// **Observes the model**, not the store: the board is the model's, and the store does not forward
/// its model's changes, so a badge reading it through the store would show 0 for ever. Drawn only
/// when there is something to say — a permanent "0" beside a pane name is noise.
private struct HarnessUpdateBadge: View {
    @ObservedObject var model: AppModel

    var body: some View {
        if count > 0 {
            Text("\(count)")
                .font(.system(size: 10, weight: .semibold))
                .monospacedDigit()
                .foregroundStyle(Tokens.warning)
                .padding(.horizontal, 5)
                .padding(.vertical, 1)
                .background(Tokens.warningSoft, in: Capsule())
                .accessibilityLabel(count == 1
                                    ? "1 harness update available"
                                    : "\(count) harness updates available")
        }
    }

    private var count: Int {
        model.harnessBoard.filter(\.hasUpdate).count
    }
}

// MARK: - Previews

private struct MacSettingsPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        // A preview must never start a real check against the live feed: the button is drawn, the
        // press is a no-op.
        MacSettingsView(store: store, checkForUpdates: {})
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Settings") {
    MacSettingsPreview()
}
#endif


// MARK: - Jobs

private struct JobsSettingsTab: View {
    @ObservedObject var store: WorkspaceStore

    var body: some View {
        JobsHubSheet(
            load: { try await store.model.allRoutines() },
            botName: { id in store.model.bots.first(where: { $0.id == id })?.displayName ?? id.capitalized },
            setPaused: { routine, paused in
                try await store.model.setRoutinePaused(routine.id, paused: paused, for: routine.bot)
            },
            runNow: { routine in try await store.model.runRoutineNow(routine.id, for: routine.bot) },
            delete: { routine in try await store.model.deleteRoutine(routine.id, for: routine.bot) },
            embedded: true)
            .background(Tokens.canvas)
    }
}
