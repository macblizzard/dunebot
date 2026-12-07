import AppKit
import Combine
import Foundation
import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// Everything the macOS shell owns that `AppModel` does not: the pairing, the palette, the
/// pane geometry and the per-bot drafts.
///
/// `AppModel` stays the single source of truth for what is on the wire. This type is the
/// window around it — and it is deliberately the only place that knows both a
/// `PairingAddress` and an HTTP client, so a preview can hold an `AppModel` with no
/// network anywhere near it.
///
/// **One panel, one conversation.** The Mac matches the phone: the left panel lists bots and
/// nothing else, and picking a bot opens *that bot's single conversation* through
/// `AppModel.endlessSession(for:)` — the bot's shared stored id from the bridge (cached per device
/// under `dunebot.endlessSession.<botID>`), resumed on every switch. There is no session list, no
/// session search and no session selection here; the shell never asks the host for a conversation
/// the model did not already remember.
@MainActor
final class WorkspaceStore: ObservableObject {

    // MARK: State

    /// The per-window model. Replaced when the host changes; never mutated from outside.
    @Published private(set) var model: AppModel
    @Published private(set) var pairing: PairingAddress? = nil
    /// This window's HTTP credential: `device_id` + `refresh_token`, and the 300-second access
    /// token minted from them. One per host, shared by every client — see `makeModel`.
    @Published private(set) var credential: HostCredential? = nil
    /// The sentence to show when the durable pair is gone (a refused refresh, or a saved record
    /// from the old shape). Nil while the pairing is usable.
    @Published private(set) var credentialRefusal: String? = nil
    /// Where this Mac's pairing is kept — Keychain, or the 0600 file an unsigned build falls back to.
    /// Settings reads it, because a build that cannot use the Keychain should say so rather than
    /// leave the next relaunch looking like a lost pairing.
    @Published private(set) var pairingStorage: PairingStore.Storage?

    /// The one way into a host: its address, a username and a password. Shown by the window when
    /// nothing is signed in, and from Settings afterwards.
    @Published var isSignInSheetPresented = false
    /// Every host this Mac has saved, most recent first — the picker's rows and Settings'
    /// Connection list. A record whose credential was signed out of is here too, with
    /// `hasCredential == false`; the row stays so the address does not have to be typed again.
    @Published private(set) var savedHosts: [PairingAddress] = []
    /// Several hosts are saved and the launch has not been asked which one yet. The picker is what
    /// a launch with two homes shows, because opening the first one and hiding the second is how an
    /// owner concludes the second is gone.
    @Published private(set) var isHostChoicePending = false
    /// Settings → Connection → **Add a host**: the connect step on its own, over the window.
    @Published var isAddHostPresented = false
    /// Which saved host the connect step should start on, when it was reached from a row rather
    /// than from a fresh install. Only the address and the username — never a password.
    @Published var connectPrefill: SavedHostRow? = nil
    /// The hosts this Mac has signed in to before, most recent first — names only (`KnownHosts`).
    @Published private(set) var knownHosts = KnownHosts()
    /// A sentence the sign-in sheet shows on open: the host's refusal, or why a session ended.
    @Published private(set) var signInNotice: String?
    @Published private(set) var isSigningIn = false
    @Published var isPalettePresented = false
    /// Bumped when anything asks for find-in-conversation: ⌘F / the Conversation menu's "Find in
    /// Conversation…", the bot panel's "Search this conversation" row, and the ⌘K palette's verb.
    ///
    /// `TranscriptScroll` owns the search field and its matches — they are a reading tool, not app
    /// state — so this is a request counter, not a boolean: the bar's open state lives in the pane,
    /// and a counter is what lets a *second* press express something a Bool could not. What it
    /// expresses is **toggle**: the bar is not hiding anywhere else, so ⌘F has to be the way out of
    /// it as well as the way in (reported 2026-11-16: "a second ⌘F does nothing").
    @Published private(set) var findToggleRequest = 0

    /// Bumped by a *seeded* open only — a bot-list message hit, which opens the bar already filled.
    ///
    /// Kept apart from `findToggleRequest` on purpose: a finding must open the bar every time it is
    /// clicked, never close it because it happened to be open. `findSeedRequest` names the request
    /// the seed belongs to, so a later plain press cannot replay the phrase.
    @Published private(set) var findRequest = 0
    /// The phrase the next find opened with, when it was opened *for* a finding rather than by ⌘F.
    ///
    /// Paired with `findSeedRequest` so it cannot outlive its request: a plain ⌘F afterwards must
    /// start on an empty field rather than replay the phrase of the last search a user clicked.
    @Published private(set) var findSeed = ""
    /// Which `findRequest` the seed belongs to.
    @Published private(set) var findSeedRequest = 0
    /// The bot whose settings sheet is open; `nil` closes it. The bot list's context menu, the
    /// conversation's menu and the Settings window's Bots tab all set this, so there is one
    /// sheet and one owner.
    @Published var botSettingsBot: Bot? = nil
    @Published private(set) var botFaces: [String: BotFaceChoice] = [:]
    /// The bots' own generated avatars, by bot id, from the same `bot_icons` document. A bot with
    /// one draws it everywhere instead of its picture or shape face; a bot without one is untouched.
    @Published private(set) var botAvatars: [String: BotAvatarDocument] = [:]
    @Published private(set) var botFacesError: String?
    private var iconGeneration = 0

    /// What this bot is doing, for `BotAvatarView`.
    ///
    /// Forwarded from the model's tracker rather than re-derived here: the Mac and the phone share
    /// one reducer, and a second copy in the window would be the first place they disagreed.
    func activity(for botID: BotID) -> BotAvatarActivity {
        model.activity(forBot: botID)
    }

    /// The open bot's own profile default, for the header chip.
    ///
    /// `AppModel.modelLabel` is read once per connect and per endless-session open; this asks the
    /// same profile-scoped catalogue call and is refreshed whenever the open bot changes.
    @Published private(set) var openModelLabel: String?
    @Published private(set) var sidebarWidth: CGFloat = Geometry.sidebarDefault

    /// Whether the bot panel is collapsed. Remembered between launches: a window too narrow for
    /// two panes stays narrow, and its owner should not have to hide the panel again every time.
    /// Set by an explicit Disconnect: the one thing that keeps a launch from dialling a host the
    /// user has just walked away from. Cleared by any connect.
    private var didDisconnectThisRun = false

    @Published private(set) var isSidebarHidden = UserDefaults.standard.bool(forKey: WorkspaceStore.sidebarHiddenKey)

    /// What the ⌘K panel is currently listing. One entry point — "Theme switcher" — opens the
    /// palette *in* theme mode, so the palette is not littered with six rows nobody asked for.
    enum PaletteMode { case commands, themes }
    @Published private(set) var paletteMode: PaletteMode = .commands

    /// The one confirmation the conversation needs. It lives on the store so the header's menu,
    /// the toolbar and the palette's verb can all raise the same dialog instead of three copies.
    @Published var isResetConfirmationPresented = false

    /// The conversation's own name and its archive, raised from the panel or the palette. On the
    /// store for the same reason as the reset dialog: one sheet, not one per door.
    @Published var isRenamePresented = false
    @Published var isArchiveListPresented = false

    /// Bot and room sheets live on the store so the ⌘K palette can raise them: a verb that is only
    /// reachable by remembering which corner of the sidebar hides it is not really a verb.
    @Published var isAddBotPresented = false
    @Published var isManageBotsPresented = false
    @Published var isStartGroupChatPresented = false
    @Published var isGroupChatsPresented = false

    /// Set the first time the user asks to connect, so the empty panel can tell
    /// "not signed in" apart from "signed in, but nothing loaded yet".
    @Published private(set) var connectAttempted = false

    /// **The keyboard.** One registry, one document, one object — read by the menu bar
    /// (`WorkspaceCommands`), the ⌘K palette's hint text and Settings → Shortcuts, and written only
    /// by that pane. It lives on the store because every verb the keys run is a verb of this store.
    let shortcuts = ShortcutCenter()

    /// Whether the hands-free conversation is running in the composer on screen.
    ///
    /// The loop belongs to `MacComposerBar` — one microphone per conversation, torn down with the
    /// bar — so the menu cannot read it, and a second controller is the one thing the loop forbids.
    /// The bar mirrors its loop's `isActive` here for the same reason it mirrors `isSidebarHidden`:
    /// the menu's item has to read "Stop Voice Conversation" while the conversation is open, and a
    /// title that flips is how the other state-dependent rows already say so. Nothing dispatches
    /// from this bit — the key still posts a request to the composer (`VoiceShortcutDirectory`).
    @Published private(set) var isVoiceConversationRunning = false

    /// Called by the composer when its loop opens or closes the microphone. A no-op when the
    /// answer has not changed, so a phase change inside one turn does not rebuild the menu.
    func noteVoiceConversationRunning(_ running: Bool) {
        guard isVoiceConversationRunning != running else { return }
        isVoiceConversationRunning = running
    }

    private let pairingStore = PairingStore()
    private var latencyTask: Task<Void, Never>?
    /// Unsent composer text, parked under the bot it was typed for. A draft has no profile on
    /// the host yet, so it belongs to the bot, not to a session id.
    private var drafts: [String: String] = [:]

    private static let widthKey = "dunebot.workspace.sidebarWidth"
    static let sidebarHiddenKey = "dunebot.workspace.sidebarHidden"

    /// The narrowest the bot panel may be dragged: below this a row's name and description
    /// collide with the unread dot.
    static let sidebarFloor: CGFloat = WindowLayout.sidebarFloor

    /// Retained only because the frozen UI-test fixture assigns it
    /// (`Apps/DuneMac/Testing/PreviewFixture.swift`, which this branch must not edit). The
    /// right-hand context panel is gone, so nothing in the app reads this and nothing persists it.
    @Published var showsContextPanel = false
    /// The shared desktop, as a right-hand panel. It is the same screen for every bot, so the
    /// panel is a property of the window, not of the selected bot — switching bots keeps it open
    /// and the pane re-labels itself.
    @Published var isComputerPanelPresented = false
    /// The bot's own panel on the right edge: the phone's drawer, as a pane. the house shape —
    /// the name in the header is the control, and every verb about this bot lives beside the chat
    /// rather than in a dropdown that closes after one click.
    @Published var isBotPanelPresented = false
    /// Which of the three per-bot panels is up. One at a time, like every other sheet here.
    @Published var workspaceBot: Bot?
    @Published var skillsBot: Bot?
    @Published var mcpBot: Bot?
    /// What this bot runs on a schedule — the phone's Routines row, as a sheet.
    @Published var routinesBot: Bot?
    /// The model catalogue for one bot, off the panel's Model row.
    @Published var modelBot: Bot?
    /// The owner's note for one bot, off the panel's Notes row.
    @Published var notesBot: Bot?

    /// ⌘K → "Edit this bot's soul": the SOUL editor as a route of its own, so the palette can open
    /// the editor directly instead of landing him on the settings sheet and making him find the tab.
    @Published var soulBot: Bot?
    /// The client log, from the palette. Settings → About has the same view; this reaches it without
    /// leaving the keyboard.
    @Published var isLogsPresented = false
    /// Sparkle's check, handed in by the app so the store knows nothing about the updater — the same
    /// closure the menu bar item and Settings → About use. Nil in a tree built without the package,
    /// which is why the palette row disables itself rather than lying.
    var checkForUpdates: (() -> Void)?

    /// The version Sparkle last said is waiting, or nil. Set by the app's updater delegate
    /// (`UpdateReminder`) and read by the bot panel's floor bar, which is where an available update
    /// is announced now: the launch check no longer opens a window of its own. A plain string, so
    /// the store still knows nothing about Sparkle beyond this one word.
    @Published private(set) var updateAvailable: String?

    /// True from the floor bar's press until Sparkle takes the update over, so the glyph cannot be
    /// pressed a second time while the user-initiated check is on its way to the install window.
    @Published private(set) var isInstallingUpdate = false

    /// What the updater's delegate says is (or is no longer) waiting. Nil retires the glyph and
    /// releases the press latch — the same call covers "downloaded", "cancelled" and "gone".
    func offerUpdate(_ version: String?) {
        updateAvailable = version
        if version == nil { isInstallingUpdate = false }
    }

    /// The offer the app's own checker found — the same `UpdateChecker` the phone runs, reading the
    /// same public feed. This is the reporter now, not Sparkle: Sparkle's appcast is a Pages document
    /// on a host that no longer exists, so a silent Sparkle is not evidence of being current.
    @Published private(set) var availableUpdate: AvailableUpdate?

    /// What the glyph's press opens: the feed's own download URL, taken exactly as published.
    @Published private(set) var updateDownloadURL: URL?

    /// The step an in-place install is on, or nil when none is running.
    @Published private(set) var updateInstallStep: String?

    /// Why an in-place install could not start; the download was opened instead.
    @Published public private(set) var updateInstallFailure: String?

    /// The installer itself: it owns the download and the swap script.
    private let installer = SelfInstaller()

    /// Adopt one answer from the shared checker. One call, so the glyph's word and the link behind
    /// it can never describe two different builds.
    func adoptUpdate(_ update: AvailableUpdate?) {
        availableUpdate = update
        updateDownloadURL = update?.url
        offerUpdate(update?.version)
    }

    /// The floor bar's press: open the artifact the check just found.
    ///
    /// A Mac that was sideloaded has no installer of its own, so "download" is the honest verb: the
    /// feed's URL opens in the browser and the disk image is mounted from there. Sparkle is still
    /// asked when the app has no link of its own — it is the only in-place installer — but it is no
    /// longer the thing that decides whether an update exists.
    func installAvailableUpdate() {
        guard updateAvailable != nil, !isInstallingUpdate else { return }
        if let url = updateDownloadURL {
            // **A disk image is installed, not merely opened.** It used to open in the browser and
            // stop there, leaving the owner to drag the app across by hand — "it only downloads the
            // dmg" was that. Anything else (an `.ipa`, a page) still opens where it lives.
            if url.pathExtension.lowercased() == "dmg" {
                updateInstallStep = SelfInstaller.Step.downloading.rawValue
                installer.install(dmg: url, progress: { [weak self] step in
                    self?.updateInstallStep = step.rawValue
                }, failure: { [weak self] failure in
                    // Say what happened, then do the old thing: the download still works.
                    self?.updateInstallStep = nil
                    self?.updateInstallFailure = failure.errorDescription
                    NSWorkspace.shared.open(url)
                })
                return
            }
            NSWorkspace.shared.open(url)
            return
        }
        guard let check = checkForUpdates else { return }
        isInstallingUpdate = true
        check()
    }

    /// Open one of them, closing any other: the window's one modal is shared.
    func openWorkspace(_ bot: Bot) { closePanels(); workspaceBot = bot }
    func openSkills(_ bot: Bot) { closePanels(); skillsBot = bot }
    func openMCP(_ bot: Bot) { closePanels(); mcpBot = bot }
    func openRoutines(_ bot: Bot) { closePanels(); routinesBot = bot }
    func openModel(_ bot: Bot) { closePanels(); modelBot = bot }
    func openNotes(_ bot: Bot) { closePanels(); notesBot = bot }

    /// The log sheet, closed on Escape like every other modal in this window.
    func openLogs() { isLogsPresented = true }

    private func closePanels() {
        workspaceBot = nil
        skillsBot = nil
        mcpBot = nil
        routinesBot = nil
        modelBot = nil
        notesBot = nil
    }
    /// Full screen is the panel's own verb; closing the panel drops it so the next open is a panel.
    @Published var isComputerFullScreen = false

    // MARK: Init

    /// The real app. Reads what was saved last time, and dials nothing.
    init() {
        let store = PairingStore()
        knownHosts = store.savedKnownHosts()
        let addresses = store.savedAddresses()
        savedHosts = addresses
        // Two homes and no question asked is the app opening the wrong one: a launch with more than
        // one saved host starts on the picker, whichever host happens to sort first. Read from the
        // local, not `self.savedHosts`: in an initialiser that property is not in scope until every
        // stored property is set, and one set further down would fail to compile.
        isHostChoicePending = addresses.filter(\.hasCredential).count > 1
        if let saved = store.savedAddress() {
            pairing = saved
            pairingStorage = store.storage
            // The migration. A record written before the credential split holds a one-use ticket
            // where the refresh token belongs: it can be shown and cleared, but it cannot mint
            // anything, so it is *not* reused as a bearer — the window asks for a code once.
            //
            // A record with an `.account` source is not a migration: it holds a session, and
            // `credential()` hands back a `HostCredential` that presents it (and asks for the
            // password again when the host stops accepting it).
            let restored = try? saved.credential()
            credential = restored
            credentialRefusal = restored == nil && !saved.isAccount ? PairingMigration.legacyMessage : nil
            model = WorkspaceStore.makeModel(for: saved, credential: restored)
            ClientLog.note("pairing restored from \(store.storage?.rawValue ?? "unknown")"
                           + (saved.isAccount ? " (account session)" : ""),
                           category: "pairing")
            if restored == nil {
                ClientLog.note("the saved pairing has no refresh token (a one-use ticket was stored as "
                               + "the credential) — asking for a sign-in once instead of dialling it",
                               level: .warning, category: "pairing")
            }
            wireSignOut(restored)
        } else {
            model = AppModel(client: UnpairedHostClient(), hostName: "dunebot")
        }
        restorePreferences()
    }

    /// Preview / test entry point: an `AppModel` over `PreviewHostClient`.
    init(model: AppModel, pairing: PairingAddress? = nil) {
        self.model = model
        self.pairing = pairing
        restorePreferences()
    }

    // MARK: Derived

    var isPaired: Bool { pairing != nil }

    // MARK: What the window shows before the shell

    /// A fresh install: nothing saved, nothing open. The connect screen, where the Mac can install
    /// its own host and the phone can read how to install one elsewhere.
    ///
    /// Shown **only** in that state — one host with a credential is the app, and onboarding a
    /// person who is already connected is a wall between them and their bots.
    var needsOnboarding: Bool { pairing == nil && savedHosts.isEmpty }

    /// No host open and more than one saved: which one?
    var needsHostPicker: Bool { pairing == nil && savedHosts.count > 1 && !needsOnboarding }

    /// One saved host, signed out: the connect step for it rather than a picker with one row.
    ///
    /// This is what Sign out returns to — the address is remembered, the password is not, and the
    /// screen that asks for it again is the same one that asked the first time.
    var needsSignedOutConnectStep: Bool {
        pairing == nil && savedHosts.count == 1 && !savedHosts[0].hasCredential
    }

    /// The saved hosts as rows: display name, origin, who, signed in or out, tailnet or LAN.
    var hostRows: [SavedHostRow] { savedHosts.map(\.savedRow) }

    /// Whether the launch should show its own screen at all — read by `WorkspaceRoot` once.
    var showsPreShell: Bool {
        needsOnboarding || needsHostPicker || needsSignedOutConnectStep || isHostChoicePending
    }


    /// The bot whose conversation is on screen. Nil while the list is still empty, which is
    /// what lets the panel say "no bots" rather than borrow a name.
    var selectedBot: Bot? { model.selectedBot }

    /// The chat header's name: the bot, because a bot *is* the conversation.
    ///
    /// `nil` — never the host's name — until the host has listed a bot. The host is where a bot
    /// lives, not the bot: falling back to it is the placeholder the owner saw over a conversation
    /// with no bot (and over a host whose engine never answered). The header shows a neutral empty
    /// state instead.
    var botTitle: String? {
        selectedBot?.displayName
    }

    /// ⌘0: back to the design system's own sizes.
    func resetTextSize() {
        TypeScale.factor = 1
        UserDefaults.standard.set(1.0, forKey: TypeScale.scaleDefaultsKey)
        themeVersion += 1
    }

    var canSend: Bool {
        // An attachment with no words is a message: the arrow looked live and did nothing, because
        // this gate only ever looked at the draft.
        guard model.selectedSessionID != nil else { return false }
        return !model.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || !model.pendingAttachments.isEmpty
    }

    var canInterrupt: Bool { model.isStreaming || model.sending }


    /// Open one bot's settings, from wherever the user asked for it.
    func openSettings(for bot: Bot) {
        botSettingsBot = bot
    }

    /// Ask the host for the open bot's current model, scoped to that profile.
    ///
    /// Silent on failure: no chip is honest, a stale or gateway-wide model name is the bug this
    /// replaces. Called when the workspace appears, when the bot changes, and after a settings write.
    func refreshDuneModelLabel() async {
        guard let id = model.selectedBotID else {
            openModelLabel = nil
            return
        }
        do {
            // `settled`, not `current`: the header chip names the model that will answer, and a
            // bot with no pin is on its driver's default — `current` is null there, which left the
            // chip blank on exactly the host this reads.
            let label = try await model.modelCatalog(for: id).settled?.label
            // The chip is the *open* bot's, and the owner can move while the catalogue is in
            // flight: an answer for the bot we left must not overwrite the one we are on.
            guard model.selectedBotID == id else { return }
            openModelLabel = label
        } catch {
            guard model.selectedBotID == id else { return }
            openModelLabel = nil
        }
    }

    // MARK: Bots

    /// Re-read the host's bot directory. `AppModel.start()` already does this on connect;
    /// this exists for the explicit "check again" affordance, which must not reconnect.
    func loadBots() async {
        await model.loadBots()
        // The headings are host state beside the roster: the phone may have made one, or moved a
        // bot into one, since this window last looked. Read with the list so a refresh is one act.
        await model.loadBotCategories()
        await loadBotFaces()
        // Third line of every row. Cached per bot, so a second call is free and a bot that has
        // already answered is not asked again.
        await model.loadBotPreviews()
    }

    /// Switch the workspace to another bot: its one conversation is resumed, and the composer
    /// shows the draft that was typed for it.
    ///
    /// The conversation is *resumed*, not created: `endlessSession(for:)` reads the stored id and
    /// only starts a new session when the host has forgotten the old one (4001/4007). Switching
    /// back and forth therefore never piles up empty sessions on the host.
    func selectBot(_ id: String) {
        // A room can be showing while `selectedBotID` is still the bot underneath it, so the
        // "same bot twice" guard must not fire before the room is dismissed — that guard is what
        // made the list feel dead after opening a group chat.
        let wasShowingRoom = model.activeRoom != nil
        model.closeRoom()
        // A bot whose resume never landed is selected but not open (a cold start, or a launch
        // against a host that was not up yet). The row is the only door back to it, so "same bot"
        // must mean "same open conversation", not just the same name.
        let isOpen = model.selectedSessionID != nil
        guard id != model.selectedBotID || wasShowingRoom || !isOpen else { return }
        parkDraft()
        model.draft = ""
        Task { [weak self] in
            guard let self else { return }
            await self.openConversation(for: id)
            self.model.draft = self.drafts[id] ?? ""
        }
    }

    /// Open (or resume) the selected bot's single conversation.
    ///
    /// The one door the empty chat offers, and what `connect()` calls when the wire comes up.
    func startConversation() {
        guard let id = model.selectedBotID else { return }
        Task { [weak self] in
            guard let self else { return }
            await self.openConversation(for: id)
            self.model.draft = self.drafts[id] ?? ""
        }
    }

    /// ⌥⌘↓ / ⌥⌘↑: the next or previous bot in the panel's own order, round the ring.
    ///
    /// The order is `model.orderedBots` — pinned first, hidden ones absent — so the key walks exactly
    /// what the panel draws. It wraps, because a list this short is a ring: from the last bot the
    /// next press lands on the first, which is what every tab-switching key on the platform does.
    func stepBot(_ delta: Int) {
        let bots = model.orderedBots
        guard !bots.isEmpty else { return }
        let current = model.selectedBotID.flatMap { id in bots.firstIndex { $0.id == id } }
        let next: Int
        if let current {
            next = ((current + delta) % bots.count + bots.count) % bots.count
        } else {
            next = delta >= 0 ? 0 : bots.count - 1
        }
        selectBot(bots[next].id)
    }

    // MARK: The last message

    /// The newest thing said, from either side. Tool cards and the model's reasoning are skipped:
    /// "copy the last message" must never put a shell command on the pasteboard because a tool ran
    /// after the answer.
    private var lastMessage: TranscriptEntry? {
        model.transcript.last { ($0.role == .user || $0.role == .assistant) && !$0.text.isEmpty }
    }

    /// The newest message the *owner* typed — the only kind that can be edited and resent.
    ///
    /// A message another bot sent arrives as a user row (see `BotMessageLabel`), and is not this
    /// owner's to rewrite, so it is excluded by the same test the transcript's own menu row uses.
    private var lastOwnerMessage: TranscriptEntry? {
        model.transcript.last {
            $0.role == .user && $0.botMessage == nil
                && BotMessageLabel.parse($0.text) == nil && !$0.text.isEmpty
        }
    }

    /// ⇧⌘C: the last message, onto the pasteboard. The same pasteboard write the row's "Copy Message"
    /// row does — one behaviour, two doors.
    func copyLastMessage() {
        guard let entry = lastMessage else { return }
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(entry.text, forType: .string)
    }

    /// Resume-or-create, then refresh the header's model chip.
    private func openConversation(for botID: String) async {
        // No pre-paint here: `endlessSession` captures the outgoing bot, switches and restores the
        // target's snapshot synchronously, and restoring before that switch files the incoming bot's
        // rows under the outgoing bot's cache — the "come back to cody and see another bot's chat" bug.
        // [B2 navigation] Reached only from `selectBot` (a row), `startConversation` (the empty
        // chat's one button) and `openConversationIfNeeded` (the bot already selected) — every one
        // of them a person opening a bot, so `select: true` is the intent, not a side effect.
        _ = await model.endlessSession(for: botID, select: true)
        await refreshDuneModelLabel()
        rememberGraphite()
    }

    /// After the socket opens: nothing is on screen yet, so open the selected bot's conversation.
    /// A reconnect that already has a conversation keeps it (`selectedSessionID` is non-nil).
    private func openConversationIfNeeded() async {
        guard model.selectedSessionID == nil, let bot = model.selectedBotID else { return }
        await openConversation(for: bot)
        model.draft = drafts[bot] ?? ""
    }

    /// What was open last, per host: a second machine on the same key would otherwise reopen
    /// whichever bot the other one was last looking at.
    private static func lastBotKey(_ host: String) -> String { "dunebot.lastBot.\(host)" }

    private func rememberGraphite() {
        guard let id = model.selectedBotID else { return }
        UserDefaults.standard.set(id, forKey: Self.lastBotKey(hostKey))
    }

    private func restoreLastBot() {
        guard let id = storedLastBotID(),
              model.bots.contains(where: { $0.id == id }),
              id != model.selectedBotID else { return }
        selectBot(id)
    }

    /// The bot this host had on screen last time.
    ///
    /// The origin is the key. A record written before that was the case used the host's first
    /// label, and is read once here so an upgrade opens the conversation it closed rather than the
    /// first bot in the list.
    private func storedLastBotID() -> String? {
        if let id = UserDefaults.standard.string(forKey: Self.lastBotKey(hostKey)) { return id }
        guard let legacy = pairing?.displayHost else { return nil }
        return UserDefaults.standard.string(forKey: Self.lastBotKey(legacy))
    }

    /// What this Mac remembers per host: the bot that was on screen, and the cached conversation.
    ///
    /// Keyed on the **origin**, not on the first DNS label: two saved hosts whose names start the
    /// same can no longer share one row, and signing in to a second host cannot reopen the bot the
    /// first one had open.
    private var hostKey: String {
        pairing?.originString ?? model.hostName
    }

    /// Called once when the window appears: a paired host is dialled without being asked — unless
    /// several are saved, in which case the picker asks which one first.
    func connectOnLaunchIfPaired() async {
        guard isPaired, !connectAttempted, !didDisconnectThisRun, !isHostChoicePending else { return }
        await connect()
    }

    private func parkDraft() {
        if let id = model.selectedBotID { drafts[id] = model.draft }
    }

    // MARK: Lifecycle

    /// Attach to the host.
    ///
    /// The app used to make no network call at launch and wait for a **Connect** button, which put
    /// two "Not connected" panels in front of a person every morning for a socket that was going to
    /// come up in a second anyway. A paired host is dialled at launch and the last conversation is
    /// reopened; `didDisconnectThisRun` is the one thing that stops it, so an explicit Disconnect is
    /// not undone by the next launch.
    func connect() async {
        guard pairing != nil else {
            isSignInSheetPresented = true
            return
        }
        didDisconnectThisRun = false
        connectAttempted = true
        await model.start()
        if model.connection.isLive {
            startLatencyLoop()
            await loadBotFaces()
            // The conversation that was on screen when the app closed, not "pick a bot".
            restoreLastBot()
            await openConversationIfNeeded()
        }
    }

    func reconnect() async {
        connectAttempted = true
        await model.retryConnection()
        if model.connection.isLive {
            startLatencyLoop()
            await loadBotFaces()
            await openConversationIfNeeded()
        }
    }

    func disconnect() async {
        didDisconnectThisRun = true
        clearBotFaces()
        stopLatencyLoop()
        await model.stop()
    }

    /// Wire a credential so a refused account session signs the window out instead of 401-ing on
    /// every screen.
    ///
    /// It is a second step because `init` builds the credential before `model` exists — a closure
    /// captured there would use `self` before the type is initialised. `markNeedsSignIn` fires it
    /// **once**; the hop to the main actor is made inside `HostCredential`.
    private func wireSignOut(_ credential: HostCredential?) {
        guard let credential else { return }
        Task { @MainActor [weak self] in
            await credential.setSignOutHandler { [weak self] message in
                Task { @MainActor in await self?.signOut(reason: message, notifyHost: false) }
            }
        }
    }

    // MARK: Signing in

    /// Sign in with a username and password instead of a code.
    ///
    /// On success the record is written exactly as a pairing writes it (`PairingStore`: Keychain, or
    /// the `0600` file), and the window builds the same `HostCredential` and the same `AppModel` — so
    /// the roster, a conversation, the providers and the settings all work without a branch. The
    /// password is handed to `AccountSignInClient` and exists nowhere else: not in state, not in the
    /// log, not in the error sentence (which is the host's own `detail`, verbatim).
    @discardableResult
    func signIn(host rawHost: String, username: String, password: String) async -> Bool {
        signInNotice = nil
        // One rule for every address field in both apps. The refusal's own sentence is what the
        // field shows: a path, a query or a space each name themselves instead of a bare "that
        // address cannot be used".
        let origin: URL
        switch HostAddress.origin(from: rawHost) {
        case .success(let normalised):
            origin = normalised
        case .failure(let refusal):
            signInNotice = refusal.sentence
            return false
        }
        isSigningIn = true
        defer { isSigningIn = false }
        do {
            // Before the password is sent: an address that answers with something other than a
            // Dunebot host gets its own sentence, so a wrong address never travels with a
            // credential and never reads as "wrong password".
            _ = try await HostProbe(origin: origin).check()
            // The machine, not just "sign-in": this Mac's local-computer channel uses the same
            // session, so the account's device list must name it to be revocable.
            let client = AccountSignInClient(origin: origin)
                .labelled(label: "Mac · \(ProcessInfo.processInfo.hostName)")
            let session = try await client.login(username: username, password: password)
            let address = try PairingAddress.account(origin: origin, session: session)
            adopt(address)
            ClientLog.note("signed in to \(address.displayHost) as \(session.username ?? "an account")",
                           category: "pairing")
            await connect()
            return true
        } catch {
            signInNotice = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
            return false
        }
    }

    /// Store the record and rebuild the model around it. No network: the caller connects after.
    ///
    /// This is the one path a host is adopted on — a sign-in, a switch from the picker and a
    /// pairing all end here — so there is exactly one place that decides what "this Mac is pointed
    /// at that host" means.
    private func adopt(_ address: PairingAddress) {
        pairingStorage = pairingStore.save(address)
        clearBotFaces()
        stopLatencyLoop()
        // The model built for the *previous* pairing keeps sweeping and keeps failing with the old
        // credential's answer (the reported "one-use ticket" loop after a successful sign-in). Stop
        // it before a new one replaces it.
        let previous = model
        Task { await previous.stop() }
        pairing = address
        let fresh = try? address.credential()
        credential = fresh
        credentialRefusal = fresh == nil ? PairingMigration.legacyMessage : nil
        model = WorkspaceStore.makeModel(for: address, credential: fresh)
        wireSignOut(fresh)
        drafts.removeAll()
        connectAttempted = false
        isSignInSheetPresented = false
        signInNotice = nil
        // The roster is the store's, re-read rather than edited here: the origin dedupe and the
        // bound are the store's rules, and a second copy in this file would be the one that drifts.
        savedHosts = pairingStore.savedAddresses()
        isHostChoicePending = false
        connectPrefill = nil
        isAddHostPresented = false
        if let origin = try? address.apiOrigin() {
            knownHosts.remember(origin: origin)
            pairingStore.saveKnownHosts(knownHosts)
        }
    }

    /// Sign out of an account (or unpair a device) and forget the host's credential.
    ///
    /// The logout route is called **best effort** and only for an account: a session has a route
    /// that revokes it (`POST /v1/account/logout`), so the host's device list says what happened; a
    /// device pairing has no equivalent without its refresh token becoming a bearer, which it
    /// deliberately is not. Either way the stored credential goes — and the **row stays**, marked
    /// signed out, so coming back is a password rather than an address to look up again.
    func signOut(reason: String? = nil, notifyHost: Bool = true) async {
        let leaving = pairing
        if notifyHost,
           let address = leaving,
           let account = address.account,
           let origin = try? address.apiOrigin() {
            // Best effort: a host that is asleep, a session already expired, or no network must not
            // keep a credential on this Mac.
            await AccountSignInClient(origin: origin).logout(account)
        }
        clearBotFaces()
        stopLatencyLoop()
        await model.stop()
        if let address = leaving {
            // One record, with everything that opens a door taken out of it.
            pairingStore.save(address.signedOut())
        } else {
            pairingStore.clear()
        }
        savedHosts = pairingStore.savedAddresses()
        pairingStorage = pairingStore.storage
        pairing = nil
        credential = nil
        credentialRefusal = nil
        model = AppModel(client: UnpairedHostClient(), hostName: "dunebot")
        drafts.removeAll()
        connectAttempted = false
        // Another host with a credential is one tap away, so the picker is the honest screen;
        // with nothing usable left, the connect step for this one is.
        isHostChoicePending = savedHosts.contains(where: \.hasCredential)
        if let reason {
            signInNotice = reason
            isSignInSheetPresented = true
        }
    }

    /// Forget the sign-in notice once the sheet has shown it.
    func dismissSignInNotice() {
        signInNotice = nil
    }

    /// True when the keychain refused the sign-in, so the sheet can say the host will have
    /// to be entered again after a relaunch.
    var pairingIsSessionOnly: Bool { !pairingStore.persisted && pairing != nil }

    /// The narrowest window that holds what is on screen right now: two panes, or three while the
    /// shared computer is open. `WorkspaceRoot` draws to this and `WindowWidthFitter` grows the window
    /// to it, so a pane opening can never clip the shell's edges.
    var minimumWindowWidth: CGFloat {
        // One trailing slot. The computer takes the bot panel's place, so the two are never both
        // on screen — only whichever is taller needs counting, and only the computer's floor can
        // be wider than the panel.
        let trailingExtra = (isComputerPanelPresented && !isBotPanelPresented)
            ? max(0, WindowLayout.computerMin - WindowLayout.botPanelWidth)
            : 0
        return WindowLayout.minimumWidth(sidebarWidth: isSidebarHidden ? nil : sidebarWidth,
                                         panelOpen: false,
                                         botPanelOpen: isBotPanelPresented || isComputerPanelPresented)
            + trailingExtra
    }

    /// Unpair a device, or sign out of an account. One verb, because both mean "forget the host's
    /// credential"; the account case also tells the host first (`POST /v1/account/logout`), which is
    /// what removes its row from the device list.
    ///
    /// The *row* goes here, unlike `signOut`: "Unpair this Mac" is the owner saying they are done with
    /// this host, and leaving a signed-out row behind would be the app arguing with them.
    func unpair() async {
        let origin = pairing?.originString
        await signOut(notifyHost: true)
        guard let origin else { return }
        pairingStore.remove(origin: origin)
        savedHosts = pairingStore.savedAddresses()
        pairingStorage = pairingStore.storage
        isHostChoicePending = savedHosts.filter(\.hasCredential).count > 1
    }

    // MARK: Several hosts

    /// Point the window at one saved host — the picker's tap, and the tap on a host in Settings.
    ///
    /// Switching is a **credential switch**, not a rebuild of the app: the model built for the host
    /// being left is stopped, the target's own stored credential is adopted through the same `adopt`
    /// a sign-in uses, and the window dials it. Nothing is signed out on the host — its session is
    /// left exactly as it was, so coming back to it later costs no password.
    ///
    /// A row with no credential (signed out, or an old ticket record) is not a connection: it opens
    /// the connect step filled with what is already known, which is the fix that row needs.
    @discardableResult
    func activate(_ record: PairingAddress) async -> Bool {
        isHostChoicePending = false
        guard record.hasCredential else {
            connect(to: record.savedRow)
            return false
        }
        if pairing?.originString == record.originString {
            // Already here: this is a reconnect, not a switch.
            await connect()
            return model.connection.isLive
        }
        adopt(record)
        await connect()
        return model.connection.isLive
    }

    /// The picker's tap, by row rather than by record.
    @discardableResult
    func activate(_ row: SavedHostRow) async -> Bool {
        if let record = savedHosts.first(where: { $0.originString == row.origin }) {
            return await activate(record)
        }
        connect(to: row)
        return false
    }

    /// Sign one saved host out of the list: the credential goes, the row stays.
    ///
    /// The active host goes through the full `signOut`, which also stops its model and tells the
    /// host. A host that is not on screen has nothing running, so this is the record and the
    /// Keychain item for that origin only — the other hosts' credentials are untouched.
    func signOutSavedHost(_ record: PairingAddress) async {
        if pairing?.originString == record.originString {
            await signOut(notifyHost: true)
            return
        }
        pairingStore.save(record.signedOut())
        savedHosts = pairingStore.savedAddresses()
        pairingStorage = pairingStore.storage
        ClientLog.note("signed out of \(record.displayHost) (kept in the list)", category: "pairing")
    }

    /// Rename one saved host: the row, the chip and this window's own name for it.
    ///
    /// A label, not an identity. Everything that connects — the credential, the cache directory,
    /// the known-host entry — is keyed by the origin, so renaming touches nothing on the wire and
    /// nothing has to be re-paired. An empty name clears the label and the host goes back to the
    /// first DNS label the address implies.
    func renameSavedHost(_ record: PairingAddress, to newName: String) {
        let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
        var renamed = record
        renamed.name = trimmed.isEmpty ? nil : trimmed
        pairingStore.save(renamed)
        savedHosts = pairingStore.savedAddresses()
        pairingStorage = pairingStore.storage
        if pairing?.originString == renamed.originString {
            // The open host is the same record: take the new name on screen too, so the sidebar's
            // chip, the window's title text and About follow without a reconnect.
            pairing = renamed
            model.nameHost(renamed.displayHost)
        }
        ClientLog.note("renamed host \(record.displayHost) to \(renamed.displayHost)",
                       category: "pairing")
    }

    /// Forget a saved host outright: its row and its credential.
    func forgetSavedHost(_ record: PairingAddress) {
        if pairing?.originString == record.originString {
            Task { await unpair() }
            return
        }
        pairingStore.remove(origin: record.originString)
        savedHosts = pairingStore.savedAddresses()
        pairingStorage = pairingStore.storage
        isHostChoicePending = savedHosts.filter(\.hasCredential).count > 1
    }

    /// Settings → Connection → **Add a host**: the connect step, on its own.
    ///
    /// Step two only. The host is already installed — saying so again would be the app repeating
    /// the owner's last ten minutes back at them.
    func addHost() {
        connectPrefill = nil
        isAddHostPresented = true
    }

    /// Open the connect step for a known address: a signed-out row, or the picker's "Add another".
    func connect(to row: SavedHostRow?) {
        connectPrefill = row
        isAddHostPresented = true
        isHostChoicePending = false
        isSignInSheetPresented = false
    }


    private func clearBotFaces() {
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        // The banners' pictures belong to the host that just went away.
        MacFaceCache.invalidateAll()
    }

    func loadBotFaces() async {
        guard let address = pairing, !address.isTicketOnly else { return }
        iconGeneration += 1
        let generation = iconGeneration
        do {
            let service = MacBotIconService(address: address)
            let icons = try await service.load()
            let avatars = try await service.loadAvatars()
            guard generation == iconGeneration, pairing == address else { return }
            botFaces = icons
            botAvatars = avatars
            botFacesError = nil
            // Every load is also what keeps the banners' pictures current: pairing, a launch or a
            // save all pass through here, so a bot never waits for the next restart to get its face.
            await MacFaceCache.refresh(faces: botFaces, avatars: botAvatars)
        } catch {
            guard generation == iconGeneration, pairing == address else { return }
            botFacesError = error.localizedDescription
        }
    }

    func saveBotFace(botID: String, face: BotFaceChoice?) async throws {
        guard let address = pairing, !address.isTicketOnly else {
            throw MacBotIconService.Failure.devicePairingRequired
        }
        iconGeneration += 1
        let generation = iconGeneration
        try await MacBotIconService(address: address).save(botID: botID, face: face)
        guard generation == iconGeneration, pairing == address else { return }
        await loadBotFaces()
        if let error = botFacesError {
            throw MacBotIconService.Failure.refresh(error)
        }
    }

    /// Save one bot's face — one family, with the other cleared, in a single request.
    ///
    /// The host validates the definition and answers a 400 with its reason, which surfaces here as a
    /// thrown message. A classic face is one string the host stores as it stands.
    ///
    /// The banner cache is invalidated and redrawn here, not left for the next launch: a bot that
    /// just changed its face must not wear the previous one in the very next notification, and a bot
    /// whose face was cleared must go back to its shape on the same terms.
    func saveBotAvatar(botID: String, selection: BotAvatarSelection?) async throws {
        guard let address = pairing, !address.isTicketOnly else {
            throw MacBotIconService.Failure.devicePairingRequired
        }
        iconGeneration += 1
        let generation = iconGeneration
        try await MacBotIconService(address: address).saveAvatar(botID: botID,
                                                                 document: selection?.document,
                                                                 face: selection?.face)
        guard generation == iconGeneration, pairing == address else { return }
        // Drop the previous face outright — file and rendered bytes — before anything can read it.
        // The reload below refreshes the cache, so the new face is drawn once, here, and never
        // inside a notification.
        MacFaceCache.invalidate(botID: botID)
        await loadBotFaces()
        await MacFaceCache.refresh(faces: botFaces, avatars: botAvatars)
        // The relay's own copy follows too: a Bark banner is drawn from the host's stored PNG, so
        // leaving it until the next launch would show the previous face to a suspended app.
        if UserDefaults.standard.string(forKey: PushRelay.urlKey)?.isEmpty == false {
            let faces = botFaces
            let avatars = botAvatars
            await model.syncPushIcons { id in
                PushIcon.png(for: id, avatar: avatars[id], color: faces[id]?.raw)
            }
        }
        if let error = botFacesError {
            throw MacBotIconService.Failure.refresh(error)
        }
    }

    // MARK: Previews and UI fixture

    /// Open the first session the model already listed, if nothing is open.
    ///
    /// This is the *offline* path only: `PreviewSupport.attachPreviewHost()` and the frozen
    /// UI-test fixture call it to put a canned transcript on screen without a live host (the
    /// fixture's `listSessions` answers one row). The app itself never calls it — bot selection
    /// goes through `endlessSession(for:)`.
    func openFirstSessionIfNeeded() async {
        guard model.selectedSessionID == nil, let first = model.sessions.first else { return }
        await model.select(first.id)
    }

    // MARK: Turn

    func send() {
        guard canSend else { return }
        Task { [weak self] in
            await self?.model.send()
        }
    }

    func interrupt() {
        guard canInterrupt else { return }
        Task { [weak self] in
            await self?.model.interrupt()
        }
    }

    /// ⌘R: re-read the conversation from the host — a room's rows, or the selected bot's session.
    ///
    /// The palette has always advertised ⌘R for this and nothing bound it; the registry row does now,
    /// and both doors call this one method.
    func refreshConversation() {
        guard isPaired else { return }
        if model.activeRoom != nil {
            model.requestRefresh()
        } else if let bot = selectedBot, !model.isStreaming {
            Task { [weak self] in await self?.openConversation(for: bot.id) }
        }
    }

    func retrySend() {
        guard canSend else { return }
        send()
    }

    // MARK: Voice

    /// Voice input needs a refresh token: each transcription mints its own short-lived ticket,
    /// and a ticket-only pairing has already spent its single one on the socket upgrade.
    var canTranscribeVoice: Bool { pairing.map { !$0.isTicketOnly } ?? false }

    /// Transcribe captured audio on the paired host.
    ///
    /// `MacVoiceService` mints a fresh single-use ticket per call from this window's pairing, so
    /// a host switch or a re-pair is picked up without the composer holding any credential. Read
    /// at call time, not cached: nothing outlives one recording.
    func transcribeVoice(_ audio: Data, mimeType: String) async throws -> String {
        guard let address = pairing, !address.isTicketOnly else {
            throw MacVoiceFailure.devicePairingRequired
        }
        return try await MacVoiceService(address: address).transcribe(audio: audio, mimeType: mimeType)
    }

    /// Speak one sentence on the paired host.
    ///
    /// Same credential story as `transcribeVoice` — one freshly minted ticket per request, read from
    /// this window's pairing at call time — because `/v1/voice/synthesize` authenticates exactly
    /// like `/v1/voice/transcribe`. The loop calls this once per sentence so the first words are
    /// heard while the rest of the reply is still being made.
    func synthesizeVoice(_ text: String) async throws -> Data {
        guard let address = pairing, !address.isTicketOnly else {
            throw MacVoiceFailure.devicePairingRequired
        }
        return try await MacVoiceService(address: address).synthesize(text: text)
    }

    // MARK: Approvals

    /// - Parameter remembering: send `always`, which the host records in its allow-list.
    func approve(_ request: ServerRequest, remembering: Bool = false) {
        Task { [weak self] in
            await self?.model.approve(request, remembering: remembering)
        }
    }

    /// Deny is an explicit `deny` choice, never a `-32601`: the latter tells the gateway this
    /// client cannot answer at all, and the agent is told nobody refused.
    func deny(_ request: ServerRequest) {
        Task { [weak self] in
            await self?.model.deny(request)
        }
    }

    func answer(_ request: ServerRequest, choice: String) {
        Task { [weak self] in
            await self?.model.answer(request, choice: choice)
        }
    }

    func submitClarification(_ request: ServerRequest, text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        Task { [weak self] in
            await self?.model.answers(request, ["response": trimmed])
        }
    }

    func decline(_ request: ServerRequest) {
        Task { [weak self] in
            await self?.model.decline(request)
        }
    }

    // MARK: Geometry

    /// Live drag value, clamped to what the panel can actually draw.
    func setSidebarWidth(_ width: CGFloat) {
        sidebarWidth = min(Geometry.sidebarMax, max(WorkspaceStore.sidebarFloor, width))
    }

    /// Snap on mouse-up and persist, so the window reopens where it was left.
    func endSidebarDrag() {
        sidebarWidth = min(Geometry.sidebarMax, max(WorkspaceStore.sidebarFloor, sidebarWidth))
        UserDefaults.standard.set(Double(sidebarWidth), forKey: WorkspaceStore.widthKey)
    }

    // MARK: Palette

    func openPalette() {
        paletteMode = .commands
        isPalettePresented = true
    }

    /// Open the palette already listing the themes.
    func openThemeSwitcher() {
        paletteMode = .themes
        isPalettePresented = true
    }

    func closePalette() {
        isPalettePresented = false
        paletteMode = .commands
    }

    /// The themes as palette rows, with the current one ticked.
    var themeCommands: [WorkspaceCommand] {
        ThemeCatalog.all.map { theme in
            WorkspaceCommand(
                id: "theme.\(theme.id)",
                title: theme.id == ThemeRuntime.active.id ? "✓ \(theme.name)" : theme.name,
                subtitle: theme.id == ThemeRuntime.active.id ? "Current theme" : "Use this theme",
                systemImage: "paintpalette",
                shortcut: nil,
                group: .appearance,
                isEnabled: true,
                run: { [weak self] in
                    guard let self else { return }
                    self.selectTheme(theme.id)
                    self.closePalette()
                })
        }
    }

    /// ⌘+ / ⌘-: one step larger or smaller, then the same rebuild a theme change does (every size
    /// is read at draw time, so only a fresh subtree carries the new scale).
    func stepTextSize(_ direction: Int) {
        TypeScale.stepSize(direction)
        themeVersion += 1
    }


    /// Apply a theme, which re-creates the shell (see `WorkspaceRoot`): the palette is read by
    /// `Tokens` at draw time, and a rebuilt tree is what makes every colour take it.
    func selectTheme(_ id: String) {
        ThemeRuntime.apply(id: id)
        themeVersion += 1
    }

    /// Bumped whenever the palette changes, so the shell can be re-created without touching the
    /// model — drafts, sessions and scroll-to-bottom wishes survive a theme change.
    @Published private(set) var themeVersion = 0

    /// Show or hide the bot panel, and remember the choice.
    func toggleSidebar() {
        // The view's `.transition` only runs when the state changes inside an animation. Every door
        // here — the floor toggle, ⌘S and the View menu — goes through this one method, so none of them
        // can snap the panel out of existence while another animates it.
        //
        // **This is the only animation owner for the pane.** A `.animation(_:value:)` for the same flag
        // further up the tree was a second owner racing this one: two transactions for one state change
        // is how the conversation ended up re-laying itself out twice per frame while the pane moved.
        withAnimation(WorkspaceMotion.sidebar) {
            isSidebarHidden.toggle()
        }
        UserDefaults.standard.set(isSidebarHidden, forKey: Self.sidebarHiddenKey)
    }
    /// ⌘K, ⌘K again: the palette is an overlay now, so the same key both raises and drops it.
    /// Raising it always starts on the commands, never in whatever mode it was left in.
    func togglePalette() {
        if isPalettePresented { closePalette() } else { openPalette() }
    }

    /// Ask the transcript for its search field. The same door ⌘F opens, reachable with the mouse
    /// from the header's magnifier — which used to raise the palette instead.
    /// ⌘F, the menu item, the palette verb and the panel row all come through here.
    func openFindInChat() { findToggleRequest += 1 }

    /// Open a finding from the bot panel's search: that bot's conversation, then the phrase in it.
    ///
    /// The finding carries no message id — the host answers a profile, a session, a role, a time and
    /// a snippet — so there is no row to scroll to by identity. The second door the ticket offered
    /// is the one implemented: the conversation's own find bar, seeded with the same phrase. It uses
    /// the shared matcher, lights every row that matches and puts the reader on the first, which is
    /// what landing on a message means in a transcript this pane renders from its own cache. Two
    /// further facts argue for it: the same phrase can appear in several messages, and a finding can
    /// come from an older session than the one endless conversation this pane resumes — in which
    /// case the bar honestly says it found nothing *here* rather than pretending to jump.
    ///
    /// The bot is selected first and the wait is for the conversation, not for a timer: searching a
    /// transcript that is not on screen yet would find nothing and leave the seed spent.
    func openSearchHit(_ hit: BotSearchHit, query: String) {
        selectBot(hit.profile)
        let needle = SidebarSearch.trimmed(query)
        Task { [weak self] in
            guard let self else { return }
            var waited = 0
            while model.selectedSessionID == nil, waited < 80 {
                try? await Task.sleep(nanoseconds: 50_000_000)
                waited += 1
            }
            guard model.selectedSessionID != nil, model.selectedBotID == hit.profile else { return }
            // The pane paints on the next pass; the bar is put over the rows rather than under the
            // one that was there when the click happened.
            try? await Task.sleep(nanoseconds: 120_000_000)
            seedFind(needle)
        }
    }

    /// Open the conversation's find bar with a phrase already in it.
    private func seedFind(_ query: String) {
        findSeed = query
        findSeedRequest = findRequest + 1
        findRequest += 1
    }

    /// The live catalogue. Disabled entries are shown but cannot run: a palette that hides
    /// half its verbs is harder to learn than one that explains why a verb is unavailable.
    var commands: [WorkspaceCommand] {
        var items: [WorkspaceCommand] = []

        items.append(WorkspaceCommand(
            id: "chat.find",
            title: "Find in Conversation…",
            subtitle: "Search the transcript on screen — the bot panel searches every conversation",
            systemImage: "magnifyingglass",
            shortcut: shortcuts.label("chat.find"),
            group: .chat,
            isEnabled: model.selectedBotID != nil,
            run: { [weak self] in self?.openFindInChat() }))

        items.append(WorkspaceCommand(
            id: "turn.interrupt",
            title: "Interrupt the turn",
            subtitle: "Stop the running agent turn in this conversation",
            systemImage: "stop.fill",
            shortcut: shortcuts.label("turn.interrupt"),
            group: .chat,
            isEnabled: canInterrupt,
            run: { [weak self] in self?.interrupt() }))

        items.append(WorkspaceCommand(
            id: "chat.compact",
            title: "Compact conversation",
            subtitle: "Summarise the history now instead of waiting for the threshold",
            systemImage: "rectangle.compress.vertical",
            shortcut: nil,
            group: .chat,
            // A host with no engine has no `session.compress`; the command stays in the list (it is
            // a menu of everything the app knows) and says why it cannot run.
            isEnabled: model.canActOnConversation && model.isAvailable(.sessionCompress),
            run: { [weak self] in
                guard let self else { return }
                Task { await self.model.compressNow() }
            }))

        items.append(WorkspaceCommand(
            id: "bot.soul",
            title: "Edit this bot's soul",
            subtitle: model.selectedBot.map { "The instructions \($0.displayName) runs on" }
                ?? "Open a conversation first",
            systemImage: "text.book.closed",
            shortcut: nil,
            group: .chat,
            isEnabled: model.selectedBot != nil,
            run: { [weak self] in
                guard let self, let bot = self.model.selectedBot else { return }
                self.soulBot = bot
                self.closePalette()
            }))

        items.append(WorkspaceCommand(
            id: "chat.rename",
            title: "Rename conversation…",
            subtitle: model.hostConversationTitle.map { "Called “\($0)” on the host" }
                ?? "Give this bot's conversation a name",
            systemImage: "pencil",
            shortcut: nil,
            group: .chat,
            // `PATCH /v1/bots/{bot}/conversation`: the title lives beside the conversation, so the
            // bot never reads its own name in its transcript.
            isEnabled: model.selectedBotID != nil && model.isAvailable(.sessionTitle),
            run: { [weak self] in self?.isRenamePresented = true }))

        items.append(WorkspaceCommand(
            id: "chat.archive",
            title: "Archive conversation",
            subtitle: "Put this conversation away and start empty — every message is kept",
            systemImage: "archivebox",
            shortcut: nil,
            group: .chat,
            isEnabled: model.canActOnConversation && model.isAvailable(.sessionArchive),
            run: { [weak self] in
                guard let self else { return }
                Task { await self.model.archiveConversation() }
            }))

        items.append(WorkspaceCommand(
            id: "chat.archive.list",
            title: "Previous conversations…",
            subtitle: model.archivedConversations.isEmpty
                ? "What earlier resets and archives kept, read-only"
                : "\(model.archivedConversations.count) kept on the host, read-only",
            systemImage: "clock.arrow.circlepath",
            shortcut: nil,
            group: .chat,
            isEnabled: model.selectedBotID != nil,
            run: { [weak self] in
                guard let self else { return }
                Task { await self.model.loadArchivedConversations() }
                self.isArchiveListPresented = true
            }))

        items.append(WorkspaceCommand(
            id: "chat.reset",
            title: "Reset conversation…",
            subtitle: "Start this bot again from an empty conversation",
            systemImage: "arrow.counterclockwise",
            shortcut: nil,
            group: .chat,
            // `POST /v1/bots/{bot}/conversation/reset` on a bot the host serves (and the engine's
            // own three verbs on a bot it does not). Either way it is the table's answer.
            isEnabled: model.canActOnConversation && model.isAvailable(.sessionCreate),
            run: { [weak self] in self?.isResetConfirmationPresented = true }))

        // One door, not six: the palette carries a single "Theme switcher" and opens *itself* in
        // theme mode, where the catalogue is listed and can be searched like any other verb.
        items.append(WorkspaceCommand(
            id: "theme.switcher",
            title: "Theme switcher…",
            subtitle: "Change the palette — \(ThemeRuntime.active.name) now",
            systemImage: "paintpalette",
            shortcut: nil,
            group: .appearance,
            isEnabled: true,
            run: { [weak self] in self?.openThemeSwitcher() }))

        items.append(WorkspaceCommand(
            id: "view.sidebar",
            title: isSidebarHidden ? "Show bot panel" : "Hide bot panel",
            subtitle: "Collapse the list of bots to give the conversation the whole window",
            systemImage: "sidebar.leading",
            shortcut: shortcuts.label("view.sidebar"),
            group: .chat,
            isEnabled: true,
            run: { [weak self] in self?.toggleSidebar() }))

        items.append(WorkspaceCommand(
            id: "chat.botSettings",
            title: "Bot settings…",
            subtitle: botSettingsSubtitle,
            systemImage: "gearshape",
            shortcut: nil,
            group: .chat,
            isEnabled: selectedBot != nil,
            run: { [weak self] in
                guard let self, let bot = self.selectedBot else { return }
                self.openSettings(for: bot)
            }))

        items.append(WorkspaceCommand(
            id: "host.connect",
            title: model.connection.isLive ? "Reconnect to host" : "Connect to host",
            subtitle: pairing.map { "Open the socket to \($0.displayHost)" } ?? "No host paired yet",
            systemImage: "bolt.horizontal",
            shortcut: shortcuts.label("host.connect"),
            group: .host,
            isEnabled: isPaired,
            run: { [weak self] in
                guard let self else { return }
                Task {
                    if self.model.connection.isLive {
                        await self.reconnect()
                    } else {
                        await self.connect()
                    }
                }
            }))

        items.append(WorkspaceCommand(
            id: "host.disconnect",
            title: "Disconnect",
            subtitle: "Close the socket and keep the pairing",
            systemImage: "bolt.slash",
            shortcut: nil,
            group: .host,
            isEnabled: model.connection.isLive,
            run: { [weak self] in
                guard let self else { return }
                Task { await self.disconnect() }
            }))

        items.append(WorkspaceCommand(
            id: "host.pair",
            title: "Sign in…",
            subtitle: "Connect to a host with its address, a username and a password",
            systemImage: "person.crop.circle",
            shortcut: shortcuts.label("host.pair"),
            group: .host,
            isEnabled: true,
            run: { [weak self] in self?.isSignInSheetPresented = true }))

        items.append(WorkspaceCommand(
            id: "chat.refresh",
            title: "Refresh this conversation",
            subtitle: model.activeRoom.map { "Re-read \($0.name) from the host" }
                ?? "Re-open this bot's conversation from the host",
            systemImage: "arrow.triangle.2.circlepath",
            shortcut: shortcuts.label("chat.refresh"),
            group: .chat,
            isEnabled: isPaired,
            run: { [weak self] in self?.refreshConversation() }))

        items.append(WorkspaceCommand(
            id: "bots.add",
            title: "Add bot…",
            subtitle: "Create a profile on the host: name, description, face, SOUL.md",
            systemImage: "plus.circle",
            shortcut: nil,
            group: .bots,
            isEnabled: isPaired,
            run: { [weak self] in self?.isAddBotPresented = true }))

        items.append(WorkspaceCommand(
            id: "bots.manage",
            title: "Manage bots…",
            subtitle: "Hide, disable or delete a bot",
            systemImage: "slider.horizontal.3",
            shortcut: nil,
            group: .bots,
            isEnabled: isPaired,
            run: { [weak self] in self?.isManageBotsPresented = true }))

        items.append(WorkspaceCommand(
            id: "rooms.start",
            title: "Start group chat…",
            subtitle: "Put two to six bots in one room where they answer each other",
            systemImage: "person.3",
            shortcut: nil,
            group: .chat,
            isEnabled: isPaired,
            run: { [weak self] in self?.isStartGroupChatPresented = true }))

        items.append(WorkspaceCommand(
            id: "rooms.list",
            title: "Group chats…",
            subtitle: "The rooms this host hosts",
            systemImage: "bubble.left.and.bubble.right",
            shortcut: nil,
            group: .chat,
            isEnabled: isPaired,
            run: { [weak self] in self?.isGroupChatsPresented = true }))

        // ---- View: the switches a reader flips mid-conversation, plus the two doors that used to
        // need Settings. Titles state the state they will move to, not the state now.
        items.append(WorkspaceCommand(
            id: "view.reasoning",
            title: model.showReasoning ? "Hide reasoning" : "Show reasoning",
            subtitle: "The model's thinking above each answer in this conversation",
            systemImage: model.showReasoning ? "brain" : "brain.head.profile",
            shortcut: nil,
            group: .view,
            isEnabled: true,
            run: { [weak self] in self?.model.showReasoning.toggle() }))

        items.append(WorkspaceCommand(
            id: "view.toolCalls",
            title: model.showToolCalls ? "Hide tool calls" : "Show tool calls",
            subtitle: "The cards for what the bot ran, folded when they are hidden",
            systemImage: model.showToolCalls ? "wrench.and.screwdriver" : "wrench.and.screwdriver.fill",
            shortcut: nil,
            group: .view,
            isEnabled: true,
            run: { [weak self] in self?.model.showToolCalls.toggle() }))

        items.append(WorkspaceCommand(
            id: "view.logs",
            title: "View logs…",
            subtitle: "What this app has been doing — the same log as Settings → About",
            systemImage: "text.alignleft",
            shortcut: nil,
            group: .view,
            isEnabled: true,
            run: { [weak self] in self?.openLogs() }))

        items.append(WorkspaceCommand(
            id: "app.updates",
            title: "Check for updates…",
            subtitle: upToDateSubtitle,
            systemImage: "arrow.down.circle",
            shortcut: nil,
            group: .view,
            isEnabled: checkForUpdates != nil,
            run: { [weak self] in self?.checkForUpdates?() }))

        // ---- Bot: one verb per row of the bot panel, so a keyboard user never has to open the
        // panel to reach the bot's own things.
        for (id, title, subtitle, symbol, open) in botDoors {
            items.append(WorkspaceCommand(
                id: "bot.\\(id)",
                title: title,
                subtitle: subtitle,
                systemImage: symbol,
                shortcut: nil,
                group: .bot,
                isEnabled: selectedBot != nil,
                run: { [weak self] in
                    guard let self, let bot = self.selectedBot else { return }
                    open(bot)
                }))
        }

        for room in model.rooms {
            items.append(WorkspaceCommand(
                id: "room.\(room.id)",
                title: model.activeRoom?.id == room.id ? "✓ \(room.name)" : room.name,
                subtitle: "Group chat · " + room.members.map { "@\($0.mention)" }.joined(separator: " "),
                systemImage: "person.3.fill",
                shortcut: nil,
                group: .chat,
                isEnabled: true,
                run: { [weak self] in self?.model.openRoom(room) }))
        }

        // The bots are a catalogue of their own: one command per profile, disabled for the
        // one already on screen, so switching is reachable without leaving the keyboard.
        // `orderedBots` is the same list the panel draws — pinned first, hidden ones absent.
        for bot in model.orderedBots {
            items.append(WorkspaceCommand(
                id: "bot.\(bot.id)",
                title: "Switch to \(bot.displayName)",
                subtitle: bot.id == model.selectedBotID
                    ? "Current bot · \(bot.id)"
                    : "Bot · \(bot.id)",
                systemImage: "person.crop.circle",
                shortcut: nil,
                group: .bots,
                isEnabled: bot.id != model.selectedBotID && model.connection.isLive,
                run: { [weak self] in self?.selectBot(bot.id) }))
        }

        return items
    }

    /// The bot panel's rows, as palette verbs: (id, title, subtitle, symbol, opener).
    private var botDoors: [(String, String, String, String, (Bot) -> Void)] {
        [
            ("notes", "Bot notes…", "The owner's note for this bot, kept on the host", "note.text",
             { [weak self] bot in self?.openNotes(bot) }),
            ("skills", "Bot skills…", "What this bot can follow, and which of it is on", "book.closed",
             { [weak self] bot in self?.openSkills(bot) }),
            ("mcp", "Bot MCP…", "The MCP servers this bot may start", "puzzlepiece.extension",
             { [weak self] bot in self?.openMCP(bot) }),
            ("routines", "Bot routines…", "What this bot runs on a schedule", "clock.arrow.circlepath",
             { [weak self] bot in self?.openRoutines(bot) }),
            ("library", "Bot library…", "Files this bot wrote, and files you sent it", "folder",
             { [weak self] bot in self?.openWorkspace(bot) }),
            ("model", "Bot model…", "Which model and provider answer for this bot", "cpu",
             { [weak self] bot in self?.openModel(bot) }),
        ]
    }

    private var upToDateSubtitle: String {
        guard checkForUpdates != nil else { return "This build has no updater" }
        return "Ask Sparkle now — it also checks by itself at launch"
    }

    private var botSettingsSubtitle: String {
        guard let bot = selectedBot else { return "No bot selected" }
        return "Description and default model for \(bot.displayName)"
    }

    // MARK: Private

    private func startLatencyLoop() {
        stopLatencyLoop()
        latencyTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.model.refreshLatency()
                try? await Task.sleep(nanoseconds: 20_000_000_000)
            }
        }
    }

    private func stopLatencyLoop() {
        latencyTask?.cancel()
        latencyTask = nil
    }

    private func restorePreferences() {
        let saved = UserDefaults.standard.double(forKey: WorkspaceStore.widthKey)
        if saved > 0 {
            sidebarWidth = min(Geometry.sidebarMax,
                               max(WorkspaceStore.sidebarFloor, CGFloat(saved)))
        }
    }

    /// The Bot Computer client: the window's access token, resolved against the host paired *now*.
    var computer: BotComputerClient {
        BotComputerClient(endpoint: { [weak self] in
            guard let address = await MainActor.run(body: { self?.pairing }) else {
                throw MacDeviceService.Failure.devicePairingRequired
            }
            guard let credential = await MainActor.run(body: { self?.credential }) else {
                throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)
            }
            return (try address.apiOrigin(), try await credential.bearer())
        })
    }

    /// The host's desktop report: which parts of the image are there, whether the accessibility
    /// sidecar is wired, and the command that changes it. The same credential as the computer — an
    /// access token, resolved against the host paired *now*.
    var desktop: DesktopReportClient {
        DesktopReportClient(endpoint: { [weak self] in
            guard let address = await MainActor.run(body: { self?.pairing }) else {
                throw MacDeviceService.Failure.devicePairingRequired
            }
            guard let credential = await MainActor.run(body: { self?.credential }) else {
                throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)
            }
            return (try address.apiOrigin(), try await credential.bearer())
        })
    }

    /// The workspace client: same credential as the computer — a 300-second access token, not a
    /// one-use ticket.
    var workspace: WorkspaceClient {
        WorkspaceClient(endpoint: { [weak self] in
            guard let address = await MainActor.run(body: { self?.pairing }) else {
                throw MacDeviceService.Failure.devicePairingRequired
            }
            guard let credential = await MainActor.run(body: { self?.credential }) else {
                throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)
            }
            return (try address.apiOrigin(), try await credential.bearer())
        })
    }

    /// The bot panel's one door, from either keyboard or pointer: the pill at the centre of the
    /// header and ⌘E both land here, and both toggle.
    ///
    /// It is the only thing that opens or closes `isBotPanelPresented` on purpose — Escape and the
    /// panel's own ✕ go through `closeBotPanel()`, a click outside through
    /// `dismissBotPanelFromOutsideClick()`. Every one of those writes the same property, so there
    /// is no second “is the panel up” flag for the two doors to disagree about.
    ///
    /// A click on the pill while the panel is open is *two* answers to one click: the panel's
    /// outside-click monitor closes it on mouse-down, and this toggle arrives on mouse-up. Without
    /// the stamp that click would reopen the panel it just closed, i.e. the pill would look like it
    /// only ever opens. The stamp is set by the dismissal, so the toggle belonging to that same
    /// click is a no-op and the panel stays shut; the next deliberate press toggles as usual.
    private var botPanelDismissedAt: Date = .distantPast
    private static let sameClick: TimeInterval = 0.3

    /// Open *and* on screen. The shared computer takes this panel's slot when it is up, so the flag
    /// alone can be true with the panel hidden behind it — and a key that flips an invisible flag
    /// reads as a key that does nothing.
    var isBotPanelVisible: Bool { isBotPanelPresented && !isComputerPanelPresented }

    func toggleBotPanel() {
        if Date().timeIntervalSince(botPanelDismissedAt) < Self.sameClick { return }

        guard !isBotPanelVisible else {
            closeBotPanel()
            return
        }
        // The panel is what ⌘E and the pill mean: when the computer has borrowed the slot, the
        // toggle takes it back rather than writing state nobody can see.
        //
        // `WorkspaceMotion.sidebar`, not a panel-only timing: this pane is the other half of the
        // same move. One edge opens while the other closes at the same speed and on the same curve.
        withAnimation(WorkspaceMotion.sidebar) {
            isComputerFullScreen = false
            isComputerPanelPresented = false
            isBotPanelPresented = true
        }
    }

    /// A click landed somewhere the panel is not: the transcript, the sidebar, the header, another
    /// window's chrome. The click is not swallowed (the panel is not modal), so it still does what
    /// it was aimed at; this only puts the panel away.
    func dismissBotPanelFromOutsideClick() {
        guard isBotPanelPresented else { return }
        botPanelDismissedAt = Date()
        withAnimation(WorkspaceMotion.sidebar) { isBotPanelPresented = false }
    }

    /// Closed from a control that belongs to the panel — Escape, the ✕, the reset flow. No stamp:
    /// nothing here competes with the pill's own toggle.
    func closeBotPanel() {
        withAnimation(WorkspaceMotion.sidebar) { isBotPanelPresented = false }
    }

    func toggleComputerPanel() {
        // The computer borrows the panel's slot, so it is the same pane on the same edge: it moves on
        // the same motion. It had none, which is why opening it was the one door that snapped.
        withAnimation(WorkspaceMotion.sidebar) {
            isComputerPanelPresented.toggle()
            if !isComputerPanelPresented { isComputerFullScreen = false }
        }
    }

    /// The pane's own ✕, and Escape. One door for both, so closing the computer is the same move
    /// whether it came from a click or a key — and it is animated, which the two raw assignments this
    /// replaces were not.
    func closeComputerPanel() {
        withAnimation(WorkspaceMotion.sidebar) {
            isComputerPanelPresented = false
            isComputerFullScreen = false
        }
    }

    /// What Escape closes, biggest thing first.
    ///
    /// The panes are not modal, so nothing owned the key: the palette answered Escape and everything
    /// else ignored it. The order is the reverse of opening — the full-screen computer covers the
    /// window, the computer pane covers a side of it, the bot panel covers the other, and the sidebar
    /// is the last thing "close this" means.
    ///
    /// A field that is being typed in keeps Escape for itself: `EscapeKeyCatcher` checks the first
    /// responder before it calls this.
    @discardableResult
    func closeTopmostOnEscape() -> Bool {
        if isPalettePresented { closePalette() }
        else if isComputerFullScreen { isComputerFullScreen = false }
        else if isComputerPanelPresented { closeComputerPanel() }
        else if isBotPanelPresented { closeBotPanel() }
        else if !isSidebarHidden { toggleSidebar() }
        else { return false }
        return true
    }

    /// The one place this window's HTTP client is built, and the one place its credential is.
    ///
    /// One credential with one lifetime: the device access token — 300 s, refreshed by
    /// `HostCredential`, and the only thing any `/v1` route in this window presents.
    ///
    /// One `HostCredential` per host, shared by every client built here: the roster read, the turn
    /// stream, the transcript, an upload and the updater all authenticate with the same live token,
    /// so a token is minted once every few minutes instead of per request. That shared instance is
    /// also what remembers a refused refresh — see `credentialRefusal`.
    private static func makeModel(for address: PairingAddress,
                                  credential: HostCredential?) -> AppModel {
        // `nil` for a legacy record (a one-use ticket where the refresh token belongs): every
        // closure below then answers "pair this Mac again" instead of sending a spent credential.
        // Every HTTP client's one door: the origin, and a bearer that is minted or refreshed now.
        let api: @Sendable () async throws -> (baseURL: URL, bearer: String) = {
            guard let credential else {
                throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)
            }
            return (try address.apiOrigin(), try await credential.bearer())
        }
        // Every bridge read and write for this window, over the same access token. The chat
        // itself is the daemon's turn pipeline; its frames arrive on `model.botEvents` below.
        let client = HostHTTPClient(endpoint: api)
        // The cache is namespaced by the **origin**, so two saved hosts have two directories and a
        // transcript from one can never be painted over the other's.
        let model = AppModel(client: client,
                             hostName: address.displayHost,
                             cache: DuneCacheStore(host: address.originString))
        // The host's own updater: the same access token as the computer and the workspace clients,
        // against whatever host this window is paired to now.
        model.hostUpdateClient = HostUpdateClient(endpoint: api)
        // What each provider has left this period, read on the host where the provider credentials
        // are: the header's usage pane asks this, and nothing else in the window does.
        model.providerUsageClient = ProviderUsageClient(endpoint: api)
        // The owner's groups of bots: the host's own file, so the Mac and the phone show one
        // grouping. Same credential as every other HTTP client in this window.
        model.hostCategories = HostCategoriesClient(endpoint: api)
        // Attachment bytes — the PDF, Word file or spreadsheet a bubble names — over the same
        // credential. Without it a file row is a name and nothing to open.
        model.attachmentClient = AttachmentFileClient(endpoint: api)
        // The log, saved on the host: the same plain bearer POST the phone uses, so a busy relay
        // socket is not in its path.
        model.clientLogUploader = ClientLogUploadClient(endpoint: api)
        // The daemon's turn stream: a bot that runs on the harness is sent to over HTTP and its
        // reply and approval cards arrive on `GET /v1/bots/{bot}/events`. It takes the credential
        // itself, not a bearer string, because the stream is the one call that lives for minutes:
        // it must be able to refresh mid-flight and re-dial once rather than hold a token that
        // expires while the turn is still running.
        //
        // `origin` is still the plain origin: `GET /v1/health` answers to anyone, so the connection
        // probe works even when this window holds nothing mintable.
        model.botEvents = BotEventsClient(endpoint: {
            guard let credential else {
                throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)
            }
            return HostEndpoint(baseURL: try address.apiOrigin(), credential: credential)
        }, origin: {
            try? address.apiOrigin()
        })
        return model
    }
}
