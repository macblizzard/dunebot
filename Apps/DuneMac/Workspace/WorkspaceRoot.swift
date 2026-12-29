import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI
#if os(macOS)
import AppKit
#endif

/// The window, edge to edge.
///
/// There is no frame and no surround: the sidebar's fill and the chat's canvas run out to the
/// window's own rounded corners, and the only thing over the top edge is the traffic lights. What
/// a frame would have said — "this is the app, that is the desktop" — the window's own shape says
/// already.
///
/// Inside is the phone's information architecture, not a desktop three-pane one: **one panel on
/// the left listing bots, the chat on the right**. There is no session list to browse, no session
/// search and no third inspector column — picking a bot opens that bot's single endless
/// conversation, exactly as the iPhone does.
struct WorkspaceRoot: View {
    @ObservedObject var store: WorkspaceStore

    /// The window's transparency, set in Settings → Appearance. 1 is opaque.
    @AppStorage(WindowAppearance.opacityKey) private var windowOpacity: Double = 1

    /// The chosen theme. Watched here — not just in Settings — because the shell has to be
    /// re-created for a new palette to reach every view.
    @AppStorage(ThemeRuntime.defaultsKey) private var themeID: String = ThemeCatalog.defaultID

    /// The login cards waiting for the owner: asked for by a bot, answered here, never shown to the bot.
    @StateObject private var credentials = CredentialCardCenter()
    /// The foreground reply capsule for another bot's reply while this window is active.
    @State private var macPeek: ReplyPeekNotice?

    /// Foreground is when another device's turn should appear in this list.
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var systemReduceMotion

    /// A card button's notification: a native card option carries `silent` and goes out as a hidden
    /// prompt (the bot acts on it, no "APPROVE …" bubble), while a genui composer button stays an
    /// ordinary visible send through the draft.
    private func handleCardSend(_ note: Notification) {
        guard let text = note.userInfo?["text"] as? String else { return }
        if note.userInfo?["silent"] as? Bool == true {
            Task { await store.model.sendCardAction(text) }
            return
        }
        store.model.draft = text
        Task { await store.model.send() }
    }

    var body: some View {
        Group {
            // Before the shell: the connect screen on a fresh install, the signed-out host's one
            // step, or the picker when several hosts are saved. One of these is the window until a
            // host with a credential is open, and none of them is a sheet over an empty app.
            if store.needsOnboarding {
                OnboardingView(store: store)
            } else if store.needsSignedOutConnectStep {
                // The one saved host is signed out: the connect step for it, filled with what is
                // already known, rather than a one-row picker.
                OnboardingView(store: store, flow: .anotherHost)
            } else if store.needsHostPicker || store.isHostChoicePending {
                HostPickerView(store: store)
            } else {
                shell
            }
        }
        // **Add another host**, from the picker: the connect step on its own, over the window.
        .sheet(isPresented: $store.isAddHostPresented) {
            OnboardingView(store: store, flow: .anotherHost)
                .frame(minWidth: 520, minHeight: 520)
                .duneSheetChrome()
        }
    }

    @ViewBuilder
    private var shell: some View {
        ZStack {
            // At full opacity this is just the frame colour. Below it the fill fades with the
            // shell, and `WindowBackdrop` clears the window's own background so the desktop is
            // what shows through instead of a washed-out solid.
            Tokens.frame
                .opacity(windowOpacity)
                .ignoresSafeArea()

            WorkspaceShell(model: store.model, store: store)
                // The plugin's boards: the shell resolves a card's URL from the pairing it already
                // holds, and a card's button comes back here as a notification.
                .environment(\.genUICards, genUICards)
                // Re-created, not merely re-drawn: `Tokens` is read at draw time by every view, and
                // a fresh subtree is what guarantees none of them kept the old palette. The model
                // lives outside this identity, so nothing about the conversation is lost.
                .id("\(themeID)-\(store.themeVersion)")
                // The window's own chrome follows the palette. A light theme on a dark system would
                // otherwise keep dark scrollers, sheets and menus around a cream page.
                .duneThemeChrome()
                // Edge to edge, on every side. Midnight has no frame inside the window: the sidebar's
                // fill and the chat's canvas run out to the window's own rounded corners, and the
                // only thing drawn over the top edge is the traffic lights. The 8 pt surround and
                // the stroked border this used to wear read as a window inside a window.
                // The whole shell fades together: fading only the frame would leave an opaque
                // conversation floating in a translucent surround.
                .opacity(windowOpacity)

            // The title bar is hidden, so nothing owns the "drag me / double-click me" strip at the
            // top of the window. This transparent view does — across the **whole** width, because
            // the traffic lights are hit-tested by the window's own frame before this content, and
            // insetting past them by hand left the band above the sidebar's search field dead.
            WindowMovableByBackground()
                .frame(width: 0, height: 0)

            TitlebarDragArea()
                .frame(height: WorkspaceShell.dragStrip)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                .allowsHitTesting(true)

            paletteOverlay
        }
        .background(WindowBackdrop(opacity: windowOpacity))
        // A card is a question the owner must answer for a bot to get past a login page. It lives here
        // rather than in the chat so the answer never becomes a message the bot can read.
        .sheet(item: $credentials.card) { card in
            CredentialCardSheet(card: card, model: store.model, center: credentials)
                .duneSheetChrome()
        }
        .task { credentials.watch(model: store.model) }
        // The three things that change which pets should exist, without the pets polling the store:
        // a bot arriving or leaving, a face being chosen, a bot being turned off on the host.
        .onChange(of: store.model.bots.map(\.id)) { _, _ in
            DesktopPetController.shared.sync()
        }
        .onChange(of: store.botFaces) { _, _ in
            DesktopPetController.shared.sync()
        }
        .onChange(of: store.model.disabledBots) { _, _ in
            DesktopPetController.shared.sync()
        }
        .onReceive(NotificationCenter.default.publisher(for: .genUICardSend)) { note in
            handleCardSend(note)
        }
        .onReceive(NotificationCenter.default.publisher(for: .genUICardFill)) { note in
            guard let text = note.userInfo?["text"] as? String else { return }
            store.model.draft = text
        }
        .onChange(of: scenePhase) { _, phase in
            // The other device's turn shows up here the moment the window comes back.
            if phase == .active {
                Task { await store.model.loadBotPreviews() }
                // …and the conversation *on screen* is checked in the same pass: on a host with no
                // engine there is no socket to replay a missed turn, so the foreground is the one
                // place the open chat can catch up. One read, only when the host is ahead of it.
                Task { await store.model.refreshOpenConversation("the window came back") }
                // The harness behind the conversation on screen is warmed now, not when the owner
                // types: fire-and-forget, so the foreground is never held behind a boot.
                store.model.prewarmSelectedConversation()
                ReplyNotifier.shared.refreshAuthorization()
            }
            // And presence follows the window: a hidden or minimised app is not reading a chat, and
            // the host treats that claim as what keeps a bot quiet.
            Task { await store.model.reportPresence(bot: phase == .active ? store.model.selectedBotID : nil) }
        }
        // Banners: the decision is the model's, the delivery is the system's. Re-run when the
        // model is replaced (a re-pair builds a fresh one), because the sink lives on the model.
        .task(id: ObjectIdentifier(store.model)) {
            ReplyNotifier.shared.onGraphite = { botID in store.selectBot(botID) }
            // The banner wears the bot's own face: the app icon cannot vary per notification, an
            // attachment can (same trick as the phone's push icons). `MacFaceCache` renders it from
            // the bot's drawn avatar, so nothing here has to hand the notifier a face.
            ReplyNotifier.shared.requestAuthorizationIfNeeded()
            ReplyNotifier.shared.updateBadge(store.model.badgeCount)
            store.model.replyNotificationSink = { note in
                if NSApp.isActive, note.botID != store.model.selectedBotID {
                    withAnimation(.spring(response: 0.42, dampingFraction: 0.82)) {
                        let replyID = "\(note.botID)-\(note.at.timeIntervalSince1970)"
                        let others = macPeek.map { current in
                            current.id == replyID ? current.others : current.others + 1
                        } ?? 0
                        macPeek = ReplyPeekNotice(id: replyID, botID: note.botID,
                                                  botName: note.botName, body: note.body, others: others)
                    }
                    ReplyNotifier.shared.updateBadge(store.model.badgeCount)
                } else {
                    ReplyNotifier.shared.post(note)
                }
            }
        }
        // The Dock tile follows every change, not just new banners: opening a chat clears its
        // count without a reply arriving.
        .onChange(of: store.model.badgeCount) { _, count in
            ReplyNotifier.shared.updateBadge(count)
        }
        .overlay(alignment: .top) {
            if let peek = macPeek {
                ReplyPeekBanner(notice: peek,
                                faceColor: store.botFaces[peek.botID]?.raw,
                                onOpen: {
                                    store.selectBot(peek.botID)
                                    withAnimation(.spring(response: 0.42, dampingFraction: 0.82)) { macPeek = nil }
                                },
                                onDismiss: {
                                    withAnimation(.spring(response: 0.42, dampingFraction: 0.82)) { macPeek = nil }
                                })
                    .frame(maxWidth: 420)
                    .padding(.top, 8)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .task(id: macPeek?.id) {
            guard let id = macPeek?.id else { return }
            try? await Task.sleep(nanoseconds: 4_500_000_000)
            if macPeek?.id == id {
                withAnimation(.spring(response: 0.42, dampingFraction: 0.82)) { macPeek = nil }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .duneShowMoreHub)) { _ in
            store.isMoreHubPresented = true
        }
        .onAppear {
            // A stored choice must be in place before the first frame is read.
            ThemeRuntime.restoreFromDefaults()
            TypeScale.restoreScale()
            // The faces' answer too: taken from the system once, then the app's own switch owns it.
            BotAvatarMotion.seedIfNeeded(reduceMotion: systemReduceMotion)
            auditLaunchSurfaces()
            // Desktop pets: one controller for the window's whole life, attached once. It restores
            // whatever was switched on last time; a second window's attach is a no-op.
            DesktopPetController.shared.attach(store: store)
            // Nothing starts focused. macOS puts the focus ring on the first focusable control of a
            // new window, which made the bot list's "+" look selected at launch until a click moved
            // it. Clearing the first responder removes that ring and leaves Tab navigation intact.
            DispatchQueue.main.async { NSApp.keyWindow?.makeFirstResponder(nil) }
            // Banners carry the bot's own portrait; the render needs a frame and the faces, so it
            // happens after the first pass rather than blocking it.
            Task { await uploadPushFaces() }
        }
        // One animation owner for the palette's whole lifecycle: the backdrop fades, the panel
        // rises a few points, and closing is the same motion in reverse.
        //
        // **Nothing here animates the panes.** `WorkspaceRoot` used to carry
        // `.animation(WorkspaceMotion.sidebar, value: store.isSidebarHidden)` as well, on top of the
        // `withAnimation` in `WorkspaceStore.toggleSidebar()` — two owners for one state change, so the
        // shell's layout ran through two transactions per frame while the pane slid. Either one alone
        // makes the `.transition` below run; the store's is the one kept, because it is the door: every
        // caller (floor toggle, ⌘S, the View menu, Escape) goes through it, while this modifier would
        // only cover the copies that happen to be inside this tree.
        .animation(WorkspaceMotion.sheet, value: store.isPalettePresented)
        // **One** sheet modifier, two routes.
        //
        // SwiftUI attaches a sheet per modifier: two `.sheet` modifiers on the same view means the
        // second is silently dropped while the first is up (and the last one wins on re-render).
        // So both doors — ⌘⇧P / "Sign in…", and the bot-settings door that the bot list's context
        // menu and the conversation's menu both open — are folded into one `.sheet(item:)` over a
        // small local route. The store stays the source of truth: the binding reads its two flags
        // and dismisses by clearing them.
        .sheet(item: presentation) { route in
            // Wrapped in a Group so the sheet's chrome can be applied to the *result* of the switch;
            // a modifier cannot be chained onto a switch statement itself.
            Group {
                switch route {
            case .signIn:
                AccountSignInSheet(store: store)
            case .workspace(let bot):
                MacWorkspaceSheet(bot: bot, client: store.workspace, model: store.model)
            case .skills(let bot):
                MacBotToolsSheet(bot: bot, kind: .skills, model: store.model)
            case .mcp(let bot):
                MacBotToolsSheet(bot: bot, kind: .mcp, model: store.model)
            case .notes(let bot):
                BotNotesSheet(botName: bot.displayName,
                              load: { try await store.model.notes(for: bot.id) },
                              save: { try await store.model.saveNotes($0, for: bot.id) })
            case .soul(let bot):
                SoulEditorSheet(
                    botName: bot.displayName,
                    fields: { await store.model.soulFields(for: bot.id) })
            case .model(let bot):
                MacModelSheet(model: store.model,
                              store: store,
                              bot: bot,
                              conversationIsOpen: store.model.selectedBotID == bot.id)
            case .routines(let bot):
                // The Mac's own panel, not the phone's sheet: same question, but this window has the
                // header row and Escape-to-close every other menu item here already has.
                MacBotRoutinesSheet(
                    bot: bot,
                    load: { try await store.model.routines(for: bot.id) },
                    setPaused: { jobID, paused in
                        try await store.model.setRoutinePaused(jobID, paused: paused, for: bot.id)
                    },
                    create: { draft in
                        try await store.model.createRoutine(draft, for: bot.id)
                    },
                    runNow: { id in try await store.model.runRoutineNow(id, for: bot.id) },
                    delete: { id in try await store.model.deleteRoutine(id, for: bot.id) },
                    deliveries: RoutineDelivery.options(
                        bots: store.model.bots.map { (profile: $0.id, name: $0.displayName) }))
            case .logs:
                // The same view Settings → About embeds, presented as the window's modal so Escape and
                // the backdrop close it like every other route here.
                ClientLogView(title: "Log", header: logHeader,
                              uploader: store.model.clientLogUploader)
            case .botSettings(let bot):
                MacBotSettingsSheet(model: store.model,
                                    store: store,
                                    bot: bot,
                                    conversationIsOpen: store.model.selectedBotID == bot.id)
            case .moreHub:
                MoreHubView(
                    loadRoutines: { try await store.model.allRoutines() },
                    botName: { id in store.model.bots.first(where: { $0.id == id })?.displayName ?? id.capitalized },
                    setPaused: { routine, paused in
                        try await store.model.setRoutinePaused(routine.id, paused: paused, for: routine.bot)
                    },
                    runNow: { routine in try await store.model.runRoutineNow(routine.id, for: routine.bot) },
                    deleteRoutine: { routine in try await store.model.deleteRoutine(routine.id, for: routine.bot) },
                    loadUsage: { try await store.model.hostUsageSummary() },
                    loadStatus: { try await store.model.hostStatusReport() },
                    loadTasks: { try await store.model.tasksOnHost() },
                    addTask: { title, bot in try await store.model.addTask(title, bot: bot) },
                    setTaskDone: { id, done in try await store.model.setTaskDone(id, done: done) },
                    deleteTask: { id in try await store.model.deleteTask(id) },
                    loadArtifacts: { try await store.model.artifactsOnHost() },
                    openSettings: {
                        NSApp.sendAction(Selector(("showSettingsWindow:")), to: nil, from: nil)
                    })
                }
            }
            .duneSheetChrome()
            // AppKit animates the sheet itself; this animates its *contents*, so switching routes or
            // filling a spinner does not jump inside an already-moving sheet.
            .transition(.opacity.animation(WorkspaceMotion.sheet))
        }
        // Every bot's face in this window resolves its stored avatar from here — the bot panel, the
        // roster, the header, the working row, the transcript's attribution rows and every sheet
        // above — so a bot that chose an avatar wears it everywhere without sixteen call sites each
        // remembering to pass it. Read off the store, which publishes `botAvatars`: saving, clearing
        // or changing a definition re-runs this and the faces follow on the next pass.
        .environment(\.botAvatars, BotAvatarLibrary(avatars: store.botAvatars))
    }

    /// What the log is *about*: build, OS, host, connection — the same header the phone and
    /// Settings → About put above the same lines.
    private var logHeader: String {
        let host = store.isPaired ? store.model.hostName : "not signed in"
        return "Dunebot \(AppVersion.marketing)\nmacOS "
            + "\(ProcessInfo.processInfo.operatingSystemVersionString) · host: \(host) · "
            + "\(store.model.connection.label)"
    }

    // MARK: - Sheets

    /// The one thing a modal can be in this window. `id` is stable per route so re-reading the
    /// store's flags does not re-present a sheet that is already on screen.
    private enum WorkspacePresentation: Identifiable {
        case signIn
        case workspace(Bot)
        case skills(Bot)
        case mcp(Bot)
        case routines(Bot)
        case model(Bot)
        case notes(Bot)
        case soul(Bot)
        case botSettings(Bot)
        case logs
        case moreHub

        var id: String {
            switch self {
            case .signIn: return "sign-in"
            case .workspace(let bot): return "workspace:\(bot.id)"
            case .skills(let bot): return "skills:\(bot.id)"
            case .mcp(let bot): return "mcp:\(bot.id)"
            case .routines(let bot): return "routines:\(bot.id)"
            case .model(let bot): return "model:\(bot.id)"
            case .notes(let bot): return "notes:\(bot.id)"
            case .soul(let bot): return "soul:\(bot.id)"
            case .botSettings(let bot): return "bot-settings:\(bot.id)"
            case .logs: return "logs"
            case .moreHub: return "more-hub"
            }
        }
    }

    /// The sign-in is the door that has to be reachable when nothing else works. Dismissing clears
    /// every flag, so a sheet can never be left queued behind the one that closed.
    private var presentation: Binding<WorkspacePresentation?> {
        Binding(
            get: {
                if store.isSignInSheetPresented { return .signIn }
                if store.isMoreHubPresented { return .moreHub }
                if store.isLogsPresented { return .logs }
                if let bot = store.workspaceBot { return .workspace(bot) }
                if let bot = store.skillsBot { return .skills(bot) }
                if let bot = store.mcpBot { return .mcp(bot) }
                if let bot = store.routinesBot { return .routines(bot) }
                if let bot = store.modelBot { return .model(bot) }
                if let bot = store.notesBot { return .notes(bot) }
                if let bot = store.soulBot { return .soul(bot) }
                if let bot = store.botSettingsBot { return .botSettings(bot) }
                return nil
            },
            set: { route in
                guard route == nil else { return }
                store.isSignInSheetPresented = false
                store.isMoreHubPresented = false
                store.isLogsPresented = false
                store.workspaceBot = nil
                store.skillsBot = nil
                store.mcpBot = nil
                store.routinesBot = nil
                store.modelBot = nil
                store.notesBot = nil
                store.soulBot = nil
                store.botSettingsBot = nil
            }
        )
    }

    // MARK: - Launch audit

    /// Say, once, what is on screen a second after launch.
    ///
    /// A blank panel appeared over the sidebar on first run and closed with Esc, and nothing in the
    /// code presents one: every surface that can be up is either a flag the user has to raise or a
    /// fixed frame the panel was not. Rather than guess at a fix, the app now names what it actually
    /// has open — its windows with their frames, plus every flag that could raise an overlay — so the
    /// culprit is read out of Settings → View log instead of inferred from a photograph.
    /// Render each bot's face for the banner cache, and upload it when a relay is registered.
    ///
    /// The cache is filled whether or not a relay exists: it is what a *local* banner reads, and the
    /// host's stored copy is only the relay's. Nothing is sent without a relay — a host with no Bark
    /// URL would only store bytes nobody reads.
    @MainActor
    private func uploadPushFaces() async {
        // One render per face, at launch and after a save; `attachment(for:)` is a file read.
        await MacFaceCache.refresh(faces: store.botFaces, avatars: store.botAvatars)
        let relay = UserDefaults.standard.string(forKey: PushRelay.urlKey) ?? ""
        guard !relay.isEmpty else { return }
        await store.model.syncPushIcons { id in
            // The drawn avatar first, the shape face for a bot without one.
            PushIcon.png(for: id, avatar: store.botAvatars[id], color: store.botFaces[id]?.raw)
        }
    }

    private func auditLaunchSurfaces() {
        #if os(macOS)
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_200_000_000)
            let windows = NSApplication.shared.windows.map { window in
                let frame = window.frame
                return "\(window.className)|title=\(window.title)|id=\(window.identifier?.rawValue ?? "-")"
                    + "|visible=\(window.isVisible)|level=\(window.level.rawValue)"
                    + "|\(Int(frame.width))x\(Int(frame.height))@\(Int(frame.minX)),\(Int(frame.minY))"
            }
            ClientLog.note("launch audit: windows=\(windows.count) [\(windows.joined(separator: " ; "))]",
                           category: "launch")
            ClientLog.note("launch audit: flags palette=\(store.isPalettePresented)"
                           + " signInSheet=\(store.isSignInSheetPresented)"
                           + " botSettings=\(store.botSettingsBot?.id ?? "-")"
                           + " computer=\(store.isComputerPanelPresented)"
                           + " reset=\(store.isResetConfirmationPresented)"
                           + " addBot=\(store.isAddBotPresented)"
                           + " manageBots=\(store.isManageBotsPresented)"
                           + " groupChat=\(store.isStartGroupChatPresented)"
                           + " groupChats=\(store.isGroupChatsPresented)"
                           + " paired=\(store.isPaired) bots=\(store.model.bots.count)",
                           category: "launch")
        }
        #endif
    }

    // MARK: - Command palette (⌘K)

    /// A floating palette, not a sheet.
    ///
    /// Sheets are window-modal on macOS: clicking the dimmed area behind one does nothing, and a
    /// verb picker that will not go away when you click outside it reads as a stuck window. So the
    /// palette is an overlay — a tappable backdrop plus the panel above it — rendered only while
    /// `isPalettePresented`, which means it covers nothing and captures nothing once closed.
    /// How a card finds its page. Built from the pairing the window already holds, so a card needs
    /// no new plumbing: the host's origin, the device, and the refresh token that mints a session.
    private var genUICards: GenUICardsResolver {
        let bot = store.model.selectedBotID ?? ""
        guard let pairing = store.pairing, !pairing.isTicketOnly,
              let origin = try? pairing.apiOrigin() else { return .unavailable }
        let cards = GenUICards(origin: origin, deviceID: pairing.deviceID, refreshToken: pairing.refreshToken)
        return GenUICardsResolver(bot: bot,
                                  url: { block in
                                      let palette = await MainActor.run { GenUIPalette.current }
                                      guard let session = await cards.session(for: bot) else { return nil }
                                      return cards.cardURL(bot: bot, block: block,
                                                           session: session, palette: palette)
                                  },
                                  palette: { GenUIPalette.current })
    }

    @ViewBuilder
    private var paletteOverlay: some View {
        // A palette with nothing to offer is a blank box; on a fresh launch the verb list is empty
        // until a bot arrives, and an empty panel is worse than no panel.
        if store.isPalettePresented && !store.commands.isEmpty {
            ZStack(alignment: .top) {
                // The backdrop dismisses; the panel is a sibling drawn above it, so its own
                // clicks never reach the backdrop's gesture.
                Color.black.opacity(0.34)
                    .ignoresSafeArea()
                    .contentShape(Rectangle())
                    .onTapGesture { store.closePalette() }
                    .transition(.opacity)
                    .accessibilityLabel("Close the command palette")

                CommandPaletteView(store: store)
                    .clipShape(RoundedRectangle(cornerRadius: Geometry.radiusPalette, style: .continuous))
                    .overlay(
                        RoundedRectangle(cornerRadius: Geometry.radiusPalette, style: .continuous)
                            .strokeBorder(Tokens.borderStrong, lineWidth: 1)
                    )
                    .shadow(color: .black.opacity(0.42), radius: 26, y: 14)
                    .padding(.top, 64)
                    .transition(.opacity.combined(with: .scale(scale: 0.97, anchor: .top)))
            }
            .onExitCommand { store.closePalette() }
        }
    }
}

/// Bot panel, conversation — in that order, at that geometry.
struct WorkspaceShell: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore

    /// Deleting a room from its own header, confirmed here: a room is host state and the verb is
    /// not undoable, so it asks once, from wherever it was raised.
    @State private var pendingRoomDelete: RoomSummary?

    /// The strip the hidden title bar's traffic lights occupy, measured from the window's top
    /// edge. The panels paint their backgrounds through it; only the sidebar's *content* starts
    /// below it, so the buttons never land on the search field.
    ///
    /// 4 pt: the house first row (its search, its toggles, its plus) sits **on the traffic lights'
    /// line**, not under it. With a 34 pt row the centre lands at 21 — within a point of the lights'
    /// 20 pt centre — and the chat header's pill is on the same line.
    static let titlebarStrip: CGFloat = 4

    /// The band that behaves like a title bar. Six points, because the content now starts at 4 and
    /// the window is movable by its background as well — the strip is a shortcut for the gesture,
    /// not the only place it works.
    static let dragStrip: CGFloat = 6

    /// One definition of the pane: the panel and the full-screen overlay differ only in their
    /// frame and in which way the full-screen button points.
    @ViewBuilder
    private func computerPane(fullScreen: Bool) -> some View {
        BotComputerPane(profile: model.selectedBot?.id ?? "",
                        displayName: model.selectedBot?.displayName ?? "this bot",
                        client: store.computer,
                        isFullScreen: fullScreen,
                        onToggleFullScreen: { store.isComputerFullScreen = !fullScreen },
                        onClose: { store.closeComputerPanel() })
    }

    private var sidebarBinding: Binding<CGFloat> {
        Binding(get: { store.sidebarWidth },
                set: { store.setSidebarWidth($0) })
    }

    var body: some View {
        ZStack(alignment: .trailing) {
            HStack(spacing: 0) {
                // Collapsed, the panel, its drag strip and the hairline all go: a hidden panel that
                // still reserves 201 pt of chrome is not hidden.
                if !store.isSidebarHidden {
                    BotSidebarView(model: model, store: store)
                        .frame(width: store.sidebarWidth)
                        // Animate the pane out to the leading edge and back, rather than deleting it from the
                        // HStack on one frame (reported 2026-11-17: "sidebar opening and closing is janky").
                        // The store wraps the toggle in `withAnimation`, which is what makes the removal
                        // a transition instead of a snap.
                        .transition(.move(edge: .leading).combined(with: .opacity))

                    PaneDivider(width: sidebarBinding,
                                range: WorkspaceStore.sidebarFloor...Geometry.sidebarMax,
                                onCommit: { store.endSidebarDrag() })

                    // The divider strip is `Geometry.paneDivider` of hit area; the boundary line itself
                    // is this one hairline, so the shell adds paneDivider + 1 to the conversation's
                    // minimum — the same sum `DuneMacApp`'s window minimum is built from.
                    Hairline(.vertical)
                        .transition(.move(edge: .leading).combined(with: .opacity))
                }

                // One pane, two kinds of conversation: a bot's endless chat, or a room. A room is not a
                // window on top of the app — it is the app, and closing it returns to the bot underneath.
                Group {
                    if let room = model.activeRoom {
                        RoomChatView(room: room,
                                     icons: store.botFaces,
                                     presentation: .pane,
                                     load: { roomID, since in try await model.roomPage(roomID, since: since) },
                                     loadOlder: { roomID, before in
                                         try await model.roomPage(roomID, since: nil, before: before, limit: 200)
                                     },
                                     loadCached: { roomID in await model.cachedRoomPage(roomID) },
                                     storeCached: { roomID, page in await model.cacheRoomPage(roomID, page: page) },
                                     send: { roomID, text, files in
                                         try await model.sendRoomMessage(roomID, text: text, attachments: files)
                                     },
                                     sendIdentified: { roomID, text, eventID in
                                         try await model.sendRoomMessage(roomID, text: text, eventID: eventID)
                                     },
                                     uploadAttachment: { roomID, uploadID, name, mediaType, data in
                                         try await model.uploadRoomAttachment(roomID, uploadID: uploadID,
                                                                              name: name, mediaType: mediaType, data: data)
                                     },
                                     sendWithAttachmentIDs: { roomID, text, eventID, ids in
                                         try await model.sendRoomMessage(roomID, text: text, eventID: eventID,
                                                                         attachmentIDs: ids)
                                     },
                                     statusLookup: { roomID, eventID in
                                         try await model.roomSendStatus(roomID, eventID: eventID)
                                     },
                                     downloadAttachment: { roomID, attachmentID in
                                         try await model.downloadRoomAttachment(roomID, attachmentID: attachmentID)
                                     },
                                     storageScope: model.cacheScopeKey,
                                     onActivity: { Task { await model.refreshRooms() } },
                                     onLatestSeq: { model.markRoomRead(room.id, seq: $0) },
                                     onClose: { model.closeRoom() },
                                     sidebarHidden: store.isSidebarHidden,
                                     onToggleSidebar: { store.toggleSidebar() },
                                     onDelete: { pendingRoomDelete = room },
                                     onRename: { name in try await model.renameRoom(room.id, to: name) },
                                     renameSignal: $model.renameRequest,
                                     markdown: { markdownMessage($0) },
                                     refreshSignal: model.refreshTick)
                    } else {
                        ConversationPane(model: model, store: store)
                    }
                }
                    // With the computer beside it the reading pane hands back some width rather than
                    // pushing the window's edges out of view.
                    //
                    // **Width, and only width.** Nothing here reads a pane's state, and nothing in the
                    // conversation does: its header height, its top inset, the transcript's measure and
                    // the composer's position are the same numbers whether the bot list is showing or
                    // the panel is open. That is what makes one smooth horizontal move possible — there
                    // is no vertical value on this side of the divider for a pane to move.
                    .frame(minWidth: store.isComputerPanelPresented
                                  ? WindowLayout.conversationMinWithComputer
                                  : WindowLayout.conversationMin,
                           maxWidth: .infinity,
                           maxHeight: .infinity)
                    // A new bot is a new conversation: re-creating the pane drops the old scroll
                    // position and any approval sheet that belonged to the last bot.
                    .id(model.activeRoom.map { "room-\($0.id)" } ?? model.selectedBotID ?? "no-bot")
                    // One layout for the whole move, resolved at the width it is going to have.
                    //
                    // Without this the column's width is an animated value, so the transcript is
                    // handed a *new* width on every frame of the pane's 180 ms: the text re-wraps
                    // eleven times, every row's height changes with it, the scroll view's document
                    // grows and shrinks, and the reader sees the conversation bob up and down while the
                    // pane slides (reported 2026-11-25). A geometry group resolves the subtree once,
                    // against the final width, so the only thing in motion is the pane's own edge.
                    .geometryGroup()

            // The bot's own panel, on the trailing edge: the phone's drawer as a pane. It is not
            // modal — the transcript keeps scrolling behind it, and a compaction keeps reporting
            // into it while you watch.
            //
            // The shared computer borrows **this** slot, not the sidebar's and not a fourth pane:
            // the computer is a row on this panel, so it opens where the row is.
            // `isBotPanelPresented` is left alone, so closing the computer hands the panel back
            // exactly as it was (reported 2026-11-14, twice: first it was a third pane, then the
            // wrong edge). What stays here while the computer is open is only the width it is drawn
            // over — the pane itself is a sibling of this row, so it can change size without
            // changing parent.
            if store.isComputerPanelPresented {
                Color.clear
                    .frame(width: store.isComputerFullScreen
                           ? 0
                           : max(WindowLayout.botPanelWidth, WindowLayout.computerMin))
            } else if store.isBotPanelPresented {
                // A pane on the trailing edge: **width only**. Its own frame is a `width`, and this
                // slot adds neither height nor padding, so opening it cannot move the conversation's
                // header, its insets or its composer a point — the transcript is handed less room to
                // the right and nothing above or below it changes.
                MacBotPanel(model: model, store: store)
                    .frame(maxHeight: .infinity)
                    .transition(.move(edge: .trailing))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)

        // The computer, beside the conversation rather than over it: you read what the bot says about
        // the errand while watching it do the errand, and full screen is that same pane with a
        // window-sized frame.
        //
        // One pane, one place in the tree, whatever size it is. Two slots — a pane in the row above
        // for the panel, another in an overlay for full screen — meant SwiftUI built a **second**
        // pane for the full-screen state, and a new pane is a new viewer, a new ticket and a new
        // socket; its predecessor hands the control lease back on the way out, so going full screen
        // while in control threw the session away. Same view, new frame.
        if store.isComputerPanelPresented {
            computerPane(fullScreen: store.isComputerFullScreen)
                // The panel's own width, with a computer's floor: narrower than this and the screen
                // inside stops being readable.
                .frame(width: store.isComputerFullScreen
                       ? nil
                       : max(WindowLayout.botPanelWidth, WindowLayout.computerMin))
                .frame(maxWidth: store.isComputerFullScreen ? .infinity : nil,
                       maxHeight: .infinity)
                .background(Tokens.canvas)
                .transition(.move(edge: .trailing))
        }
    }
    // The panes start at the **window's** top edge, not at the bottom of the strip a title bar
    // would occupy. `.hiddenTitleBar` removed the bar but not the inset that stood where it
    // was, so both panes began 32 pt down and the transcript was clipped against that line,
    // cutting the first visible line through its glyphs. Midnight has no such strip: its text
    // runs to the edge and dissolves under its own floating pill. The traffic lights need no
    // reservation — they live in the window's frame view and are hit-tested before this content
    // — and the 6 pt drag strip still owns the gesture at the top.
    .ignoresSafeArea(.container, edges: .top)
    // A third pane in a narrow window is grown, not clipped.
    .background(WindowWidthFitter(minimum: store.minimumWindowWidth).frame(width: 0, height: 0))
    .background(Tokens.canvas)
    // Escape closes the topmost pane. The catcher sits under the shell, so it sees the key
    // before any view that might want it — except a text field, which keeps it.
    .background(EscapeKeyCatcher { store.closeTopmostOnEscape() }
                    .frame(width: 0, height: 0))
    // The computer's full screen is the **window's** full screen, not a bigger rectangle inside
    // it: the sidebar, the transcript and the traffic lights all go. Leaving it the system's way
    // (green button, ⌃⌘F) puts the pane back in its panel through the same flag Escape uses.
    .background(WindowFullScreenDriver(isFullScreen: store.isComputerFullScreen,
                                       onExit: { store.isComputerFullScreen = false })
                    .frame(width: 0, height: 0))
        .confirmationDialog(
            pendingRoomDelete.map { "Delete \($0.name)?" } ?? "Delete this group chat?",
            isPresented: Binding(get: { pendingRoomDelete != nil },
                                 set: { if !$0 { pendingRoomDelete = nil } }),
            titleVisibility: .visible
        ) {
            Button("Delete group chat", role: .destructive) {
                guard let room = pendingRoomDelete else { return }
                pendingRoomDelete = nil
                Task {
                    try? await model.disbandRoom(room.id)
                    model.closeRoom()
                    await model.refreshRooms()
                }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pendingRoomDelete = nil }
            .duneFocusQuiet()
        } message: {
            Text("The room is removed from every device. Its transcript stays on the host.")
        }
    }
}

// MARK: - Previews

private struct WorkspaceRootPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        WorkspaceRoot(store: store)
            .frame(width: 1280, height: 820)
            .preferredColorScheme(.dark)
            .task { await store.attachPreviewHost() }
    }
}

private struct WorkspaceRootApprovalPreview: View {
    @StateObject private var store = PreviewWorkspace.store(.approval)

    var body: some View {
        WorkspaceRoot(store: store)
            .frame(width: 1280, height: 820)
            .preferredColorScheme(.dark)
            .task { await store.attachPreviewHost() }
    }
}

private struct WorkspaceRootPalettePreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        WorkspaceRoot(store: store)
            .frame(width: 1280, height: 820)
            .preferredColorScheme(.dark)
            .task {
                await store.attachPreviewHost()
                store.openPalette()
            }
    }
}

#if DEBUG
#Preview("Workspace") {
    WorkspaceRootPreview()
}
#endif

#if DEBUG
#Preview("Workspace · approval waiting") {
    WorkspaceRootApprovalPreview()
}
#endif

#if DEBUG
#Preview("Workspace · palette open") {
    WorkspaceRootPalettePreview()
}
#endif
