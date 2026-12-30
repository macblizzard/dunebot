import SwiftUI
import UIKit
import UniformTypeIdentifiers
import DuneKit
import DuneAppKit
import DuneA2UI
import DuneCards
import DuneUI
import DuneVoice

/// The conversation's modal destinations. One typed route owns every bot-feature sheet, so a
/// fast alternate tap or a dismissal cannot leave two presentations competing on the same root.
private enum ConversationRoute: String, Identifiable {
    case workspace, model, skills, mcp, notes, soul, memory, routines
    case botSettings, approval, rename, archive, export, edit

    var id: String { rawValue }
}

/// The conversation with one bot — one endless thread, always.
///
/// There is no session browser here and none anywhere else: opening a bot asks the model
/// for that bot's stored (or freshly created) session and attaches to it. The header is
/// the bot, the model the host named, the wire latency and how full the context window is;
/// the only two things you can do to the thread — compact it or reset it — sit behind the
/// overflow menu, and resetting asks first.
struct ConversationScreen: View {
    @ObservedObject var model: AppModel
    @ObservedObject private var liveTurn: LiveTurnStore
    @ObservedObject private var liveToolStore: LiveToolStore
    @EnvironmentObject private var app: AppEnvironment
    /// The custom back button below is the only way out, so this view needs the dismissal itself.
    @Environment(\.dismiss) private var dismiss

    let bot: Bot

    init(model: AppModel, bot: Bot) {
        self.model = model
        self.bot = bot
        _liveTurn = ObservedObject(wrappedValue: model.liveTurn)
        _liveToolStore = ObservedObject(wrappedValue: model.liveToolStore)
    }

    /// Grouping is memoised: see `TranscriptRowCache`.
    @State private var rowCache = TranscriptRowCache()
    @State private var historicalRowCache = ChatHistoricalRowCache()
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    /// Where the drawn A2UI surfaces are, so a tap on one does not resign the keyboard.
    @State private var surfaceFrames: [CGRect] = []
    @State private var sessionID: SessionID?
    @State private var isOpening = true
    /// One typed root sheet route for all bot-feature destinations.
    @State private var route: ConversationRoute?
    /// The composer-docked request bar collapses to one line; arriving requests reopen it.
    @State private var promptDockMinimized = false
    @State private var showResetConfirm = false
    /// The host/bot/session the reset confirmation was opened for. Captured at presentation,
    /// not execution, so a switch while the dialog is open cannot retarget the destructive call.
    @State private var resetIdentity: RouteIdentity?
    @State private var renameDraft = ""
    @State private var renameOriginal = ""
    @State private var showComputer = false
    @State private var notice: String?
    @State private var lastSeenRequestCount = 0
    /// The prepend counter this screen has already reacted to (see the transcript's onChange).
    @State private var lastSeenEarlierLoads = 0
    @State private var hasLoaded = false
    @State private var keyboardHeight: CGFloat = 0
    @State private var keyboardScreenSize: CGSize = .zero
    @State private var keyboardScrollTask: Task<Void, Never>?
    @State private var isDraggingTranscript = false
    /// The composer's measured height, so the transcript's last row can be scrolled clear of it.
    /// The capsule changes height with the field, and a guessed constant left the last message
    /// under the controls as soon as a second line was typed.
    @State private var composerHeight: CGFloat = 0
    @State private var headerChromeHeight: CGFloat = 48
    #if DEBUG
    @AppStorage("dunebot.debug.chatBackdropMode") private var backdropMode: ChatBackdropMode = .variableRadius
    @State private var showNativeBlurFixture = false
    #else
    private let backdropMode: ChatBackdropMode = .legacy
    #endif

    /// The bot's swatch, from the shared face cache: your own bubbles are drawn in it, so the one
    /// place that says which bot you are talking to does not need a label.
    ///
    /// One rule, `BotAvatarTint.resolve` — the drawn avatar's stored colour when the bot has one, its
    /// shape face otherwise. Written out here before, which is why a bot with a drawn green avatar
    /// kept the blue bubble its old shape face had picked.
    private var botTint: Color {
        BotAvatarTint.resolve(botID: bot.id,
                              face: app.botFaces[bot.id],
                              document: app.botAvatars[bot.id]).color
    }

    /// The conversation's verbs, as a page rather than the bar's ⋯ (see `ConversationDrawer`).
    @State private var showDrawer = false

    /// Whether the transcript's own end is on screen, and whether the reader still wants it there.
    ///
    /// Two facts, deliberately separate. `bottomDistance` is measured — how far the sentinel sits
    /// below the viewport — so it cannot be fooled by a lazy row being re-laid out. `followsStream`
    /// is intent: a reader who drags upward stops being followed until they come back to the end,
    /// which is why the transcript no longer yanks itself down while a bot is still writing.
    @State private var followsStream = true
    @State private var atBottom = true
    /// Commands into the fixed-height transcript table.
    @State private var scrollController = ChatTranscriptController()
    /// Expansion state shared with the precomputed row model.
    @StateObject private var chatExpansions = ChatExpansionStore()
    /// Card states reported by the row views so the row model can reserve the loaded height.
    @State private var chatCardStates: [String: CardLoader.State] = [:]
    /// Current transcript width, used to precompute every row height before the table asks.
    @State private var transcriptWidth: CGFloat = 393

    /// Whether the end of the transcript is on screen, taken from the measurement rather than from a
    /// state flag that only moved when the flag disagreed with itself.
    ///
    /// The old version kept a bool and only wrote it on a *change*, so a drag that ended on a value
    /// the flag had already recorded left it wrong — the control stayed hidden with the last line
    /// off screen, or stayed up over a chat sitting at the bottom. A measurement cannot go stale.
    private var isAtBottom: Bool { atBottom }
    /// At most one coalesced scroll in flight: a token arriving while one is queued must not queue
    /// a second. That, not the scrolling itself, is what made the screen flicker.
    @State private var followTask: Task<Void, Never>?

    /// Bumped when a conversation finishes opening. The jump runs a few times because a lazy
    /// transcript lays its rows out over several frames, and a single scroll taken on the first
    /// frame lands near the top of the history instead of its end.
    @State private var openScrollSignal = 0
    /// Backgrounding is an audio teardown: the loop reads this.
    @Environment(\.scenePhase) private var scenePhase
    @State private var showAttachmentMenu = false
    /// The `/help` command opens the full catalogue rather than sending a help request to the host.
    @State private var showingCommandHelp = false
    @State private var attachmentSource: AttachmentSource?

    /// One voice controller per conversation screen: recording, transcription and
    /// playback share an audio session, so they must not race each other.
    @StateObject private var voice = VoiceController()
    /// The hands-free conversation, one per open chat. It shares the microphone with `voice` by
    /// taking turns: while the loop is on, the dictation control is disabled.
    @StateObject private var voiceLoop = VoiceLoopController()
    /// What a Shortcut asked for. A talk ask waits here while the conversation opens, and lands as a
    /// start once the host session exists — the loop sends turns, so it needs one.
    @ObservedObject private var shortcuts = ShortcutInbox.shared
    /// A talk ask is armed until both facts it needs are true: an open session and a front app.
    /// `scenePhase` is a value read, not a live clock, so the wait is retried on the view's own
    /// `onChange` rather than spun inside one async call.
    @State private var voiceStartRequested = false
    /// Opt-in and never persisted: speaking replies is a per-visit choice.
    @State private var speakReplies = false
    @State private var lastSpokenEntryID: String?
    /// The row currently being read aloud by the screen's one speech controller, so its card can
    /// offer Stop and no other row claims to be speaking.
    @State private var readAloudEntryID: String?
    @State private var isSearching = false
    @State private var searchText = ""
    @State private var searchIndex = 0
    /// Bumped by every Find navigation; an async scroll from an older query/index/match is
    /// discarded before it can move the viewport.
    @State private var searchScrollToken = 0
    @FocusState private var searchFocused: Bool
    /// The composer's caret, owned here rather than inside `Composer` so the screen can hand it back
    /// after a resume: a tap during a cold start used to land on a disabled field and vanish.
    @FocusState private var composerFocused: Bool
    /// A tap that landed on the composer while the conversation was still opening.
    @State private var composerTapWhileOpening = false

    private static let bottomID = "conversation-bottom"
    private static let streamingSearchID = "conversation-streaming-search"

    /// A pick can now carry a whole selection: the pickers return everything that was chosen, in
    /// the order it was chosen, and each one queues itself. A batch where some items failed still
    /// lands the ones that did not.
    private func accept(_ result: Result<[AttachmentPayload], Error>) {
        let sourceIdentity = attachmentIdentity
        attachmentSource = nil
        attachmentIdentity = nil
        guard sourceIdentity == currentIdentity else { return }
        switch result {
        case .success(let payloads):
            let before = model.pendingAttachments.count
            for payload in payloads {
                model.addPendingAttachment(name: payload.name, data: payload.data, isImage: payload.isImage)
            }
            // Some of the batch was refused (the cap, or a size the sender will not take): say so
            // instead of letting the missing files look like a picker that ignored them.
            if model.pendingAttachments.count < before + payloads.count {
                notice = model.lastSendError ?? "Some attachments could not be added."
            }
        case .failure(let error):
            notice = error.localizedDescription
        }
    }

    /// The menu closes before the picker opens: they are separate presentations and the
    /// overlay must not sit on top of a system sheet.
    private func pick(_ source: AttachmentSource) {
        closeAttachmentMenu()
        attachmentIdentity = currentIdentity
        switch source {
        case .camera:
            guard UIImagePickerController.isSourceTypeAvailable(.camera) else {
                notice = AttachmentPickerError.cameraUnavailable.localizedDescription
                return
            }
            attachmentSource = .camera
        case .photos:
            attachmentSource = .photos
        case .files:
            attachmentSource = .files
        }
    }

    private func closeAttachmentMenu() {
        showAttachmentMenu = false
    }

    private var title: String { bot.displayName }

    /// What is waiting in chats that are not this one.
    ///
    /// The count cannot live on the back button: iOS draws a custom bar button inside its own glass
    /// capsule, which pushed the title off centre and cost the edge-swipe (hiding the system back
    /// button disables it). It sits in the header strip instead, next to the model, and a tap goes
    /// back to the list where every row carries its own badge.
    private var unreadElsewhere: Int { model.unreadElsewhere(excludingBot: bot.id) }

    /// First-row top padding inside the transcript.
    ///
    /// On iOS 26 the header is a real `safeAreaBar`: it already insets the scroll view, so the
    /// transcript only wants a small gap under it. Below 26 the header is an overlay and the
    /// transcript keeps the clearance it always had.
    private var transcriptTopPadding: CGFloat {
        ChatChromeGeometry.transcriptTopInset(safeTop: 0, headerHeight: 60, extra: 8)
    }

    /// Bottom inset reserved for the composer, the home indicator and the jump band. The table
    /// adds the window's safe-area bottom itself, matching `ChatChromeGeometry`.
    private var transcriptBottomInset: CGFloat {
        ChatChromeGeometry.transcriptBottomInset(composerHeight: composerHeight + 2,
                                                 safeBottom: 0,
                                                 jumpVisible: true)
    }

    /// A card button's notification: a native card option carries `silent` and goes out as a hidden
    /// prompt (the bot acts on it, no "APPROVE …" bubble in the chat), while a genui composer button
    /// stays an ordinary visible send through the draft. Kept out of the view chain for the compiler.
    private func handleCardSend(_ note: Notification) {
        guard let text = note.userInfo?["text"] as? String else { return }
        if note.userInfo?["silent"] as? Bool == true {
            Task { await model.sendCardAction(text) }
            return
        }
        model.draft = text
        Task { await model.send() }
    }


    /// The drawer layer, kept out of `body` so the main view expression stays inside Swift's
    /// type-check budget.
    private var drawerLayer: some View {
        ZStack {
                        if showDrawer {
                            BotActivityHost(store: model.botActivityStore, botID: bot.id) { activity, _ in
                                ConversationDrawer(
                                title: title,
                                subtitle: bot.description,
                                face: app.botFaces[bot.id],
                                botID: bot.id,
                                activity: activity,
                                isCompressing: model.isCompressing,
                                hasAnyUnread: model.hasAnyUnread,
                                canSpeak: lastAssistantReply != nil,
                                speakReplies: speakReplies,
                                onComputer: { closeDrawer(); showComputer = true },
                                onWorkspace: { openRoute(.workspace) },
                                onModel: { openRoute(.model) },
                                onSkills: { openRoute(.skills) },
                                onMCP: { openRoute(.mcp) },
                                onRoutines: { openRoute(.routines) },
                                onNotes: { openRoute(.notes) },
                                onSoul: { openRoute(.soul) },
                                onMemory: { openRoute(.memory) },
                                onSearch: { closeDrawer(); isSearching = true; searchFocused = true },
                                onSettings: { openRoute(.botSettings) },
                                onCompact: { closeDrawer(); Task { await model.compressNow() } },
                                onMarkAllRead: { closeDrawer(); model.markAllRead() },
                                onSpeakChange: { enabled in
                                    speakReplies = enabled
                                    if !enabled { voice.stopSpeaking() }
                                    // History is not replayed: mark what exists now.
                                    if enabled { lastSpokenEntryID = lastAssistantReply?.id }
                                },
                                onReset: { closeDrawer(); resetIdentity = currentIdentity; showResetConfirm = true },
                                // Memberwise order: these sit between `onReset`/`canReset` and `onClose`.
                                canReset: model.isAvailable(.sessionCreate),
                                conversationTitle: model.hostConversationTitle,
                                canTitle: model.isAvailable(.sessionTitle),
                                canArchive: model.isAvailable(.sessionArchive),
                                archivedCount: model.archivedConversations.count,
                                onRename: {
                                    let original = model.hostConversationTitle ?? ""
                                    renameOriginal = original
                                    renameDraft = original
                                    renameIdentity = currentIdentity
                                    openRoute(.rename)
                                },
                                onArchive: {
                                    closeDrawer()
                                    Task { await model.archiveConversation() }
                                },
                                onArchivedList: {
                                    Task { await model.loadArchivedConversations() }
                                    openRoute(.archive)
                                },
                                onShareChat: { openRoute(.export) },
                                onClose: { closeDrawer() })
                            }
                                // Rises from the bottom: the page belongs to this chat, and one that slid in
                                // from the side read as a panel someone had pushed into it.
                                .transition(.move(edge: .bottom))
                                .zIndex(2)
                                // The archive count on the page is the host's, read when the page opens: a
                                // reset on another device must show up here without the page being rebuilt.
                                .onAppear { Task { await model.loadArchivedConversations() } }
                        }
        }
    }

    var body: some View {
        screenWithSheets
    }

    /// The transcript with the floating header above it.
    ///
    /// iOS 26: the header is a custom `safeAreaBar`, which is what makes the system extend its
    /// scroll-edge effect under it — rows passing beneath the glass pill blur and fade at the top
    /// edge like a system bar. Below 26 the header stays a plain overlay (no edge effect exists).
    /// The header floats over the transcript so rows scroll underneath its glass controls and the
    /// Liquid Glass material has something to refract. The UIKit table cannot take part in
    /// `.safeAreaBar`'s scroll-edge effect, so the overlay is used on every iOS version.
    private var transcriptAndHeader: some View {
        transcriptScroll
            .overlay(alignment: .top) {
                if backdropMode.usesSwiftUIOverlay {
                    outerBackdropProbe
                }
            }
            .overlay(alignment: .top) {
                floatingTop
                    .background(
                        GeometryReader { geo in
                            Color.clear.preference(key: HeaderChromeHeightKey.self,
                                                   value: geo.size.height)
                        }
                    )
                    .onPreferenceChange(HeaderChromeHeightKey.self) { height in
                        if height > 1, abs(height - headerChromeHeight) > 0.5 {
                            headerChromeHeight = height
                        }
                    }
            }
            #if DEBUG
            .overlay(alignment: .bottomLeading) {
                backdropDiagnosticMenu
                    .padding(.leading, 12)
                    .padding(.bottom, composerHeight + 16)
            }
            .fullScreenCover(isPresented: $showNativeBlurFixture) {
                NativeChatBlurFixture()
            }
            #endif
    }

    /// The group chat uses a SwiftUI sibling above its scroll view. Try that composition here
    /// without replacing the UIKit transcript, and without masking the plain material probe.
    private var outerBackdropProbe: some View {
        GeometryReader { geo in
            let height = ChatChromeGeometry.headerBackdropHeight(
                safeTop: geo.safeAreaInsets.top, headerHeight: headerChromeHeight)
            Group {
                if backdropMode == .swiftUIMaterial {
                    Rectangle().fill(.regularMaterial)
                } else {
                    ProgressiveHeaderBackdrop(material: .systemMaterial)
                }
            }
            .frame(height: height)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .ignoresSafeArea(.container, edges: .top)
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    #if DEBUG
    private var backdropDiagnosticMenu: some View {
        Menu {
            Picker("Header blur diagnostic", selection: $backdropMode) {
                ForEach(ChatBackdropMode.allCases) { mode in
                    Text(mode.title).tag(mode)
                }
            }
            Button("Open native blur test", systemImage: "testtube.2") {
                showNativeBlurFixture = true
            }
        } label: {
            Label("Blur: " + backdropMode.title, systemImage: "circle.lefthalf.filled")
                .font(.caption.weight(.semibold))
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .foregroundStyle(Tokens.textPrimary)
                .background(Tokens.surface, in: Capsule())
        }
        .accessibilityIdentifier("chatBackdropDiagnosticMenu")
        .duneFocusQuiet()
    }
    #endif

    /// The screen's own chrome, up to but not including the sheets.
    private var baseScreen: some View {
        transcriptAndHeader
        .overlay(alignment: .bottom) { floatingComposer }
        // The speaker finished (or was stopped): no row claims to be reading any more.
        .onChange(of: voice.state) { _, state in
            if state == .idle { readAloudEntryID = nil }
        }
        // The verbs, over the whole screen (composer included): a page, not a card.
        .overlay { drawerLayer }
        // The pill and the composer, floating over the transcript rather than framing it.

        .animation(Motion.messageIn, value: showDrawer)
        // No navigation bar: it drew an opaque band over the top of the transcript, and the pill
        // that says which bot this is had to live inside it. Both are the desktop's arrangement
        // now — the transcript runs the full height of the screen and the chrome floats over it.
        .toolbar(.hidden, for: .navigationBar)
        // The bar went; the swipe back is not allowed to go with it.
        // Off while the bot's page is up: that page is its own screen with its own way out, and a
        // swipe there would pop the chat out from under it.
        .restoresSwipeBack(enabled: !showDrawer)
        .background(Tokens.canvas)
        // The wire's own notice, when it has one: a socket that dropped mid-turn still has to say
        // so, and it went out with the chrome that used to carry it.
        .mobileConnectionBanner(connection: app.visibleConnection,
                                turnRunning: model.isStreaming,
                                host: app.hostLabel,
                                cachedSince: model.cachedTranscriptSavedAt ?? model.cachedRosterSavedAt,
                                nextRetryAt: model.nextReconnectAt,
                                retry: { Task { await app.reconnect() } })
        // A card in this conversation: the phone already holds the pairing, so the resolver is one
        // call, and a card's button comes back as a notification.
        .environment(\.genUICards, app.genUICards(for: bot.id))
        .onReceive(NotificationCenter.default.publisher(for: .genUICardSend)) { note in
            handleCardSend(note)
        }
        .onReceive(NotificationCenter.default.publisher(for: .genUICardFill)) { note in
            guard let text = note.userInfo?["text"] as? String else { return }
            model.draft = text
        }
        .onAppear {
            model.setVisibleBot(bot.id)
            // The host does not push a bot's replies to the device reading it.
            Task { await model.reportPresence(bot: bot.id) }
        }
        .onChange(of: sessionID) { _, opened in
            // A tap that arrived while the conversation was opening is the tap the user meant:
            // hand it the caret now that the field accepts one, never inside the touch itself.
            guard opened != nil, composerTapWhileOpening else { return }
            composerTapWhileOpening = false
            Task { @MainActor in composerFocused = true }
        }
        .onDisappear {
            // The microphone belongs to the conversation that is on screen; this one is leaving.
            voiceLoop.stop()
            model.setVisibleBot(nil)
            // The open is this screen's business: leaving it cancels the host call and clears the
            // gate, so the next open (of this bot or another) starts clean. `endOpen` only acts when
            // this screen's bot is the one opening, so a screen that is disappearing *because* the
            // next one was pushed cannot cancel the next one.
            model.endOpen(bot.id)
            Task { await model.reportPresence(bot: nil) }
            // A talk ask belongs to the screen that was asked for: leaving it unspent is a
            // microphone that opens under the next chat.
            if voiceStartRequested {
                voiceStartRequested = false
                _ = shortcuts.takeTalk(botID: bot.id)
            }
        }
        .task(id: bot.id) {
            voice.transport = app.makeVoiceTransport()
            wireVoiceLoop()
            // Arm before the open: the ask may already be waiting from the push that created this
            // screen (a Shortcut sets it before the push, so no `onChange` is left to fire).
            voiceStartRequested = shortcuts.talkBotID == bot.id
            await openConversation()
            // After the open, never before it: a talk ask that runs without a session is a
            // microphone the loop refuses to open. A failed open is said once here, because no
            // later event is coming to say it.
            if voiceStartRequested, sessionID == nil {
                voiceStartRequested = false
                _ = shortcuts.takeTalk(botID: bot.id)
                voiceLoop.reportUnavailable("The conversation could not open, so voice did not start. Try again in a moment.")
            } else {
                await startRequestedVoiceIfPossible()
            }
        }
        // The ask can also arrive while this chat is already the top of the stack — a second "talk
        // to Aria" from Siri, or the same bot without a push to re-create this screen.
        .onChange(of: shortcuts.talkBotID) { _, botID in
            guard botID == bot.id else { return }
            Task { await startVoiceFromShortcut() }
        }
        // Another chat's unread is this screen's badge, so the rooms are swept while the
        // conversation is open instead of waiting for the list to reappear. The *bots* are not
        // swept here: `AppModel` runs one clock for those (`unreadSweepInterval`) and a second
        // loop in this view meant every open chat polled the host twice as often as the model
        // asked for — which is how an innocent-looking `.task` becomes battery.
        .task(id: model.queuedEditedText) {
            // A successful queued-message Edit is delivered through the model, never by writing
            // the composer before the host acknowledged the removal.
            if let text = model.consumeQueuedEditedText(), !text.isEmpty {
                adoptQueuedText(text)
            }
            while !Task.isCancelled {
                await model.refreshRooms()
                try? await Task.sleep(nanoseconds: 25_000_000_000)
            }
        }
        .onChange(of: app.hostOrigin) { _, _ in
            model.clearQueueActionFailure()
            // A re-pair or host switch changes the endpoint the controller may talk to — and must
            // not leave a conversation making requests to the host that just went away. Keyed by
            // the origin, not the display name: a host rename does not restart voice.
            voiceLoop.stop()
            voice.cancel()
            voice.transport = app.makeVoiceTransport()
            wireVoiceLoop()
        }
        .onChange(of: model.transcript.count) { _, _ in
            speakNewReplyIfNeeded()
        }
        // The completion is the loop's door into speaking: the row is already in the transcript,
        // and the text is the host's own, not something re-read from the screen.
        .onChange(of: model.lastCompletion) { _, completion in
            guard let completion else { return }
            voiceLoop.noteTurnCompleted(session: completion.session, text: completion.text)
        }
        // Backgrounding a phone must close the microphone: iOS will suspend the capture anyway, and
        // a loop that thinks it is listening while the stream is dead is worse than one that stops.
        // Only `.background` — `.inactive` also fires for the notification shade and the app
        // switcher, and a conversation that ends because a notification arrived is not a
        // conversation. Calls and Siri are handled by the audio session's own interruption.
        .onChange(of: scenePhase) { _, phase in
            if phase == .background { voiceLoop.noteBackgrounded() }
            if phase == .active, voiceStartRequested {
                Task { await startRequestedVoiceIfPossible() }
            }
        }
        .onChange(of: model.pendingRequests.count) { count in
            let arrived = hasLoaded && count > lastSeenRequestCount
            lastSeenRequestCount = count
            guard arrived, model.pendingRequests.first != nil else { return }
            Haptics.approvalArrived()
            // A waiting request docks above the composer instead of throwing a sheet over the
            // chat. It stays there until answered, and can be folded to one line.
            promptDockMinimized = false
        }
        // The screen gets the whole sheet: a 1440x900 desktop in a half-height cover is a
        // thumbnail with buttons, which is what the pane already offers before you open it.
        // A page, not a sheet: the desktop is dragged, tapped and pinched inside this view, and a
        // sheet's own drag gesture took those touches and dismissed the window mid-task.
    }

    /// The sheets get their own hop in the chain. Eleven `.sheet` modifiers on one expression is
    /// past what the type-checker will chew ("unable to type-check this expression in reasonable
    /// time"); two chains of a few each draw the same UI and compile in a second.
    private func openRoute(_ destination: ConversationRoute) {
        closeDrawer()
        route = destination
    }

    private var renameDirty: Bool { renameDraft != renameOriginal }

    /// The host, bot and session a modal route was opened for. Applying a result is only allowed
    /// while all three still describe what is on screen.
    private struct RouteIdentity: Equatable {
        let origin: String
        let botID: String
        let sessionID: SessionID?
    }

    @State private var renameIdentity: RouteIdentity?
    @State private var attachmentIdentity: RouteIdentity?
    @State private var editText = ""
    @State private var editIdentity: RouteIdentity?
    @State private var showReplaceDraftConfirm = false
    /// Text from a successful queued-message Edit or an explicit "Copy as new message" that will
    /// replace a non-empty draft only after the person confirms. Never written automatically then.
    @State private var queuedReplacement: String?

    private var currentIdentity: RouteIdentity {
        RouteIdentity(origin: app.hostOrigin, botID: model.selectedBotID ?? bot.id,
                      sessionID: model.selectedSessionID)
    }

    /// One root sheet source: the switch owns every bot-feature destination, while the system
    /// attachment picker, the computer cover and confirmation dialogs stay explicit siblings.
    @ViewBuilder
    private func conversationSheet(_ destination: ConversationRoute) -> some View {
        switch destination {
        case .workspace:
            WorkspaceSheet(bot: bot, client: app.workspace, model: app.model)
        case .model:
            BotModelSheet(bot: bot, model: model)
        case .skills:
            BotToolsSheet(bot: bot, kind: .skills, model: model)
        case .mcp:
            BotToolsSheet(bot: bot, kind: .mcp, model: model)
        case .notes:
            BotNotesSheet(botName: bot.displayName,
                          load: { try await model.notes(for: bot.id) },
                          save: { try await model.saveNotes($0, for: bot.id) })
        case .soul:
            SoulEditorSheet(botName: bot.displayName,
                            fields: { await model.soulFields(for: bot.id) })
        case .memory:
            BotMemorySheet(botName: bot.displayName,
                           access: BotMemoryAccess(
                               load: { try await model.memory(for: bot.id) },
                               read: { name in try await model.memoryDocument(named: name, for: bot.id) },
                               save: { name, text in
                                   try await model.saveMemoryDocument(text, named: name, for: bot.id)
                               }))
        case .routines:
            BotRoutinesSheet(
                botName: bot.displayName,
                load: { try await model.routines(for: bot.id) },
                setPaused: { jobID, paused in
                    try await model.setRoutinePaused(jobID, paused: paused, for: bot.id)
                },
                create: { draft in
                    try await model.createRoutine(draft, for: bot.id)
                },
                runNow: { id in try await model.runRoutineNow(id, for: bot.id) },
                delete: { id in try await model.deleteRoutine(id, for: bot.id) },
                deliveries: RoutineDelivery.options(
                    bots: model.bots.map { (profile: $0.id, name: $0.displayName) }))
        case .botSettings:
            BotSettingsDoor(bot: bot, model: model)
        case .approval:
            MobileApprovalSheet(model: model, request: model.pendingRequests.first)
        case .rename:
            VStack(alignment: .leading, spacing: 12) {
                Text("Name this conversation")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                ConversationRenameField(draft: $renameDraft) {
                    Task {
                        let name = renameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                        let target = renameIdentity ?? currentIdentity
                        guard target == currentIdentity else {
                            route = nil
                            return
                        }
                        let changed = await model.renameConversation(
                            name.isEmpty ? nil : name,
                            expecting: target.botID,
                            session: target.sessionID)
                        guard changed, target == currentIdentity else { return }
                        route = nil
                    }
                } onCancel: {
                    route = nil
                }
                Spacer(minLength: 0)
            }
            .padding(18)
            .presentationDetents([.height(190)])
            .background(Tokens.canvas)
            .interactiveDismissDisabled(renameDirty)
        case .archive:
            ArchivedConversationList(rows: model.archivedConversations,
                                     problem: model.archivedProblem) {
                Task { await model.loadArchivedConversations() }
            }
            .presentationDetents([.medium, .large])
        case .export:
            ChatExportSheet(botName: title, hostName: app.hostLabel, entries: model.visibleTranscript)
        case .edit:
            editAndResendSheet
        }
    }

    private var screenWithSheets: some View {
        baseScreen
        .sheet(item: $route) { destination in
            conversationSheet(destination)
                .duneSheetChrome()
        }
        .fullScreenCover(isPresented: $showComputer) {
            BotComputerPane(profile: bot.id,
                            displayName: bot.displayName,
                            client: app.computer,
                            resources: BotComputerResources(),
                            onClose: { showComputer = false })
            .duneSheetChrome()
        }
        // The choices live in the composer, anchored to the paperclip (`AttachmentMenu`); this
        // is only the system picker for the one the user chose.
        .sheet(item: $attachmentSource) { source in
            // A Group, so the chrome can be applied to the result of the switch: a modifier cannot be
            // chained onto a `switch` statement itself.
            Group {
                switch source {
            case .camera:
                AttachmentCamera(completion: { accept($0) },
                                 cancel: { attachmentSource = nil }).ignoresSafeArea()
            case .photos:
                AttachmentPhotos(completion: { accept($0) },
                                 cancel: { attachmentSource = nil }).ignoresSafeArea()
                case .files:
                    AttachmentFiles(completion: { accept($0) },
                                    cancel: { attachmentSource = nil })
                }
            }
            .duneSheetChrome()
        }
        .onChange(of: bot.id) { _, _ in
            // A routed sheet belongs to the bot it was opened for; switching bots must not leave
            // the old bot's editor or approval on screen over the new conversation.
            route = nil
            attachmentSource = nil
            showComputer = false
            renameIdentity = nil
            attachmentIdentity = nil
        }
        .onChange(of: app.hostOrigin) { _, _ in
            // Origin changes (including sign-out/re-pair) own the same cleanup: the label alone
            // never invalidates a route.
            route = nil
            attachmentSource = nil
            showComputer = false
            renameIdentity = nil
            attachmentIdentity = nil
        }
        .confirmationDialog("Replace your current draft?",
                            isPresented: $showReplaceDraftConfirm,
                            titleVisibility: .visible) {
            Button("Replace draft") {
                if let replacement = queuedReplacement {
                    queuedReplacement = nil
                    model.draft = replacement
                    composerFocused = true
                } else {
                    applyEditedText()
                }
            }
            .duneFocusQuiet()
            Button("Keep editing", role: .cancel) { queuedReplacement = nil }
            .duneFocusQuiet()
        } message: {
            Text("The new text will replace the unsent text in the composer. Your current draft is kept until you confirm.")
        }
        .confirmationDialog("Reset this conversation?",
                            isPresented: $showResetConfirm,
                            titleVisibility: .visible) {
            Button("Reset conversation", role: .destructive) {
                let target = resetIdentity
                resetIdentity = nil
                Task { await resetConversation(presenting: target) }
            }
            .duneFocusQuiet()
            Button("Keep it", role: .cancel) { resetIdentity = nil }
            .duneFocusQuiet()
        } message: {
            Text("This starts a new thread on the next message; the old conversation stays on the host.")
        }
        .alert("Couldn’t add attachment", isPresented: noticeBinding) {
            Button("OK", role: .cancel) { notice = nil }
            .duneFocusQuiet()
        } message: {
            Text(notice ?? "")
        }
    }

    // MARK: Header

    /// Edit an own message into the composer. The host protocol has no in-place message edit, so
    /// this is explicit rather than fake: the original transcript row is retained and the edited
    /// text is placed in the composer for the owner to send as a new turn.
    private var editAndResendSheet: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Edit and resend")
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
            Text("The original message stays in this conversation. Sending adds a new turn with your edited text.")
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            TextEditor(text: $editText)
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(Tokens.textPrimary)
                .scrollContentBackground(.hidden)
                .background(Tokens.surface, in: RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
                .frame(minHeight: 120)
                .accessibilityLabel("Edited message")
                .accessibilityIdentifier("conversation.editText")
            if !model.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Text("Your current unsent draft will be replaced when you continue.")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 10) {
                Button("Cancel") {
                    editIdentity = nil
                    route = nil
                }
                .buttonStyle(.bordered)
                .duneFocusQuiet()
                Spacer(minLength: 0)
                Button("Use in composer") {
                    guard !editText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
                    let pendingDraft = model.draft.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !pendingDraft.isEmpty && model.draft != editText {
                        showReplaceDraftConfirm = true
                    } else {
                        applyEditedText()
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(editText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .duneFocusQuiet()
            }
        }
        .padding(18)
        .presentationDetents([.height(340), .large])
        .background(Tokens.canvas)
    }

    private func applyEditedText() {
        let target = editIdentity ?? currentIdentity
        guard target == currentIdentity, target.botID == bot.id,
              target.sessionID == model.selectedSessionID, !model.isStreaming else {
            editIdentity = nil
            route = nil
            return
        }
        let text = editText
        editIdentity = nil
        route = nil
        model.draft = text
    }

    /// The header's second line, directly under the bot name: what is answering, over what
    /// wire, and how much of the window the thread has used. All three are facts the host
    /// reported — a missing fact is omitted, never guessed.

    // MARK: - Floating chrome

    /// The pill, over the transcript: the bot's face, its name, and the drawer's door.
    ///
    /// The desktop's arrangement, ported: the pill is one door to the drawer and the ⋯ beside it
    /// is the other — the menu the desktop keeps in its header. A chevron sits to the left
    /// because a phone needs a way back and the bar that carried one is gone.
    private var floatingTop: some View {
        VStack(spacing: 8) {
            HStack(spacing: 8) {
                Button {
                    Haptics.selection()
                    dismiss()
                } label: {
                    Image(systemName: "chevron.left")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                        .frame(width: 44, height: 44)
                        .duneGlass(Circle(), interactive: true)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Back to the bots")
                .duneFocusQuiet()

                Spacer(minLength: 0)

                pill

                Spacer(minLength: 0)

                // Find is a first-class chat action, not a hidden drawer row: one compact glyph
                // beside the drawer door opens the same in-chat search the Mac reaches with ⌘F.
                Button {
                    Haptics.selection()
                    showDrawer = false
                    isSearching = true
                    searchFocused = true
                } label: {
                    Image(systemName: "magnifyingglass")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                        .frame(width: 44, height: 44)
                        .duneGlass(Circle(), interactive: true)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Search this conversation")
                .accessibilityIdentifier("chatFindButton")
                .duneFocusQuiet()

                // The drawer's second door, matching the chevron's circle: ⋯ opens the same
                // chat actions sheet the pill does.
                Button {
                    Haptics.impact()
                    withAnimation(Motion.sandSnap()) { showDrawer.toggle() }
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                        .frame(width: 44, height: 44)
                        .duneGlass(Circle(), interactive: true)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Chat actions")
                .accessibilityIdentifier("chatMoreButton")
                .duneFocusQuiet()
            }

            if isSearching {
                searchBar
                searchEarlierControl
            }

            // Only the two facts that are asking to be acted on. The model, the context count and
            // the latency live in the drawer now: a strip of chips under a floating pill is a bar
            // with a pill on top of it, which is the thing this replaces.
            if unreadElsewhere > 0 || model.isCompressing {
                HStack(spacing: 6) {
                    if unreadElsewhere > 0 {
                        Button {
                            dismiss()
                        } label: {
                            StatusChip("\(unreadElsewhere) unread", tone: .success,
                                       showsDot: true, size: .small)
                        }
                        .buttonStyle(.plain)
                        .duneFocusQuiet()
                    }
                    if model.isCompressing {
                        StatusChip("compacting…", tone: .neutral, showsProgress: true, size: .small)
                            .accessibilityIdentifier("compactingChip")
                    }
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 4)
    }

    /// The pill itself: the whole capsule opens the verbs, which is what the ⋯ used to do.
    private var pill: some View {
        Button {
            Haptics.impact()
            withAnimation(Motion.sandSnap()) { showDrawer.toggle() }
        } label: {
            HStack(spacing: 7) {
                BotActivityHost(store: model.botActivityStore, botID: bot.id) { activity, _ in
                    BotAvatarView(identity: bot.id,
                                  color: app.botFaces[bot.id]?.raw,
                                  activity: activity,
                                  size: 32,
                                  animates: activity != .idle)
                }
                Text(title)
                    .font(TypeScale.font(Tokens.chatHeaderTitle, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .padding(.leading, 5)
            .padding(.trailing, 14)
            .frame(height: 52)
            .duneGlass(Capsule(), interactive: true)
            .shadow(color: .black.opacity(0.30), radius: 12, y: 4)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(title), chat actions")
        .accessibilityIdentifier("chatDrawerButton")
        .duneFocusQuiet()
    }

    /// The composer over the transcript, measured: the composer capsule carries its own material
    /// and the transcript's bottom inset clears its measured height plus the jump band.
    private var floatingComposer: some View {
        ChatComposerChrome(onHeightChange: { height in
            if abs(composerHeight - height) > 0.5 { composerHeight = height }
        }) {
            composerArea
        }
        // G01: non-interactive geometry marker for the whole composer container. The navigation
        // gesture recogniser reads its live frame in host coordinates at touch-down; it never
        // intercepts touches itself.
        .background(
            ComposerGestureRegion(focused: composerFocused)
                .allowsHitTesting(false)
        )
        .padding(.bottom, 2)
    }

    /// The status strip is gone: the pill carries the bot and its state, and the drawer carries
    /// the host's own facts. What is left of it is the two chips in `floatingTop`.
    ///
    /// The model and the context count used to be formatted here (`modelChipLabel`, `contextUsage`,
    /// `contextTint`) for chips under the pill. Those chips are gone, and the two facts now live in
    /// the composer itself, on the model pill — printed by `ComposerModelPill`/`SessionLine` for
    /// **both** apps, so there is one `540k/1M Tokens` rule rather than a phone copy and a desktop
    /// copy of it.

    /// How much conversation is on screen, the same count the desktop's subtitle carries.
    private var entryCountLabel: String? {
        let count = model.transcript.count
        guard count > 0 else { return nil }
        return count == 1 ? "1 entry" : "\(count) entries"
    }

    // MARK: Transcript

    /// The rows this conversation matches, in reading order, with the live turn last.
    ///
    /// Recomputed from the transcript on every keystroke by `ConversationSearch` — the same matcher
    /// the Mac's in-chat search uses — so the count beside the field can never lag the text in it,
    /// and a longer query can only narrow the answer. The old local copy tested each row with
    /// `localizedCaseInsensitiveContains` against the raw stored text: locale- and
    /// diacritic-sensitive, blind to a phrase split by a line break, and a separate implementation
    /// from the Mac's. `ConversationSearch` states the contract; its tests hold it.
    private var searchMatches: [String] {
        ConversationSearch.ids(matching: searchText,
                               in: model.visibleTranscript,
                               id: \.id,
                               text: \.text,
                               extra: model.visibleStreamingText.isEmpty
                                   ? nil
                                   : (id: Self.streamingSearchID, text: model.visibleStreamingText))
    }

    private var selectedSearchID: String? {
        let matches = searchMatches
        guard isSearching, matches.indices.contains(searchIndex) else { return nil }
        return matches[searchIndex]
    }

    /// When a search only saw the loaded stretch, offer the next older page right under the
    /// field instead of pretending the conversation has no match.
    @ViewBuilder
    private var searchEarlierControl: some View {
        if ConversationSearch.isActive(searchText), model.hasEarlierHistory {
            Button {
                Task { await model.loadEarlierHistory() }
            } label: {
                HStack(spacing: 6) {
                    if model.loadingEarlier {
                        ProgressView().controlSize(.mini)
                    } else {
                        Image(systemName: "clock.arrow.circlepath")
                    }
                    Text(searchMatches.isEmpty
                         ? "Search earlier messages"
                         : "Load earlier messages to search further")
                        .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    if model.historyTotal > 0 {
                        Text("\(model.visibleTranscript.count) of \(model.historyTotal)")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textTertiary)
                    }
                }
                .foregroundStyle(Tokens.accentText)
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .duneGlass(Capsule(), interactive: true)
            }
            .buttonStyle(.plain)
            .disabled(model.loadingEarlier)
            .duneFocusQuiet()
            .accessibilityIdentifier("searchEarlierMessages")
            .accessibilityLabel("Search earlier messages")
        }
    }

    private var searchBar: some View {
        // One pass over the transcript per render, not one per reference: the count, the two
        // buttons and the highlight all read the same answer.
        let found = searchMatches
        return searchBarContent(found)
        // The same glass the pill above it wears: the field used to be bare text on the
        // transcript, so it read as part of the conversation rather than as a control over it
        // (reported 2026-11-14). `interactive` because a finger lands in it.
        .padding(.horizontal, 10)
        .padding(.vertical, 2)
        .duneGlass(Capsule(), interactive: true)
        .contentShape(Capsule())
        .padding(.horizontal, 4)
        .onAppear { searchFocused = true }
    }

    @ViewBuilder
    private func searchBarContent(_ found: [String]) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            // At accessibility sizes the count and the three 44 pt actions wrap onto their own
            // row instead of squeezing the field to a sliver.
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    searchGlyph
                    searchField(minWidth: 120)
                }
                HStack(spacing: 4) {
                    searchStatus(found)
                    Spacer(minLength: 4)
                    searchActionButtons(found)
                }
            }
            .padding(.vertical, 4)
        } else {
            HStack(spacing: 10) {
                searchGlyph
                searchField(minWidth: 80)
                searchStatus(found)
                searchActionButtons(found)
            }
        }
    }

    private var searchGlyph: some View {
        Image(systemName: "magnifyingglass")
            .foregroundStyle(Tokens.textMuted)
    }

    private func searchField(minWidth: CGFloat) -> some View {
        // "Search this conversation", not "Search messages": the bot list's field is the one
        // that searches the host's conversations, and the two fields read as the same control
        // (reported 2026-11-15). This one is deliberately scoped to the chat on screen.
        TextField(ConversationSearch.prompt, text: $searchText)
            .focused($searchFocused)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .submitLabel(.search)
            .frame(minWidth: minWidth)
            .accessibilityIdentifier("conversationSearchField")
    }

    private func searchStatus(_ found: [String]) -> some View {
        let status = ConversationSearch.status(query: searchText,
                                               matched: found.count,
                                               index: searchIndex)
        return Text(status)
            .font(TypeScale.font(TypeScale.sm))
            .foregroundStyle(found.isEmpty && ConversationSearch.isActive(searchText)
                             ? Tokens.warning : Tokens.textSecondary)
            .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
            .fixedSize(horizontal: false, vertical: dynamicTypeSize.isAccessibilitySize)
            .layoutPriority(1)
            .accessibilityLabel(ConversationSearch.accessibleStatus(query: searchText,
                                                                     matched: found.count,
                                                                     index: searchIndex))
            .accessibilityValue(model.hasEarlierHistory ? "Searching loaded messages" : "All messages loaded")
            .accessibilityIdentifier("conversationSearchCount")
    }

    private func searchActionButtons(_ found: [String]) -> some View {
        HStack(spacing: 4) {
            if ConversationSearch.isActive(searchText) {
                Button {
                    searchText = ""
                    searchIndex = 0
                    searchFocused = true
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .frame(width: Geometry.touchTarget, height: Geometry.touchTarget)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel("Clear search")
                .accessibilityIdentifier("conversationSearchClear")
                .duneFocusQuiet()
                .duneQuietFocusRing(radius: Geometry.touchTarget / 2)
            }
            // Disabled on the count, not on a stored list: the answer is recomputed for the query
            // that is in the field right now, so the buttons cannot point at a previous one.
            Button { moveSearch(-1) } label: {
                Image(systemName: "chevron.up")
                    .frame(width: Geometry.touchTarget, height: Geometry.touchTarget)
                    .contentShape(Rectangle())
            }
                .disabled(found.isEmpty)
                .accessibilityLabel("Previous search result")
                .duneFocusQuiet()
                .duneQuietFocusRing(radius: Geometry.touchTarget / 2)
            Button { moveSearch(1) } label: {
                Image(systemName: "chevron.down")
                    .frame(width: Geometry.touchTarget, height: Geometry.touchTarget)
                    .contentShape(Rectangle())
            }
                .disabled(found.isEmpty)
                .accessibilityLabel("Next search result")
                .duneFocusQuiet()
                .duneQuietFocusRing(radius: Geometry.touchTarget / 2)
            Button("Done") {
                searchFocused = false
                isSearching = false
                searchText = ""
                searchIndex = 0
            }
            .frame(minWidth: Geometry.touchTarget, minHeight: Geometry.touchTarget)
            .duneFocusQuiet()
            .duneQuietFocusRing(radius: Geometry.touchTarget / 2)
        }
    }

    private func moveSearch(_ direction: Int) {
        // Wraps at both ends and is defined at every count, including none — the old
        // `(index + direction + count) % count` needed a guard and could still be handed an index
        // earned under a wider query.
        searchIndex = ConversationSearch.stepped(searchIndex,
                                                 count: searchMatches.count,
                                                 by: direction)
    }

    private func scrollToSearchResult() {
        searchScrollToken &+= 1
        let token = searchScrollToken
        let query = searchText
        let index = searchIndex
        guard let id = selectedSearchID else { return }
        // A match inside a folded tool run has no row of its own until the run (and, for a match
        // in a tool body, the member) is opened. Both share `ToolCardLayout` with the row model,
        // so the target rect and the expected committed height are exact.
        let grouped = rowCache.rows(model.visibleTranscript,
                                    generation: model.transcriptGeneration,
                                    appending: model.visibleLiveTurnEntries,
                                    running: runningToolIDs)
        var memberCenter: CGFloat?
        var targetRunID: String?
        var expectedRunHeight: CGFloat = 0
        for row in grouped {
            if case .toolRun(let run) = row, run.entries.contains(where: { $0.id == id }) {
                chatExpansions.expandedToolRuns.insert(run.id)
                // A match inside a tool's collapsed body must reveal that body as well as the run.
                chatExpansions.expandedTools.insert(id)
                targetRunID = run.id
                expectedRunHeight = ToolCardLayout.runHeight(run: run,
                                                             expanded: true,
                                                             expandedTools: chatExpansions.expandedTools,
                                                             rowWidth: transcriptWidth)
                memberCenter = ToolCardLayout.memberCenterOffset(run: run, entryID: id,
                                                                  expandedTools: chatExpansions.expandedTools,
                                                                  rowWidth: transcriptWidth)
                break
            }
        }
        guard let memberCenter, let targetRunID else {
            scrollController.scrollTo(id: id, anchor: .center, animated: true)
            return
        }
        // Already committed (the run and body were open): navigate now.
        if let height = scrollController.committedHeight(containing: targetRunID),
           abs(height - expectedRunHeight) <= 0.5 {
            scrollController.scrollTo(id: id, anchor: .center, animated: true,
                                      memberCenterFromTop: memberCenter)
            return
        }
        // Wait for the table to commit the expanded row's real height; re-check the query, match
        // and visit token before scrolling so a clear/new query or next/previous never leaves a
        // stale scroll in flight.
        Task { @MainActor in
            for _ in 0..<80 {
                guard !Task.isCancelled, token == searchScrollToken,
                      isSearching, searchText == query, searchIndex == index,
                      selectedSearchID == id else { return }
                if let height = scrollController.committedHeight(containing: targetRunID),
                   abs(height - expectedRunHeight) <= 0.5 { break }
                try? await Task.sleep(for: .milliseconds(8))
            }
            guard !Task.isCancelled, token == searchScrollToken,
                  isSearching, searchText == query, searchIndex == index,
                  selectedSearchID == id,
                  let height = scrollController.committedHeight(containing: targetRunID),
                  abs(height - expectedRunHeight) <= 0.5 else { return }
            scrollController.scrollTo(id: id, anchor: .center, animated: true,
                                      memberCenterFromTop: memberCenter)
        }
    }

    /// The transcript, hosted in the fresh fixed-height flipped table. Row heights are premeasured
    /// by `ChatRowModelBuilder` before UIKit asks; the table never self-sizes a cell.
    private var transcriptScroll: some View {
        Group {
            if isBlank, !isOpening {
                if model.isOffline || model.connection.isFailed {
                    offlineUnavailableState
                        .padding(.horizontal, Geometry.chatGutter)
                } else {
                    blankState
                        .padding(.horizontal, Geometry.chatGutter)
                }
            } else {
                ChatTranscriptHost(rows: chatTableRows,
                                   controller: scrollController,
                                   followsStream: $followsStream,
                                   atBottom: $atBottom,
                                   bottomInset: transcriptBottomInset,
                                   topInset: transcriptTopPadding,
                                   headerHeight: headerChromeHeight,
                                   backdropMode: backdropMode,
                                   onEdgeSwipe: {
                                       Haptics.impact()
                                       showDrawer = true
                                   },
                                   onTap: { point in
                                       // A tap on the transcript puts the keyboard away, unless
                                       // it landed on a drawn A2UI surface: a text field inside one
                                       // has to take focus.
                                       guard !surfaceFrames.contains(where: { $0.contains(point) }) else { return }
                                       dismissKeyboard()
                                   })
                .ignoresSafeArea(.container, edges: [.top, .bottom])
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(
                    GeometryReader { geo in
                        Color.clear
                            .onAppear { if geo.size.width > 10 { transcriptWidth = geo.size.width } }
                            .onChange(of: geo.size.width) { _, width in
                                if width > 10 { transcriptWidth = width }
                            }
                    }
                )
            }
        }
        .environment(\.quoteSelection, { text in model.quote(text) })
        .overlay(alignment: .bottom) {
            scrollToBottomControl
                .padding(.bottom, composerHeight + 2)
                .animation(Motion.sandEase(Motion.Duration.fade), value: isAtBottom)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)) { notification in
            keyboardFrameChanged(notification)
        }
        .onDisappear {
            keyboardScrollTask?.cancel()
            keyboardHeight = 0
            isDraggingTranscript = false
        }
        .onChange(of: openScrollSignal) {
            settleAtBottom()
        }
        .onChange(of: model.transcriptReloads) {
            if followsStream { settleAtBottom() }
        }
        .onChange(of: model.transcript.count) {
            if model.earlierLoads != lastSeenEarlierLoads {
                lastSeenEarlierLoads = model.earlierLoads
                // The fixed-height table captures the visible row before a prepend and restores it
                // after the batch update, so the reader stays on the same message.
                return
            }
            if model.transcript.last?.role == .user {
                scroll(animated: true)
            } else {
                follow(animated: true)
            }
        }
        .onChange(of: model.streamingText) { followStreaming() }
        .onChange(of: model.liveTools.count) { followStreaming() }
        .onChange(of: model.reasoningText) { followStreaming() }
        .onPreferenceChange(A2UISurfaceFrameKey.self) { frames in
            surfaceFrames = frames
        }
        .onChange(of: searchText) {
            searchIndex = 0
            scrollToSearchResult()
        }
        .onChange(of: searchIndex) {
            scrollToSearchResult()
        }
        .onChange(of: searchMatches) { _, found in
            guard isSearching else { return }
            searchIndex = ConversationSearch.clamped(searchIndex, count: found.count)
            scrollToSearchResult()
        }
    }

    /// Build the premeasured row list. `rowCache` still groups consecutive tool calls once per
    /// change; the new row model turns that chronological list into fixed-height display rows.
    private func chatRowModels(visibleTranscript: [TranscriptEntry],
                               liveText: String,
                               runningToolIDs: Set<String>,
                               liveToolPhrase: String?,
                               measurementEnvironment: ChatRowMeasurementEnvironment) -> [ChatRowModel] {
        let grouped = rowCache.rows(visibleTranscript,
                                    generation: model.transcriptGeneration,
                                    appending: model.visibleLiveTurnEntries,
                                    running: runningToolIDs)
        var reactions: [String: String] = [:]
        for row in grouped {
            switch row {
            case .entry(let entry):
                if let reaction = model.reaction(forRowID: entry.rowID, entryID: entry.id) {
                    reactions[entry.id] = reaction
                }
            case .toolRun(let run):
                for entry in run.entries {
                    if let reaction = model.reaction(forRowID: entry.rowID, entryID: entry.id) {
                        reactions[entry.id] = reaction
                    }
                }
            }
        }
        var config = ChatRowBuildConfiguration(
            rowWidth: transcriptWidth,
            botID: bot.id,
            selectedSessionID: model.selectedSessionID,
            cardsEnabled: CardsSettings.isEnabled,
            a2uiEnabled: A2UISurfaceSettings.isEnabled,
            reactions: reactions,
            cardStates: chatCardStates,
            runningToolIDs: runningToolIDs,
            isStreaming: model.isStreaming,
            transcriptGeneration: model.transcriptGeneration,
            selectedSearchID: selectedSearchID,
            readAloudEntryID: readAloudEntryID,
            streamingText: liveText,
            liveToolPhrase: liveToolPhrase,
            compactionNotice: model.compactionNotice,
            pendingRequestsVisible: !model.pendingRequests.isEmpty,
            pendingCount: model.pendingRequests.count,
            hasEarlierHistory: model.hasEarlierHistory,
            loadingEarlier: model.loadingEarlier,
            historyTotal: model.historyTotal,
            earlierAnchorID: model.earlierAnchor)
        config.collapsedReasoning = chatExpansions.collapsedReasoning
        config.expandedTools = chatExpansions.expandedTools
        config.expandedToolRuns = chatExpansions.expandedToolRuns
        config.collapsedCommentary = chatExpansions.collapsedCommentary
        config.expandedBodies = chatExpansions.expandedBodies
        config.measurementEnvironment = measurementEnvironment
        return ChatRowModelBuilder.build(transcriptRows: grouped, configuration: config,
                                         cache: historicalRowCache)
    }

    private var chatTableRows: [ChatTableRow] {
        // One snapshot and one index per table projection. Looking up each row by scanning
        // visibleTranscript inside map made this path quadratic on long conversations and
        // repeatedly re-entered the model's visibility projection. First duplicate wins,
        // matching the previous first(where:) semantics; live-only rows remain unreactable.
        let visibleTranscript = model.visibleTranscript
        let entriesByID = Dictionary(visibleTranscript.map { ($0.id, $0) },
                                     uniquingKeysWith: { first, _ in first })
        let measurementEnvironment = ChatRowMeasurementEnvironment.current(dynamicType: dynamicTypeSize)
        let liveText = model.visibleStreamingText
        let activeToolIDs = runningToolIDs
        let liveToolPhrase = model.currentLiveTool?.phrase
        let liveToolToken = model.currentLiveTool?.id
        let rows = chatRowModels(visibleTranscript: visibleTranscript, liveText: liveText,
                                 runningToolIDs: activeToolIDs, liveToolPhrase: liveToolPhrase,
                                 measurementEnvironment: measurementEnvironment)
        let measurementFingerprint = measurementEnvironment.hashValue
        return rows.map { row in
            let entryID: String? = {
                switch row.kind {
                case .message(let entry, _), .reasoning(let entry),
                     .tool(let entry), .system(let entry), .card(let entry, _, _):
                    return entry.id
                default:
                    return nil
                }
            }()
            let entry = entryID.flatMap { entriesByID[$0] }
            let reaction = entry.flatMap { model.reaction(forRowID: $0.rowID, entryID: $0.id) }
            let selected = entryID.map { selectedSearchID == $0 }
                ?? (row.id == Self.streamingSearchID && selectedSearchID == Self.streamingSearchID)
            let view = ChatRowView(
                row: row,
                rowWidth: transcriptWidth,
                botID: bot.id,
                botTint: botTint,
                expansions: chatExpansions,
                reaction: reaction,
                onReact: { emoji in
                    guard let entry else { return }
                    Task { await model.react(emoji, rowID: entry.rowID, entryID: entry.id) }
                },
                canReact: model.selectedSessionID != nil,
                turnRunning: model.isStreaming,
                streamingText: row.id == Self.streamingSearchID ? liveText : "",
                runningToolIDs: activeToolIDs,
                liveToolPhrase: row.id == Self.streamingSearchID ? liveToolPhrase : nil,
                liveToolToken: row.id == Self.streamingSearchID ? liveToolToken : nil,
                readAloudIsActive: entry.map { readAloudEntryID == $0.id } ?? false,
                onReadAloud: { text in
                    if let entry { readAloud(text, for: entry) }
                },
                onStopReadAloud: { stopReadingAloud() },
                onEditAndResend: { entry in
                    guard entry.rowID != nil, model.selectedSessionID != nil,
                          !model.isStreaming else { return }
                    editText = entry.text
                    editIdentity = currentIdentity
                    openRoute(.edit)
                },
                onExpandApproval: { route = .approval },
                onCardState: { rowID, state in
                    chatCardStates[rowID] = state
                })
                .environmentObject(app)
                .overlay {
                    if selected {
                        RoundedRectangle(cornerRadius: 8)
                            .strokeBorder(Tokens.accentText, lineWidth: 2)
                            .allowsHitTesting(false)
                    }
                }
            // A day/locale/font change can change height at the same row width. Include that
            // environment in the controller's key as well as the historical projection key.
            let layoutFingerprint = "\(row.layoutFingerprint)|\(measurementFingerprint)"
            return ChatTableRow(id: row.id,
                                fingerprint: "\(row.fingerprint)|\(layoutFingerprint)",
                                layoutFingerprint: layoutFingerprint,
                                height: row.height,
                                contentHeight: row.layout.contentHeight,
                                anchorIDs: row.anchorIDs,
                                view: AnyView(view))
        }
    }

    /// The empty chat.
    ///
    /// It used to be the first row of a lazy stack: a short block pinned under the pill with a
    /// screenful of nothing beneath it, which read as a screen that had failed to load rather than
    /// as an invitation (reported 2026-11-14 with a screenshot). It fills the viewport now and sits
    /// in the middle of it, clear of the floating composer.
    /// Offline and this conversation was never cached: say exactly that, with Retry now and a back
    /// path — never a login screen for a network failure, and never an empty first-turn page that
    /// invites a message which cannot be sent.
    private var offlineUnavailableState: some View {
        VStack(spacing: 12) {
            Spacer(minLength: 0)
            Image(systemName: "wifi.slash")
                .font(.system(size: 28, weight: .regular))
                .foregroundStyle(Tokens.textTertiary)
            Text("This conversation isn't available offline")
                .font(TypeScale.font(TypeScale.xl, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .multilineTextAlignment(.center)
            Text("It wasn't cached on this device. Reconnect to load it from \(app.hostLabel).")
                .font(TypeScale.font(TypeScale.lg))
                .foregroundStyle(Tokens.textMuted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            DuneButton("Retry now",
                       systemImage: "arrow.clockwise",
                       kind: .primary,
                       corners: .capsule) {
                Task { await app.reconnect() }
            }
            .padding(.top, 2)
            .accessibilityIdentifier("conversation.retryNow")
            DuneButton("Back to bots",
                       systemImage: "chevron.left",
                       kind: .secondary,
                       corners: .capsule) {
                dismiss()
            }
            .accessibilityIdentifier("conversation.backToBots")
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 32)
        .accessibilityIdentifier("conversation.offlineUnavailable")
    }

    private var blankState: some View {
        VStack(spacing: 14) {
            Spacer(minLength: 0)

            BotActivityHost(store: model.botActivityStore, botID: bot.id) { activity, _ in
                BotAvatarView(identity: bot.id,
                              color: app.botFaces[bot.id]?.raw,
                              activity: activity,
                              size: 72)
            }

            Text(title)
                .font(TypeScale.font(TypeScale.sessionTitle, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .multilineTextAlignment(.center)

            Text(subtitle)
                .font(TypeScale.font(TypeScale.lg))
                .foregroundStyle(Tokens.textMuted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)

            ChatStarterList(starters: starters) { starter in
                model.draft = starter.draft
                composerFocused = true
            }
            .padding(.top, 8)
            .frame(maxWidth: 460)

            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
        // The free height, not the scroll view's: the pill's strip and the floating composer are
        // both inside this scroll view, so centring against the whole viewport lands the block low.
        .containerRelativeFrame(.vertical) { height, _ in
            max(0, height - 74 - composerHeight)
        }
        .padding(.horizontal, 32)
    }

    /// Three first-turn suggestions for this bot, matched from its name and description.
    private var starters: [ChatStarter] {
        ChatStarter.suggestions(bot: title, about: bot.description)
    }

    /// What the empty chat says. The bot's own description when the host has one — it is the only
    /// sentence on this screen that can tell you what this bot is *for* — and otherwise the one
    /// thing a chat with nobody in it needs to say.
    private var subtitle: String {
        if let description = bot.description?.trimmingCharacters(in: .whitespacesAndNewlines),
           !description.isEmpty {
            return description
        }
        return "Ask anything."
    }

    private var isBlank: Bool {
        model.visibleTranscript.isEmpty
            && !model.isStreaming
            && model.pendingRequests.isEmpty
            && !(model.showToolCalls && !model.liveTools.isEmpty)
            && model.reasoningText.isEmpty
    }

    /// What the pane says while a conversation is being resumed.
    ///
    /// A spinner alone is a frozen screen with an animation on it. The host assembles the whole
    /// transcript for a resume (measured 6.2 s and 7.5 MiB for a 6,778-row chat on an idle host,
    /// and its own retries used to queue behind each other), so the wait is counted out loud and
    /// named for what it is: the history arriving, not the app hanging. After `openDeadline` the
    /// Retry sits above it and the count keeps going under it — the resume is still running.
    private var openingState: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            let waited = model.openStartedAt.map { max(0, context.date.timeIntervalSince($0)) } ?? 0
            VStack(spacing: 8) {
                HStack(spacing: 10) {
                    SpinningRing(color: Tokens.textMuted, size: 12, lineWidth: 1.5)
                    Text("Opening \(title)…")
                        .font(TypeScale.font(TypeScale.lg))
                        .foregroundStyle(Tokens.textMuted)
                }
                if waited >= AppModel.slowOpenNotice {
                    Text("the host is sending this chat's history — \(Int(waited))s")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                    Text("every message is kept; a long chat just takes the host longer to assemble")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textMuted)
                        .multilineTextAlignment(.center)
                }
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 40)
            .padding(.horizontal, 24)
        }
        .accessibilityIdentifier("openingState")
    }

    /// Live tool calls for the turn in flight.
    ///
    /// `input`/`output` are copied out as `String?` first: the card takes optional text, and
    /// the model is free to hand back either shape. The output is only passed when the user
    /// The calls of the turn that has not finished, so a card inside a run can say it is still going.
    private var runningToolIDs: Set<String> {
        model.runningLiveToolIDs
    }

    // MARK: Header controls

    // MARK: Pending requests

    private var pendingSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let request = model.pendingRequests.first {
                MobilePendingRequestCard(model: model,
                                         request: request,
                                         onExpand: { route = .approval })
            }

            if model.pendingRequests.count > 1 {
                Text("\(model.pendingRequests.count - 1) more waiting behind this one")
                    .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                    .foregroundStyle(Tokens.warning)
                    .padding(.leading, 2)
            }
        }
    }

    // MARK: Composer

    /// A pending request docked over the composer: folded to one line, or open with the same
    /// controls as its transcript card. Extra waiting requests are counted, so a stack stays one
    /// bar wide.
    private func promptDock(_ request: ServerRequest) -> some View {
        let presentation = PendingRequestPresentation(request)
        let waiting = model.pendingRequests.count
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Image(systemName: presentation.isApproval ? "checkmark.shield" : "questionmark.bubble")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Tokens.accentText)
                VStack(alignment: .leading, spacing: 1) {
                    Text(presentation.isApproval ? "Approval waiting" : "Question waiting")
                        .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                    if promptDockMinimized || waiting > 1 {
                        Text(presentation.headline)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textSecondary)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 6)
                if waiting > 1 {
                    Text("+\(waiting - 1)")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.warning)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(Tokens.warning.opacity(0.14), in: Capsule())
                        .accessibilityLabel("\(waiting - 1) more waiting")
                }
                Button {
                    withAnimation(.easeInOut(duration: 0.18)) { promptDockMinimized.toggle() }
                } label: {
                    Image(systemName: promptDockMinimized ? "chevron.up" : "chevron.down")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Tokens.textSecondary)
                        .frame(width: 28, height: 28)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel(promptDockMinimized ? "Expand waiting request" : "Minimise waiting request")
            }
            if !promptDockMinimized {
                MobilePendingRequestCard(model: model, request: request)
                    .frame(maxHeight: 300, alignment: .top)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Tokens.surface.opacity(0.96))
        .overlay(alignment: .top) {
            Rectangle().fill(Tokens.border.opacity(0.6)).frame(height: 0.5)
        }
        .accessibilityIdentifier("pendingPromptDock")
    }

    private var composerArea: some View {
        composerAreaContent
            .onChange(of: model.replyTarget?.id) { _, target in
                if target != nil { composerFocused = true }
            }
    }

    /// The reply strip inside the composer card: a lifted rounded well with a blue accent bar,
    /// a bold blue "Replying to …" label, one muted line of the quoted message and a bare ×.
    private func replyBanner(for reply: AppModel.ReplyTarget) -> some View {
        HStack(alignment: .center, spacing: 10) {
            Capsule()
                .fill(Tokens.accent)
                .frame(width: 3, height: 34)
            VStack(alignment: .leading, spacing: 2) {
                Text("Replying to \(reply.author)")
                    .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                    .foregroundStyle(Tokens.accentText)
                    .lineLimit(1)
                Text(reply.snippet.replacingOccurrences(of: "\n", with: " "))
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Button {
                Haptics.selection()
                model.clearReply()
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(Tokens.textMuted)
                    .frame(width: 30, height: 30)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Cancel reply")
            .accessibilityIdentifier("composerReplyCancel")
            .duneFocusQuiet()
        }
        .padding(.leading, 11)
        .padding(.trailing, 7)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: 18, style: .continuous)
                .fill(Tokens.surfaceRaised.opacity(0.92))
        )
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("composerReplyBanner")
    }

    private var composerAreaContent: some View {
        VStack(spacing: 0) {
            // The conversation's own line, above everything else in the composer: what the loop is
            // doing, what it just heard, and the way out. It is the only place the phone says the
            // microphone is open before the user has typed anything.
            if voiceLoop.state.ownsMicrophone || voiceLoop.state == .failed {
                VoiceLoopStatusBar(loop: voiceLoop)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 6)
                    .frame(maxWidth: .infinity)
            }

            // The open did not finish inside its deadline, or the host refused it. This is *the*
            // difference between "stuck for 20 seconds" and "this screen is waiting, and here is
            // the tap that asks again" — the cached rows are still behind it.
            if let failure = model.queueActionFailure {
                queueActionFailureBar(failure)
            } else if let failure = model.openFailure, failure.botID == bot.id {
                openFailureBar(failure)
            } else if let error = model.lastSendError {
                sendErrorBar(error)
            }

            if !model.queuedEntries.isEmpty {
                QueuedStrip(entries: model.queuedEntries,
                            onEdit: { entry in Task { await model.editQueuedMessage(entry) } },
                            onSendNow: { entry in Task { await model.sendQueuedNow(entry) } },
                            onDelete: { entry in Task { await model.cancelQueued(entry) } },
                            busy: model.queueOperationInFlight != nil || !model.canPerformRemoteActions,
                            cached: !model.canPerformRemoteActions)
            }

            // Waiting approvals and questions live here, docked above the composer, instead of
            // covering the chat with a sheet or hiding at the end of the transcript.
            if let request = model.pendingRequests.first {
                promptDock(request)
            }

            // A message sent into a turn that is still running is a **correction**, and on a driver
            // that takes one it goes in without a choice being drawn — `send()` calls the steer route
            // itself. This bar is only the fallback: the driver's table says it cannot take a
            // mid-turn correction (or answered `501` anyway), so the words are held here and the
            // owner gets the one control that always works — cancel the turn and send — beside
            // **Send after**, which puts them back untouched.
            if let offer = model.steerOffer {
                VStack(alignment: .leading, spacing: 6) {
                    Text("This bot's driver cannot take a mid-turn correction — cancel the turn and send?")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.accentText)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        Button("Cancel and send") {
                            Haptics.selection()
                            Task { await model.confirmCancelAndSend() }
                        }
                        .buttonStyle(.plain)
                        .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .duneFocusQuiet()
                        Button("Send after") {
                            Haptics.selection()
                            model.declineSteer()
                        }
                        .buttonStyle(.plain)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                        .duneFocusQuiet()
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("steerOffer")
                .id(offer.id)
            }

            if !model.pendingAttachments.isEmpty {
                pendingAttachmentsBar
            }

            // Nothing sits above the field, and no hairline either: the composer floats, and a
            // full-width rule under a floating capsule re-draws the bar it was meant to replace.

            // What the host did with a message sent while the turn was running.
            if let notice = model.deliveryNotice {
                Text(notice)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.accentText)
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.top, 4)
                    .transition(.opacity)
            }

            // The agent's own task list, pinned above the field: the running turn's checklist never
            // scrolls away with the transcript. Drawn only when the session actually has a board.
            if let board = model.taskBoard {
                TaskChecklistView(board: board)
                    .padding(.horizontal, Geometry.chatGutter)
                    .padding(.top, 4)
            }

            // The model and how full its context is: inside the composer, in the row the paperclip
            // and the send arrow live in, as one pill that opens this bot's model picker. Same
            // view, same formatter as the desktop's pill — and a narrow phone drops the count and
            // keeps the model name and the chevron.
            ComposerDraftHost(store: model.composerDraft) { text in
                Composer(text: text,
                     // Floating, like the desktop's: the field is a capsule over the transcript,
                     // not a bordered box standing on the floor of a bar.
                     floats: true,
                     placeholder: "Message \(title)",
                     isSending: model.isBusy,
                     isDisabled: sessionID == nil,
                     hasAttachments: !model.pendingAttachments.isEmpty,
                     // One audio control: tap opens the hands-free conversation, hold dictates.
                     // Its glyph and tint follow whichever of the two owns the microphone, so the
                     // single element always says which promise is live.
                     voice: ComposerVoiceButton(systemImage: voiceControlGlyph,
                                                tint: voiceControlTint,
                                                label: voiceControlLabel,
                                                isEnabled: sessionID != nil && !voice.isBusy,
                                                onTap: { voiceControlTap() },
                                                onHold: { voiceControlHold() }),
                     // Dictation's own state, in words: the glyph says the mode, this says what it
                     // is doing and how to stop it. The same sentence the desktop uses.
                     hint: dictationHint,
                     // The same pill the desktop draws, for this bot: tapping it opens the sheet
                     // the drawer's Model row opens (`BotModelSheet`), which writes through
                     // `configureModel` and refreshes `modelLabel` for the open bot.
                     sessionRow: ComposerSessionRow(provider: model.modelProvider,
                                                    model: model.modelLabel,
                                                    used: model.contextUsed,
                                                    limit: model.contextMax,
                                                    session: model.sessionTokens,
                                                    turn: model.turnTokens,
                                                    isEnabled: sessionID != nil,
                                                    onOpen: { route = .model }),
                     onSend: { Task { await model.send() } },
                     onAttach: {
                         withAnimation(.spring(response: 0.26, dampingFraction: 0.86)) {
                             showAttachmentMenu.toggle()
                         }
                     },
                     onInterrupt: { Task { await model.interrupt() } },
                     onCommand: runCommand,
                     // Exactly what `runCommand` answers, and nothing more: `/status`, `/memory`,
                     // and this screen's `/model` and `/reasoning` are not native here, so they
                     // fall through and are sent to the host rather than dead-looping in the field.
                     // The same gate as the Mac: a verb the host cannot serve is not in the
                     // menu (`HostRoute` decides, `HostCommandGate` filters).
                     nativeActions: HostCommandGate.allowed([.help, .newSession, .resetConversation,
                                                             .compact],
                                                            presentation: model.presentation),
                     // The caret belongs to this screen, so the tap that arrives before the
                     // conversation has opened can be honoured the moment it has.
                     focus: $composerFocused,
                     replyHeader: model.replyTarget.map { AnyView(replyBanner(for: $0)) })
            }
                // The same gutter the bubbles stop at: a composer 4 pt wider on each side is what
                // made a chat look tilted against its own text.
                .padding(.horizontal, Geometry.chatGutter)
                .padding(.top, 8)
                .padding(.bottom, 8)
                // While the conversation is opening the field is disabled, so nothing becomes first
                // responder and the tap reaches no one. Catch it here — off the field's own hit test,
                // which is what the composer's background shape exists for too — and honour it below.
                .overlay {
                    if sessionID == nil {
                        Color.clear
                            .contentShape(Rectangle())
                            .onTapGesture { composerTapWhileOpening = true }
                    }
                }
                // Anchored to the paperclip, above it: the card is an overlay, not a
                // presentation, so nothing here can be dismissed out from under it.
                .overlay(alignment: .topLeading) {
                    if showAttachmentMenu {
                        AttachmentMenu(onPick: pick)
                            .padding(.leading, 4)
                            .offset(y: -(AttachmentMenu.height + 10))
                            .transition(.scale(scale: 0.9, anchor: .bottomLeading)
                                .combined(with: .opacity))
                    }
                }
                .sheet(isPresented: $showingCommandHelp) {
                    DuneCommandsHelpSheet { command in
                        runCommand(command)
                    }
                    .duneSheetChrome()
                }
        }
        // No canvas band behind the composer. It was opaque, so the glass had a black wall to
        // sample and every material — OS or built — could only ever arrive as flat charcoal.
    }

    /// A slash command picked from the composer. The composer has already filled the field with
    /// `/name `; native actions clear it after acting, and everything else stays there for the user to
    /// finish and send. A command that needs a panel this screen does not own is a host command here.
    private func runCommand(_ command: DuneCommand) {
        switch command.action {
        case .help:
            model.draft = ""
            showingCommandHelp = true
        case .newSession:
            model.draft = ""
            Task { await model.newSession() }
        case .resetConversation:
            model.draft = ""
            Task { await model.resetConversation() }
        case .compact:
            model.draft = ""
            Task { await model.compressNow() }
        case .model, .reasoning, .memory, .status, .insertOnly:
            // The phone has no model/settings sheet route to drive from here; the host's own
            // `/model`, `/reasoning` and `/status` answers arrive in this same conversation.
            break
        }
    }

    /// Picked attachments wait here until the user sends, so cancelling the composer uploads nothing.
    private var pendingAttachmentsBar: some View {
        ScrollView(.horizontal, showsIndicators: true) {
            HStack(spacing: 8) {
                ForEach(model.pendingAttachments) { attachment in
                    HStack(spacing: 2) {
                        if attachment.isImage {
                            AttachmentThumbnail(data: attachment.data, size: 26)
                        } else {
                            // The type's own symbol: a spreadsheet is not a PDF in the strip you
                            // check before sending.
                            Image(systemName: AttachmentKind(name: attachment.name).symbolName)
                                .font(.system(size: 11))
                        }
                        Text(attachment.name)
                            .font(TypeScale.font(TypeScale.sm))
                            .lineLimit(1)
                        Button {
                            model.removePendingAttachment(attachment.id)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 11, weight: .semibold))
                                .frame(width: Geometry.touchTarget, height: Geometry.touchTarget)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Remove \(attachment.name)")
                        .duneFocusQuiet()
                        .duneQuietFocusRing(radius: Geometry.touchTarget / 2)
                    }
                    .foregroundStyle(Tokens.textSecondary)
                    .padding(.leading, 10)
                    .padding(.trailing, 0)
                    .background(Tokens.surface, in: Capsule())
                    .accessibilityElement(children: .contain)
                }
            }
            .padding(.horizontal, 12)
            .padding(.top, 4)
        }
        .accessibilityLabel("Pending attachments")
    }

    /// Put an edited queued message (or an explicit copy) into the composer. A non-empty current
    /// draft is never replaced silently: the person confirms in the shared dialog.
    private func adoptQueuedText(_ text: String) {
        let existing = model.draft.trimmingCharacters(in: .whitespacesAndNewlines)
        if existing.isEmpty || model.draft == text {
            model.draft = text
            composerFocused = true
        } else {
            queuedReplacement = text
            showReplaceDraftConfirm = true
        }
    }

    /// Queue operations have their own error slot: the generic Retry below sends the composer
    /// draft and is never wired to a queue operation.
    private func queueActionFailureBar(_ failure: AppModel.QueueActionFailure) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: 10))
                    .foregroundStyle(Tokens.danger)
                VStack(alignment: .leading, spacing: 2) {
                    Text(failure.message)
                        .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                        .foregroundStyle(Tokens.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if let detail = failure.detail, !detail.isEmpty {
                        Text(detail)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 8)
                TextButton("Dismiss", tone: Tokens.textMuted) {
                    model.clearQueueActionFailure()
                }
            }
            HStack(spacing: 14) {
                if let copy = failure.copyText, !copy.isEmpty {
                    TextButton("Copy as new message", tone: Tokens.accentText) {
                        adoptQueuedText(copy)
                    }
                    .accessibilityIdentifier("queueFailure.copyAsNew")
                }
                if failure.canRefresh {
                    TextButton("Refresh queue", tone: Tokens.accentText) {
                        Task { await model.refreshQueueAction() }
                    }
                    .accessibilityIdentifier("queueFailure.refresh")
                }
                if let label = failure.retryLabel {
                    TextButton(label, tone: Tokens.accentText) {
                        Task { await model.retryQueueAction() }
                    }
                    .disabled(model.queueOperationInFlight != nil)
                    .accessibilityIdentifier("queueFailure.retry")
                }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.dangerSoft)
        .accessibilityIdentifier("queueActionFailureBar")
    }

    private func sendErrorBar(_ error: String) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 10))
                .foregroundStyle(Tokens.danger)

            Text(error)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 4 : 2)
                .fixedSize(horizontal: false, vertical: true)

            Spacer(minLength: 8)

            TextButton("Retry", tone: Tokens.accentText) {
                Task { await model.send() }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.dangerSoft)
    }

    /// The open ran out of time, or the host refused it — said in words, with the one tap that asks again.
    ///
    /// A screen that is waiting says so; a screen that gave up has to offer the way back. Without
    /// this the only cure was to leave the chat and come in again (the reported "I have to force
    /// close the app and open it again").
    private func openFailureBar(_ failure: AppModel.OpenFailure) -> some View {
        HStack(spacing: 8) {
            Image(systemName: failure.timedOut ? "clock.arrow.circlepath" : "exclamationmark.triangle.fill")
                .font(.system(size: 10))
                .foregroundStyle(Tokens.danger)

            Text(failure.message)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 4 : 2)
                .fixedSize(horizontal: false, vertical: true)

            Spacer(minLength: 8)

            TextButton("Retry", tone: Tokens.accentText) {
                Task { await retryOpen() }
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.dangerSoft)
        .accessibilityIdentifier("openFailureBar")
    }

    // MARK: Endless session

    /// One thread per bot: resume the stored session, or let the model create and store a
    /// new one, then attach to it. The id comes from the model, never from a session list —
    /// and the model does the attaching (bot switch, resume, transcript) in one place, so
    /// there is no second resume here.
    private func openConversation() async {
        // Do NOT paint the cache here. The paint belongs to `beginOpen`, which runs *synchronously*
        // on the tap — capture the bot being left, clear, select, restore — so the first frame of
        // this screen is already the right transcript, and a restore done here would either be a
        // frame late or (done before the switch) file the incoming bot's rows under the outgoing
        // bot's cache, which is how opening another bot and coming back showed the other bot's chat
        // (reported 2026-11-17).
        //
        // `openNow` is also the one-open gate: a second tap on the same row has already been
        // answered "no" by `beginOpen`, a tap on another row has cancelled this open, and the host
        // gets `openDeadline` seconds before the pane offers a Retry instead of a frozen screen.
        isOpening = true

        // [B2 navigation] This screen *is* the navigation: the row that pushed it selected this bot,
        // and `.task(id: bot.id)` opens the conversation the person just asked for. `select: true` is
        // correct here and nowhere else in this file.
        if let sid = await model.openNow(bot.id) {
            sessionID = sid
        } else {
            sessionID = nil
        }

        // Requests that were already open when this session was resumed belong in the
        // transcript, not in a sheet the user never asked for; only *arrivals* pop one.
        lastSeenRequestCount = model.pendingRequests.count
        hasLoaded = true
        isOpening = false
        openScrollSignal += 1
    }

    /// Ask the host again after the open's deadline or a refusal. The cached rows never left.
    private func retryOpen() async {
        isOpening = true
        if let sid = await model.retryOpen(bot.id) {
            sessionID = sid
        }
        lastSeenRequestCount = model.pendingRequests.count
        hasLoaded = true
        isOpening = false
        openScrollSignal += 1
    }

    private func closeDrawer() {
        showDrawer = false
    }

    /// The table owns the scroll position; one call pins it to the newest end.
    private func settleAtBottom() {
        jumpToBottom(animated: false)
    }

    /// Pin the fixed-height table to the newest end in one pass. There are no late cell heights to
    /// re-settle: every row's height was precomputed before the table saw it.
    private func jumpToBottom(animated: Bool = true) {
        followsStream = true
        scrollController.scrollToBottom(animated: animated)
    }

    /// Forget this bot's stored session and open a fresh one. The old session is left on
    /// the host — resetting is a phone-side decision about what to continue from.
    private func resetConversation(presenting presented: RouteIdentity? = nil) async {
        Haptics.impact()
        // Ownership is the canonical origin + bot (+ the session the dialog was opened on). A
        // host success may legitimately change the session id, so that transition is allowed
        // only within the same owner; a host/bot switch before or after dispatch cancels.
        let target = presented ?? currentIdentity
        let owner = currentIdentity
        guard target.origin == owner.origin, owner.origin == app.hostOrigin,
              target.botID == bot.id, owner.botID == bot.id, model.selectedBotID == bot.id else { return }
        // A bot the host serves resets *on the host* (`POST /v1/bots/{bot}/conversation/reset`):
        // the model makes the call, re-reads the conversation and refreshes the roster, so this
        // screen only follows the id it lands on. No local bookkeeping — the host's transcript
        // route is what says the pane is empty, and it is the same read a turn ending uses.
        if case .host = model.path(for: .sessionCreate, bot: bot.id) {
            await model.resetConversation()
            let now = currentIdentity
            guard now.origin == target.origin, now.botID == bot.id,
                  model.selectedBotID == bot.id else { return }
            sessionID = model.selectedSessionID
            lastSeenRequestCount = model.pendingRequests.count
            isOpening = false
            return
        }
        guard target.sessionID == owner.sessionID, target.botID == bot.id else { return }
        // Clears this bot's stored id and the thread on screen; the next open creates and
        // stores a new session, so the composer is disabled until that lands.
        model.resetEndlessSession(for: bot.id)
        sessionID = nil
        isOpening = true

        // [B2 navigation] "Reset chat" is a button on this bot's own conversation: re-opening it is
        // the point of the tap, and the bot on screen does not change.
        if let sid = await model.endlessSession(for: bot.id, select: true) {
            sessionID = sid
        }

        lastSeenRequestCount = model.pendingRequests.count
        isOpening = false
    }

    // MARK: Helpers

    private var noticeBinding: Binding<Bool> {
        Binding(get: { notice != nil },
                set: { presented in
                    if !presented { notice = nil }
                })
    }

    /// What dictation's own controller is doing, in the composer's glyph language — the composer
    /// cannot know whether it is idle, requesting permission, recording or transcribing.
    private var dictationGlyph: String {
        switch voice.state {
        case .recording: return "stop.circle.fill"
        case .transcribing: return "ellipsis"
        // Idle, and the permission prompt: the resting shape, dim.
        default: return VoiceLoopState.off.glyph
        }
    }

    /// The one audio control's glyph.
    ///
    /// The loop's waveform at rest, because a tap opens the conversation. While dictation does
    /// anything at all the same element wears dictation's glyph — that is how one control states
    /// which of its two promises is live without a second control to compare it against.
    private var voiceControlGlyph: String {
        if voiceLoop.state.ownsMicrophone { return voiceLoop.state.glyph }
        if voice.state != .idle { return dictationGlyph }
        return VoiceLoopState.off.glyph
    }

    /// The dictation's own line under the card: what it is doing, and how to end it. The same
    /// sentence the Mac's composer uses, so one description of the recorder exists on both shells.
    private var dictationHint: String? {
        switch voice.state {
        case .recording: return "recording · tap the square to transcribe"
        case .requestingPermission: return "waiting for microphone permission…"
        case .transcribing: return "transcribing…"
        default: return nil
        }
    }

    /// The loop's accent while it owns the microphone, the recorder's red while it records.
    private var voiceControlTint: Color? {
        if voiceLoop.state.ownsMicrophone { return Tokens.accent }
        if voice.state == .recording { return Tokens.danger }
        return nil
    }

    /// One element, two actions. Idle, it names both — that is the whole of the discoverability
    /// story for anyone who cannot see the hint line.
    private var voiceControlLabel: String {
        if voiceLoop.isActive { return "Voice conversation on; tap to end it, hold to dictate" }
        switch voice.state {
        case .recording: return "Recording a dictation; tap to stop and transcribe"
        case .requestingPermission: return "Waiting for microphone permission"
        case .transcribing: return "Transcribing the dictation"
        default: return "Voice conversation; hold to dictate"
        }
    }

    // MARK: Voice

    /// The reply the speaker toggle would repeat: the newest assistant row on screen.
    private var lastAssistantReply: TranscriptEntry? {
        model.transcript.last { $0.role == .assistant && !$0.text.isEmpty }
    }

    /// The conversation's moves, all through the screen's own transport and model: no second
    /// network stack, no second credential, nothing the composer's buttons do not already do.
    private func wireVoiceLoop() {
        // Where the loop's own account of a start goes. Installed here rather than at launch
        // because this screen is the only owner of a loop; `voice` is the category to filter by
        // when a hands-free conversation "does nothing" and the reason has to be read out of a
        // log rather than guessed from a screenshot.
        VoiceLog.shared.setSink { message in
            ClientLog.note(message, level: .info, category: "voice")
        }
        let transport = app.makeVoiceTransport()
        voiceLoop.wiring = VoiceLoopWiring(
            transcribe: { audio, mimeType in
                try await transport.transcribe(audio, mimeType)
            },
            synthesize: { text in
                try await transport.synthesize(text)
            },
            sendTurn: { text in
                // Captured before the send: the completion this turn produces will name this
                // session, and the loop speaks only a completion that matches it.
                let session = model.selectedSessionID
                // Appended, never replacing: anything typed while the microphone was open belongs
                // to the same message.
                let existing = model.draft.trimmingCharacters(in: .whitespacesAndNewlines)
                model.draft = existing.isEmpty ? text : existing + " " + text
                Task { await model.send() }
                return session
            },
            interruptTurn: {
                Task { await model.interrupt() }
            },
            canRun: { model.selectedSessionID != nil }
        )
    }

    /// A tap on the one audio control: the hands-free conversation, and only it.
    ///
    /// It ends the conversation it started, stops a dictation the other gesture started (the words
    /// go to the field, as a dictation always does), and otherwise opens the loop. A tap can never
    /// leave two captures running.
    private func voiceControlTap() {
        if voice.state == .recording {
            voice.stopAndTranscribe(onTranscript: insertTranscript)
            return
        }
        toggleVoiceMode()
    }

    /// A hold on the same control: dictation.
    ///
    /// One recording, transcribed into the draft, nothing sent. The conversation is closed first —
    /// one microphone, one listener — and a hold while a dictation is already running is not a
    /// second start; the tap is what ends it.
    private func voiceControlHold() {
        // The control is already dim without a session; the guard is the same fact stated once
        // more where the gesture lands, so a hold can never open a capture with nowhere to send it.
        guard sessionID != nil else { return }
        if voiceLoop.isActive { voiceLoop.stop() }
        guard voice.state == .idle else { return }
        // Refresh first: the pairing may have changed since this screen appeared.
        voice.transport = app.makeVoiceTransport()
        voice.startRecording()
    }

    /// One tap starts the conversation; the same tap (or a spoken "stop") ends it.
    ///
    /// A tap that cannot start it says why — a control that returns into silence is
    /// indistinguishable from a dead button, which is exactly the report "hands-free voice does
    /// nothing on my phone" that produced this file's comments.
    private func toggleVoiceMode() {
        if voiceLoop.isActive {
            voiceLoop.stop()
            return
        }
        guard sessionID != nil else {
            voiceLoop.reportUnavailable("The conversation is still opening. Try hands-free voice again in a moment.")
            return
        }
        // Close dictation first: one microphone, one listener.
        if voice.state != .idle { voice.cancel() }
        voiceLoop.start()
    }

    /// A Shortcut's "Talk to this bot", from the moment the screen opens.
    ///
    /// The ask stays in `voiceStartRequested` until it can actually run, and the wait is bounded by
    /// the screen's own events: the open's task, the `scenePhase` change that delivers the
    /// foreground, and a fresh ask on a chat that is already open. Claiming the inbox entry only at
    /// the start is what lets a failing condition retry instead of dropping the phrase.
    private func startVoiceFromShortcut() async {
        guard shortcuts.talkBotID == bot.id else { return }
        voiceStartRequested = true
        await startRequestedVoiceIfPossible()
    }

    /// The armed talk ask, started the moment both facts it needs are true.
    ///
    /// Siri hands the foreground over a beat after the screen appears and tears its audio session
    /// down a beat after that; opening the capture inside that window comes back silent. So this
    /// waits for `.active`, then one settled moment. Called from the open's task, from the
    /// `scenePhase` change that may deliver the foreground, and from a fresh ask on this screen.
    private func startRequestedVoiceIfPossible() async {
        guard voiceStartRequested, sessionID != nil,
              UIApplication.shared.applicationState == .active else { return }
        // Siri tears its own audio session down a beat after the app comes forward; a capture opened
        // inside that window comes back silent.
        try? await Task.sleep(nanoseconds: 500_000_000)
        // Re-read live facts after the wait. The sleep swallows cancellation (a pop during it would
        // otherwise fall through), and `scenePhase` is a value captured from the view, not a clock:
        // `applicationState` and the model's visible bot are what actually say "still here".
        guard voiceStartRequested, sessionID != nil,
              model.visibleBotID == bot.id,
              UIApplication.shared.applicationState == .active,
              !voiceLoop.isActive else { return }
        voiceStartRequested = false
        // Claimed only when the capture is about to open, so a failed condition can retry.
        _ = shortcuts.takeTalk(botID: bot.id)
        // Dictation is cancelled inside `toggleVoiceMode`; refusing here would claim the ask and
        // drop it with no sentence, which is the dead-button report this file keeps answering.
        toggleVoiceMode()
    }

    /// Put the transcript where the user can read it before it is sent: replace an empty
    /// draft, otherwise append as a new sentence. Sending stays a deliberate tap.
    private func insertTranscript(_ text: String) {
        let spoken = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !spoken.isEmpty else { return }
        let existing = model.draft.trimmingCharacters(in: .whitespacesAndNewlines)
        model.draft = existing.isEmpty ? spoken : existing + " " + spoken
    }

    /// Speak a reply only when it is new and the toggle was already on. The same row is
    /// never spoken twice, and toggling on marks the current reply as seen.
    private func speakNewReplyIfNeeded() {
        // The conversation speaks for itself. Two speech paths on one transcript would read the
        // same reply twice, in two voices, over each other.
        guard !voiceLoop.isActive else { return }
        guard speakReplies, voice.state == .idle else { return }
        guard let reply = lastAssistantReply,
              !reply.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        guard reply.id != lastSpokenEntryID else { return }
        lastSpokenEntryID = reply.id
        voice.transport = app.makeVoiceTransport()
        voice.speak(reply.text)
    }

    /// Read one message aloud through the conversation's speech controller: the host's provider
    /// when Settings → Voice names one, the system voice when it does not. One controller, so
    /// starting a row stops whatever was speaking.
    private func readAloud(_ text: String, for entry: TranscriptEntry) {
        if voice.state != .idle { voice.cancel() }
        voice.transport = app.makeVoiceTransport()
        voice.speak(text)
        readAloudEntryID = entry.id
    }

    private func stopReadingAloud() {
        readAloudEntryID = nil
        voice.stopSpeaking()
    }

    /// Put the keyboard away from anywhere on the page.
    ///
    /// Out of the gesture's own stack, and only when something is actually first responder:
    /// resigning a responder chain mid-touch-up is not something a tap handler should be doing.
    private func dismissKeyboard() {
        #if os(iOS)
        Task { @MainActor in
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder),
                                           to: nil, from: nil, for: nil)
        }
        #endif
    }

    /// Scroll after the keyboard's safe-area animation has settled, not when focus first
    /// changes (at that point the scroll view still has its old height). Frame changes also
    /// cover keyboard size changes and rotation; dismissal never pulls history to the bottom.
    private func keyboardFrameChanged(_ notification: Notification) {
        guard let frame = notification.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
        let screen = UIScreen.main.bounds
        let intersection = screen.intersection(frame)
        let height = !intersection.isNull && frame.maxY >= screen.maxY - 1
            ? intersection.height : 0
        let previousHeight = keyboardHeight
        let sizeChanged = keyboardScreenSize != .zero && keyboardScreenSize != screen.size
        keyboardScreenSize = screen.size
        guard abs(height - previousHeight) > 1 || sizeChanged else { return }
        keyboardHeight = height
        keyboardScrollTask?.cancel()
        // A shrinking keyboard reveals more history; do not fight interactive dismissal.
        guard !isSearching, height > 0, !isDraggingTranscript,
              height > previousHeight || sizeChanged else { return }

        // Deliberately no scroll here. The keyboard coming up used to pull the transcript to the
        // newest message — so tapping the box to re-read what you were typing yanked the page you
        // were reading out from under you. Focus is not a request to move. Sending, a new message
        // and a streaming reply still follow, and the composer's own safe-area inset keeps the field
        // above the keyboard.
    }

    /// The transcript is "at the bottom" when its end is this close to the bottom of the viewport.
    /// A slack of one line, so a reader sitting on the last message is not asked to chase it.
    /// How close to the end counts as "at the end". Tight on purpose: the jump control is meant to
    /// appear as soon as there is anything below the fold, and 24 pt of slack read as the chat being
    /// at the bottom while a line and a half were still hidden.
    private static let bottomSlack: CGFloat = 6

    /// `force` is for an explicit tap. The guards below exist to keep *automatic* scrolling polite —
    /// no yanking while a search is open, nothing to do on an empty thread — but applied to the
    /// jump control they made a visible button that did nothing.
    private func scroll(animated: Bool, force: Bool = false) {
        guard force || !isSearching else { return }
        guard force || !model.transcript.isEmpty || model.isStreaming else { return }
        scrollController.scrollToBottom(animated: animated)
    }

    /// Pull down only while the end was already on screen: a reader mid-history keeps their place
    /// and gets the button instead of being dragged back by every token.
    private func follow(animated: Bool) {
        guard followsStream, !isDraggingTranscript else { return }
        scroll(animated: animated)
    }

    /// One coalesced follow at a time for a stream that changes hundreds of times a second. The
    /// table re-checks the reader's intent when it runs, so a drag started mid-token wins.
    private func followStreaming() {
        guard followsStream, !isDraggingTranscript, followTask == nil else { return }
        followTask = Task { @MainActor in
            defer { followTask = nil }
            try? await Task.sleep(nanoseconds: 60_000_000)
            guard !Task.isCancelled, followsStream, !isDraggingTranscript else { return }
            // Already there: a scroll that lands where the view sits is not free, it is a layout.
            guard !scrollController.isAtBottomNow else { return }
            scroll(animated: false)
        }
    }

    @ViewBuilder
    private var scrollToBottomControl: some View {
        if !isAtBottom {
            ChatJumpBand {
                Haptics.impact()
                jumpToBottom()
            }
            .transition(.opacity)
        }
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Conversation") {
    let environment = AppEnvironment.preview()
    NavigationStack {
        ConversationScreen(model: environment.model, bot: Bot(id: "assistant", displayName: "Assistant"))
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
    .task { await environment.start() }
}
#endif

private struct HeaderChromeHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 48
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

#if DEBUG
#Preview("Conversation · streaming") {
    let environment = AppEnvironment.preview(scenario: .streaming)
    NavigationStack {
        ConversationScreen(model: environment.model, bot: Bot(id: "assistant", displayName: "Assistant"))
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
    .task { await environment.start() }
}
#endif

#if DEBUG
#Preview("Conversation · approval arrives") {
    let environment = AppEnvironment.preview(scenario: .approval)
    NavigationStack {
        ConversationScreen(model: environment.model, bot: Bot(id: "assistant", displayName: "Assistant"))
    }
    .environmentObject(environment)
    .preferredColorScheme(.dark)
    .task { await environment.start() }
}
#endif






#if DEBUG
/// Apple's native scroll-edge contract, with an upright scroll view + actual safe-area bar.
/// Separate from the bot transcript: no messages are sent or modified by this reference test.
private struct NativeChatBlurFixture: View {
    @Environment(\.dismiss) private var dismiss
    @State private var useSoft = true

    var body: some View {
        if #available(iOS 26.0, *) {
            ScrollView {
                LazyVStack(spacing: 14) {
                    ForEach(0..<25) { i in
                        VStack(alignment: .leading, spacing: 10) {
                            Text("SCROLL TEST · \(i + 1)")
                                .font(.headline)
                            Text("Sharp letters, vivid colours and thin lines should gradually lose detail as they move behind the header.")
                                .font(.system(size: 22))
                            HStack(spacing: 0) {
                                ForEach(0..<16) { stripe in
                                    Rectangle().fill(stripe.isMultiple(of: 2) ? Color.white : Color.black)
                                }
                            }
                            .frame(height: 34)
                        }
                        .foregroundStyle(.white)
                        .padding(18)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(i.isMultiple(of: 2) ? Color.blue : Color.purple,
                                    in: RoundedRectangle(cornerRadius: 18))
                    }
                }
                .padding(16)
            }
            .background(Tokens.canvas)
            .scrollEdgeEffectStyle(.soft, for: .top)
            .scrollEdgeEffectHidden(!useSoft, for: .top)
            .scrollEdgeEffectHidden(true, for: .bottom)
            .safeAreaBar(edge: .top, spacing: 0) {
                GlassEffectContainer(spacing: 12) {
                    HStack {
                        Button { dismiss() } label: {
                            Image(systemName: "xmark")
                                .frame(width: 44, height: 44)
                                .glassEffect(.regular.interactive(), in: .circle)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Close test")
                        Spacer()
                        Text("Native test")
                            .font(.headline)
                        Spacer()
                        Button { useSoft.toggle() } label: {
                            Text(useSoft ? "Soft" : "Off")
                                .padding(.horizontal, 14)
                                .frame(height: 44)
                                .glassEffect(.regular.interactive(), in: .capsule)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Toggle native edge blur")
                    }
                    .padding(.horizontal, 16)
                    .padding(.vertical, 8)
                }
            }
        } else {
            VStack(spacing: 16) {
                Text("Native scroll-edge effects require iOS 26.")
                Button("Close") { dismiss() }
            }
        }
    }
}
#endif
