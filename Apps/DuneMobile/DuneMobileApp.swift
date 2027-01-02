import SwiftUI
import UIKit
import DuneKit
import DuneAppKit
import DuneUI

/// iOS shell.
///
/// Native chrome only — `TabView`, `NavigationStack`, `.searchable`, `.toolbar`, `.sheet` —
/// because the platform's smoothness lives there: interactive pop, rubber-band scrolling,
/// keyboard avoidance and the system tab bar. Nothing here draws a fake navigation bar or
/// imitation glass.
///
/// One screen at the root, because there is one thing the app does: talk to a bot. The bot
/// directory *is* the app — no drawer, no hidden switcher, no session list
/// (`docs/ENDLESS-CHAT.md` §1) — and the app's own Settings hang off the list's menu rather than
/// a floating Bots/Settings pill along the bottom edge.
@main
struct DuneMobileApp: App {
    @StateObject private var app = AppEnvironment()
    /// The lock-screen card and Dynamic Island for a turn in progress. A coordinator of its own rather
    /// than a property on the model: ActivityKit is an iOS surface, and the model is shared with the Mac.
    @StateObject private var liveActivity = LiveActivityCoordinator()

    /// Background-refresh registration has to happen before the app finishes launching, or iOS
    /// drops the request and a suspended app never learns that a bot replied.
    init() {
        ReplyBackgroundRefresh.register()
    }

    var body: some Scene {
        WindowGroup {
            // The app, with the launch screen over it until it is usable. One gate for both shells:
            // `LaunchGateView` owns the `LaunchReadiness` decision, `BootScreen` is only its picture,
            // and the bot list underneath is drawn from the first frame so the fade uncovers rows
            // rather than an empty box.
            LaunchGateView(model: app.model,
                           isPaired: { app.isPaired },
                           fadeOut: BootScreen.fadeOutDuration,
                           // The card is held until the splash has gone, so an update found during
                           // boot appears on the list rather than behind the logo.
                           onContentRevealed: { app.updates.shellDidReveal() }) {
                BootScreen()
            } content: {
                RootView()
            }
                .environmentObject(app)
                .duneThemeChrome()
                .task {
                    ThemeRuntime.restoreFromDefaults()
                    TypeScale.restoreScale()
                    // Attached before `start()` so the first turn is already watched, and it sweeps any
                    // activity orphaned by a previous launch that died mid-turn. The faces come from
                    // this environment, which publishes them, and the closure reads the live map: an
                    // avatar saved between two turns is the face the next card wears.
                    liveActivity.attach(to: app.model) { id in (app.botAvatars[id], app.botFaces[id]) }
                    await app.start()
                    // After `start()`, so the badge is set from a count the host has answered.
                    app.startReplyNotifications()
                }
                // Its own task, not a step inside `start()`: the feed is a public URL and the app
                // must be usable before it answers. An unreachable feed is a no-op (see
                // `UpdateChecker`), so first paint never waits on it.
                //
                // `atLaunch`: every cold start asks, rather than once per 24 h. The check runs while
                // the splash is up and its answer is presented the moment the splash leaves, so a
                // person who opens the app is told about a new build without going looking for it.
                // A build they already answered "Not now" to stays answered until a newer one
                // appears — that is what keeps this from being a nag on every launch.
                .task { await app.updates.check(atLaunch: true) }
        }
    }
}

struct RootView: View {
    @EnvironmentObject private var app: AppEnvironment
    @Environment(\.scenePhase) private var scenePhase

    /// Re-created when the theme changes, so the whole tree reads the new palette. The connection
    /// lives in `AppEnvironment`, which this does not touch.
    @AppStorage(ThemeRuntime.defaultsKey) private var themeID: String = ThemeCatalog.defaultID

    /// Login cards: a bot asks for a sign-in and the sheet appears here, whatever screen the owner is on.
    @StateObject private var credentialCards = MobileCredentialCenter()
    /// Foreground replies from other chats: the capsule lives above every screen.
    @ObservedObject private var replyNotifier = MobileReplyNotifier.shared

    /// The foreground reply capsule, under the safe area's top edge.
    @ViewBuilder
    private var replyPeek: some View {
        if let notice = replyNotifier.peek {
            ReplyPeekBanner(notice: notice,
                            faceColor: app.botFaces[notice.botID]?.raw,
                            onOpen: { replyNotifier.openPeek() },
                            onDismiss: { replyNotifier.dismissPeek() })
                .padding(.horizontal, 12)
                .padding(.top, 4)
                .transition(.move(edge: .top).combined(with: .opacity))
        }
    }

    var body: some View {
        // Before the list: a fresh install's two pages, a signed-out host's one page, or the picker
        // when several hosts are saved. Exactly one of these is the app until a host with a
        // credential is open — and none of them is ever shown to a phone that already has one.
        Group {
            if app.needsOnboarding {
                OnboardingScreen()
            } else if app.needsSignedOutConnectStep {
                OnboardingScreen(flow: .anotherHost)
            } else if app.needsHostPicker || app.isHostChoicePending {
                HostPickerScreen()
            } else {
                // One screen at the root: the bot list. The floating Bots/Settings pill at the
                // bottom was a tab bar wearing a pill's clothes — the bots *are* the app, and
                // Settings has a door in the list's own menu.
                BotsTab(model: app.model)
                    // The whole tree is re-created on a theme change: every colour is read at draw
                    // time, and a fresh subtree is the one guarantee that none of them kept the
                    // old palette.
                    .id(themeID)
                    // The update is a row above the list, not only a sheet: dismissing the card does
                    // not un-tell the fact, and this is drawn from `available` — recomputed by every
                    // check, so a relaunch derives it again instead of remembering it.
                    .safeAreaInset(edge: .top, spacing: 0) {
                        UpdateBanner(updates: app.updates)
                    }
            }
        }
            .overlay(alignment: .top) { replyPeek }
            .animation(.spring(response: 0.42, dampingFraction: 0.82), value: replyNotifier.peek)
            .tint(Tokens.accent)
            .sheet(isPresented: $app.isAddHostPresented) {
                OnboardingScreen(flow: .anotherHost)
                .duneSheetChrome()
            }
            // The password door from anywhere else in the app: the same connect page, presented on
            // its own rather than as part of the two-step flow.
            .sheet(isPresented: $app.isSignInPresented) {
                AccountSignInSheet()
                .duneSheetChrome()
            }
            .sheet(item: $credentialCards.card) { card in
                MobileCredentialCardSheet(card: card, model: app.model, center: credentialCards)
                    .duneSheetChrome()
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataDidBecomeAvailableNotification)) { _ in
                // The Keychain becomes readable here after a locked/early launch. Resume the saved
                // host instead of making the owner close and reopen the app.
                Task { await app.restoreCredentialIfNeeded() }
            }
            .task {
                app.model.setAppActive(scenePhase == .active)
                credentialCards.watch(model: app.model)
            }
            .onChange(of: app.model.badgeCount) { _, count in
                // The icon badge follows every change, not just new banners: reading a chat clears
                // its count without a reply arriving while the app is away.
                MobileReplyNotifier.shared.updateBadge(count)
            }
            .onChange(of: scenePhase) { phase in
                app.model.setAppActive(phase == .active)
                // A phone comes back from the background with a dead socket; reconnect once
                // rather than waiting for the user to shake it. A host the user disconnected on
                // purpose stays disconnected — that is a choice, not a dropped socket.
                if phase == .background { app.appDidEnterBackground() }
                // The update check is this build's business, not the host's: it runs on every
                // foreground whether or not a phone is paired. A return to the front is a
                // user-visible event — on iOS it is what "opening the app" usually means — so it is
                // never refused by a clock; the only guard is a fifteen-minute repeat window inside
                // this session, which folds a foreground toggle loop into one request.
                if phase == .active {
                    Task { await app.updates.check() }
                    Task { await app.restoreCredentialIfNeeded() }
                }
                guard phase == .active, app.isPaired, !app.isDisconnectedByUser else { return }
                MobileReplyNotifier.shared.refreshAuthorization()
                // A reaction made on the Mac while this phone was asleep has no live frame to
                // receive: the socket may even have stayed up, so no `ready` arrives either. One
                // read on every return to the front is what makes the open conversation agree with
                // the host again.
                app.model.refreshReactions()
                // A return from sleep can meet an expired five-minute token: mint it beside the
                // face read so opening a chat is never the request that waits on the mint.
                Task { await app.warmCredential() }
                Task {
                    if app.model.connection.isLive { await app.loadBotFaces() }
                    else { await app.reconnect() }
                }
            }
            // The card is advisory and sits over the app; nothing below it is disabled or hidden.
            .updatePrompt(app.updates)
            // The schedule, alongside the launch and foreground checks: this view opens, the launch
            // check has just asked, and from here the loop asks again every six hours while the
            // phone is on screen. One left open on a charger learns about a build published that
            // morning.
            .task { await app.updates.runScheduledChecks() }
            // Warm every bot's conversation behind the list, so opening one paints instead of
            // waiting. Runs on the shell's own task — after the launch gate, never during the
            // splash — and again when the socket comes back, which is the moment a cold start's
            // empty cache is worth refilling. `startPrefetch` rather than the sweep itself: the
            // model owns the task so a tap can cancel the walk (see `beginOpen`).
            .task { app.model.startPrefetch() }
            .onChange(of: app.model.connection.isLive) { _, live in
                guard live else { return }
                app.model.startPrefetch()
            }
            // Every bot's face on this phone resolves its stored avatar from here — the roster, the
            // chat header, the drawer, the settings sheet's title bar and every still row — so a bot
            // that chose an avatar wears it everywhere. Read off `app`, which publishes
            // `botAvatars`: saving, clearing or changing a definition re-reads the map and the faces
            // follow without a relaunch.
            .environment(\.botAvatars, BotAvatarLibrary(avatars: app.botAvatars))
    }
}

/// The bots tab owns its own navigation path so switching tabs keeps the pushed
/// conversation where the user left it.
///
/// One conversation per bot is the whole model, so the path holds a `Bot` and nothing else:
/// there is no session to address, and going back is the only way out of a thread.
struct BotsTab: View {
    @ObservedObject var model: AppModel
    /// Bot faces live in the environment (they are fetched and cached there), so a pushed room
    /// reads them from the same place the list does.
    @EnvironmentObject private var app: AppEnvironment
    /// Whether the app is on screen. A phone that is locked or in another app is not reading this
    /// chat, and the host must not be told otherwise — that claim is what mutes a bot's banners.
    @Environment(\.scenePhase) private var scenePhase
    @State private var path = NavigationPath()
    /// The room's voice: the same host TTS a conversation uses, in its own controller because a
    /// room never records and must not share a session with a conversation.
    @StateObject private var roomVoice = VoiceController()
    /// What a Shortcut asked for. Observed here because this tab is the one surface that can turn a
    /// bot id into a push, and it outlives every conversation pushed onto its stack.
    @ObservedObject private var shortcuts = ShortcutInbox.shared

    /// Render each bot's face for the banner cache, and upload it when a relay is registered.
    ///
    /// A method rather than a closure inside `.task`: inline, the nested `@MainActor` closure and the
    /// `??` chain together outrun the type checker ("unable to type-check in reasonable time").
    @MainActor
    private func uploadPushFaces() async {
        let faces = app.botFaces
        let avatars = app.botAvatars
        // The banners' own pictures first: they are wanted whether or not a relay is registered.
        // `PushIcon` renders a stored definition (the drawn avatar) ahead of the shape face.
        await MobileFaceCache.refresh(faces: faces, avatars: avatars)
        guard let relay = UserDefaults.standard.string(forKey: PushRelay.urlKey), !relay.isEmpty else {
            return
        }
        await model.syncPushIcons { id in
            // The drawn avatar when the bot has a definition; otherwise the shape face it always had.
            PushIcon.png(for: id, avatar: avatars[id], color: faces[id]?.raw)
        }
    }

    /// A banner's tap: `dunebot://bot/<profile>` lands on that bot's conversation.
    ///
    /// The relay app (Bark) cannot deep-link into a view it knows nothing about, so the URL is the
    /// whole contract. An unknown or stale bot is ignored rather than pushed as an empty thread.
    private func openBannerURL(_ url: URL) {
        guard url.scheme == "dunebot" else { return }
        if url.host == "share" {
            // Shared text or link from another app: park it in the composer of the chat that was
            // last open (or the first bot) so the owner can add a line and send.
            let text = URLComponents(url: url, resolvingAgainstBaseURL: false)?
                .queryItems?.first(where: { $0.name == "text" })?.value ?? ""
            guard !text.isEmpty,
                  let bot = model.bots.first(where: { $0.id == model.selectedBotID }) ?? model.bots.first
            else { return }
            model.draft = text
            _ = model.beginOpen(bot.id)
            path = NavigationPath()
            path.append(bot)
            return
        }
        if url.host == "room" {
            let id = url.lastPathComponent
            guard !id.isEmpty, let room = model.rooms.first(where: { $0.id == id }) else { return }
            model.openRoom(room)
            path = NavigationPath()
            path.append(room)
            return
        }
        guard url.host == "bot" else { return }
        let id = url.lastPathComponent
        guard !id.isEmpty, let bot = model.bots.first(where: { $0.id == id }) else { return }
        // A banner is a tap on that bot's row: the same one-open gate and the same cached paint.
        _ = model.beginOpen(bot.id)
        path = NavigationPath()
        path.append(bot)
    }

    /// A Shortcut's ask, turned into the push it names.
    ///
    /// Only claimed once the roster proves the bot exists: a cold launch from Siri performs the
    /// intent before `GET /v1/bots` has answered, and a dropped request is a phrase that did
    /// nothing. The request stays pending until the list arrives.
    private func consumeShortcutRequest() {
        guard let request = shortcuts.pending else { return }
        guard let bot = model.bots.first(where: { $0.id == request.botID }) else { return }
        shortcuts.consume(request)
        // Talk's half is a flag the conversation screen reads when it opens — the path holds a
        // `Bot` and nothing else, and the ask is not part of that value.
        openOnTheStack(bot)
    }

    /// One screen per open.
    ///
    /// `beginOpen` has already accepted this tap, so this is the navigation half of it and nothing
    /// else. A tap storm during the push animation used to append the bot again for every tap: the
    /// stack grew a screen per tap, each one ran its own `openConversation`, and the app had to be
    /// force-quit. Now the bot that is already on top is never pushed a second time, and a
    /// *different* bot replaces the screen instead of stacking on it — so nothing can be pushed
    /// twice and going back is always one screen.
    private func openOnTheStack(_ bot: Bot, fromList: Bool = false) {
        if fromList, path.count > 0 {
            // A row tap comes from the list, which is the root: whatever the bound path still
            // holds is left over from a pop UIKit finished behind SwiftUI's back. Empty it and
            // push on the next hop so even a tap on the bot that is still named in the path pushes
            // its screen instead of removing and re-adding the same value (no push, dead taps).
            path = NavigationPath()
            DispatchQueue.main.async { path.append(bot) }
            return
        }
        if path.count > 0 { path.removeLast() }
        path.append(bot)
    }

    /// A tapped reply notification’s bot, held until the restored roster can resolve it.
    private func consumeBotOpenRequest() {
        guard let request = app.botToOpenRequest, !model.bots.isEmpty else { return }
        app.botToOpenRequest = nil
        guard let bot = model.bots.first(where: { $0.id == request }) else { return }
        _ = model.beginOpen(bot.id)
        path = NavigationPath()
        path.append(bot)
    }

    /// A tapped group-chat reply notification, held until the room roster restores.
    private func consumeRoomOpenRequest() {
        guard let request = app.roomToOpenRequest, !model.rooms.isEmpty else { return }
        app.roomToOpenRequest = nil
        guard let room = model.rooms.first(where: { $0.id == request }) else { return }
        model.openRoom(room)
        path = NavigationPath()
        path.append(room)
    }

    var body: some View {
        NavigationStack(path: $path) {
            BotListScreen(model: model,
                          onGraphite: { openOnTheStack($0, fromList: true) },
                          onOpenRoom: { path.append($0) })
                .navigationDestination(for: Bot.self) { bot in
                    ConversationScreen(model: model, bot: bot)
                }
                // The finger-tracked swipe back pops the navigation controller directly, which does
                // not shrink the bound path. Without this the path still names the bot you just
                // swiped out of, a tap on that same row removes and re-adds the same value (no
                // push), and the row sits on "Opening…" with taps doing nothing.
                .onReceive(NotificationCenter.default.publisher(for: .duneSwipePopCompleted)) { _ in
                    // One runloop hop: the notice lands inside UIKit's transition completion, and
                    // the path is reconciled after the controller has settled.
                    DispatchQueue.main.async {
                        guard path.count > 0 else { return }
                        path.removeLast()
                    }
                }
                // A room pushes like a bot's conversation: same stack, same back gesture, and the
                // list keeps its scroll position underneath instead of being covered by a modal.
                .onOpenURL { openBannerURL($0) }
                .onChange(of: scenePhase) { _, phase in
                    // Leaving the app releases the claim; coming back re-makes it for whatever chat
                    // is showing. Without this a chat left open at lock time silenced that bot until
                    // the app was reopened (a reply went unheard for eight hours).
                    Task { await model.reportPresence(bot: phase == .active ? model.selectedBotID : nil) }
                    // A cold launch from Siri can post its ask in the frames between this tab's task
                    // and its first body update; the foreground transition is the second door.
                    if phase == .active { consumeShortcutRequest() }
                }
                // A banner shows the bot's own face; the host holds the render, not the geometry.
                .task { await uploadPushFaces() }
                .navigationDestination(for: RoomSummary.self) { room in
                    RoomChatView(
                        room: room,
                        icons: app.botFaces,
                        presentation: .pushed,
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
                        onRename: { name in try await model.renameRoom(room.id, to: name) },
                        renameSignal: $model.renameRequest,
                        speak: { try await roomVoice.speakAndWait($0) },
                        markdown: { markdownMessage($0) })
                        // G01/G02 parity for pushed rooms: full-width swipe back from the
                        // transcript with composer/editor regions protected; native header kept.
                        .restoresSwipeBack()
                }
        }
        .task { roomVoice.transport = app.makeVoiceTransport() }
        .onChange(of: app.store.host?.baseURL) { _, _ in roomVoice.transport = app.makeVoiceTransport() }
        // A tapped banner names the bot/room it was about. Queue it until pairing and the roster
        // have restored: a cold launch must not drop a tap just because `GET /v1/bots` has not
        // answered yet. Once the roster is non-empty it either resolves or is genuinely stale.
        .onChange(of: app.botToOpenRequest) { _, _ in consumeBotOpenRequest() }
        .onChange(of: app.roomToOpenRequest) { _, _ in consumeRoomOpenRequest() }
        .onChange(of: model.bots) { _, _ in
            consumeBotOpenRequest()
            consumeRoomOpenRequest()
        }
        .badge(model.pendingRequests.count)
        // A Shortcut is an event like a tapped banner, with one extra wait: the push cannot happen
        // before the roster knows the bot's name, so the ask is retried when the list lands.
        .task { consumeShortcutRequest() }
        .onChange(of: shortcuts.request) { _, _ in consumeShortcutRequest() }
        .onChange(of: model.bots) { _, _ in consumeShortcutRequest() }
    }
}

struct SettingsTab: View {
    @ObservedObject var model: AppModel

    var body: some View {
        NavigationStack {
            SettingsScreen(model: model)
        }
        // Settings is its own surface: titles, grouped row backgrounds, footers and pickers are drawn
        // by the system, and on a light palette they otherwise stayed dark — a white "Settings" title
        // and pentagon-dark rows on cream. See `DuneThemeChrome`.
        .duneThemeChrome()
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Root · paired") {
    let environment = AppEnvironment.preview()
    RootView()
        .environmentObject(environment)
        .preferredColorScheme(.dark)
        .task { await environment.start() }
}
#endif

#if DEBUG
#Preview("Root · unpaired") {
    let environment = AppEnvironment.preview(paired: false)
    RootView()
        .environmentObject(environment)
        .preferredColorScheme(.dark)
}
#endif
