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
    case providers, integrations, computer, connection, desktop
    case vault, appearance, notifications, caching
    case shortcuts, about

    var id: String { rawValue }

    var title: String {
        switch self {
        case .chat: return "Chat"
        case .bots: return "Bots"
        case .approvals: return "Approvals"
        case .providers: return "Providers"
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
        case .providers, .integrations, .computer, .connection, .desktop: return .host
        case .vault, .appearance, .notifications, .caching: return .account
        case .shortcuts, .about: return .thisMac
        }
    }
}

/// The headings the sidebar groups its rows under. The order of the cases is the order on screen.
enum SettingsGroup: String, CaseIterable, Identifiable {
    case conversations = "Conversations"
    case host = "Host"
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
        case .providers:
            // The harness logins: one per driver for the whole host.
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
            } footer: {
                // Compaction is the host's job, at its own `compression.threshold`: it compacts at
                // the start of a turn when the context crosses it. A second threshold here was an
                // opinion the app is not entitled to — and it could compact a thread the host was
                // about to.
                Text("The host compacts a conversation on its own when it nears the model's window. The header still shows how full the context is.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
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
            } footer: {
                Text("Takes effect the next time you open a bot. Never turns the roll off; the conversation then only gets faster paging, not smaller.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
        .background(Tokens.canvas)
    }

    private var reasoningBinding: Binding<Bool> {
        Binding(get: { store.model.showReasoning },
                set: { store.model.showReasoning = $0 })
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
            } header: {
                Text("Host")
            } footer: {
                // Where it is kept matters on an unsigned build: the Keychain can refuse, and then the
                // credential lives in a user-only file. Saying which one is why a relaunch is predictable.
                Text(store.isPaired
                     ? (store.pairing?.isAccount == true
                        ? "Signed in with an account. \(store.pairingStorageDescription ?? "")"
                        : "Signed in with a device credential saved before pairing was removed. \(store.pairingStorageDescription ?? "")")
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
            } footer: {
                Text("Connect a server takes an address and an account, or the password for a host already in the list that is signed out. Manage Devices lists the devices the host still trusts, so one can be revoked. Signing out forgets this host's credential and keeps it in the list — coming back is a password rather than a typed address.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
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

            // The first step's instructions, still where a person looks later. Folded away because
            // this screen is used for connecting, not for re-reading an installation. Not an action
            // row: it is a disclosure, and it is why the pane has three buttons rather than four.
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
        // Step two only: the host is installed already, so the connect form is the whole of it.
        .sheet(isPresented: $showAddHost) {
            OnboardingView(store: store, flow: .anotherHost)
                .frame(minWidth: 520, minHeight: 520)
                .duneSheetChrome()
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
                 ? "The session is revoked on the host (the logout route, best effort) and forgotten on this Mac. The host stays in the saved list, signed out — sign in again with your username and password to come back."
                 : "The refresh token is deleted from this Mac. The host stays in the saved list, signed out. The device stays in the host's list until you revoke it there.")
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
                        .foregroundStyle(Tokens.textDim)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open \(row.display), \(row.address), \(row.statusLine)")
            .duneFocusQuiet()

            if let record = store.savedHosts.first(where: { $0.originString == row.origin }) {
                TextButton("Forget", tone: Tokens.textDim) { store.forgetSavedHost(record) }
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
