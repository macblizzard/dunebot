import Foundation
import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI
#if canImport(UIKit)
import UIKit
#endif

/// The app's single owner of state: one `AppModel` (what the user sees) over one
/// `HostHTTPClient` (the wire), plus the pairing/device surface the shared model
/// deliberately does not cover.
///
/// The endpoint closure is built here because the host is not a constant: every call — and
/// every re-dial of the bot event stream — reads the current credentials from `CredentialBox`
/// and mints or refreshes the device's access token.
@MainActor
final class AppEnvironment: ObservableObject {

    let model: AppModel
    let store: HostStore
    /// The shared Bot Computer (one desktop for every bot on the host). A value type whose
    /// endpoint closure mints a ticket per request, so it survives a re-pair and a reconnect.
    let computer: BotComputerClient
    /// The host's desktop report — the image's components, the accessibility sidecar, and the
    /// command that changes it. Its own client rather than a second method on the computer: it is a
    /// settings read, and the pane that draws it must work while no screen is running.
    let desktop: DesktopReportClient
    /// The bot's workspace: the list of documents and the bytes of one.
    let workspace: WorkspaceClient
    /// The build on this phone against the published one. It is its own `ObservableObject` rather
    /// than state on the environment, because the card and the Settings row both observe it directly
    /// and neither should redraw this whole object when a feed answer arrives. Built in `init`, for
    /// the same reason `HostStore` is: a property default would be evaluated outside the main actor.
    let updates: UpdateChecker

    // MARK: Signing in

    /// The only way into a host: its address, a username and a password. Shown when the phone has
    /// no host, and from Settings afterwards.
    @Published var isSignInPresented = false
    @Published private(set) var isSigningIn = false
    /// The host's own refusal, or why a session ended — shown in the sign-in sheet as written.
    @Published private(set) var signInNotice: String?
    /// Several hosts are saved and this launch has not been asked which one yet.
    @Published private(set) var isHostChoicePending = false
    /// Settings → Connection → **Add a host**: the connect step on its own, over the list.
    @Published var isAddHostPresented = false
    /// The row the connect step starts on when it was opened from a saved host. Address and account
    /// name only — never a password.
    @Published var connectPrefill: SavedHostRow? = nil

    /// Set by Settings → Disconnect. The app reconnects a dead socket on its own when it
    /// returns to the foreground; a socket the user closed on purpose is not dead, so this
    /// keeps the scene-phase retry from silently undoing that choice.
    @Published private(set) var isDisconnectedByUser = false

    // MARK: Devices

    @Published private(set) var devices: [PairedDevice] = []
    @Published private(set) var devicesLoading = false
    @Published private(set) var devicesError: String?
    @Published private(set) var removingDevice = false
    @Published private(set) var cleaningOtherDevices = false
    @Published private(set) var deviceCleanupSummary: String?
    /// Why removing *this* row was refused, keyed by device id — the host's own sentence.
    ///
    /// Beside the row, not above the list: a refusal is about one device, and a banner at the top
    /// of eleven rows reads as if the list failed rather than as if that press did. The row stays
    /// because the list is the host's; a refusal never edits it.
    @Published private(set) var removeErrors: [String: String] = [:]
    @Published private(set) var botFaces: [String: BotFaceChoice] = [:]
    /// The bots' own generated avatars, by bot id, from the same `bot_icons` document. A bot with one
    /// draws it instead of its picture in the list and the chat header.
    @Published private(set) var botAvatars: [String: BotAvatarDocument] = [:]
    @Published private(set) var botFacesError: String?
    private var iconGeneration = 0

    private let bridge: BridgeServiceProtocol
    private let box: CredentialBox
    /// One credential per host: the 300-second access token is minted once and refreshed here, so
    /// no call site mints its own — and a refused refresh is remembered once, not per screen.
    private let credentials: HostCredentials

    // No default-argument values here on purpose: a default argument is evaluated in a
    // nonisolated context, and both `HostStore()` and `LiveBridgeService()` are
    // main-actor-isolated. They are built inside the body instead.
    init(client: HostClientProtocol? = nil,
         store: HostStore? = nil,
         bridge: BridgeServiceProtocol? = nil) {
        let store = store ?? HostStore()
        let bridge = bridge ?? LiveBridgeService()
        self.store = store
        self.bridge = bridge

        let box = CredentialBox()
        // A local first, like `box`: the closures below capture it, and a property read would be a
        // `self` capture before this object is fully initialised.
        let credentials = HostCredentials()
        // Every bridge read and write for this phone, over the device's access token. The chat
        // itself is the daemon's turn pipeline; its frames arrive on `model.botEvents` below.
        let api: @Sendable () async throws -> (baseURL: URL, bearer: String) = {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        }
        let resolvedClient: HostClientProtocol
        if let client {
            resolvedClient = client
        } else {
            resolvedClient = HostHTTPClient(endpoint: api)
        }
        self.box = box
        self.credentials = credentials
        self.model = AppModel(client: resolvedClient, hostName: store.host?.host ?? "dunebot")
        // The host's own updater: the device's access token, resolved against whatever host is
        // paired right now — the same credential as the icon and preview calls.
        self.model.hostUpdateClient = HostUpdateClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        // The owner's groups of bots: the host keeps them (`categories.json`), so a group made or a
        // bot filed here is the same on the Mac. Same access token as every other HTTP client.
        self.model.hostCategories = HostCategoriesClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        // What each provider has left this period, read on the host where the provider credentials
        // are: the bot list's usage sheet asks this, and nothing else on the phone does.
        self.model.providerUsageClient = ProviderUsageClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        // Faces before the wire: the icons are the bot list's own look, and waiting for a round
        // trip meant every launch greeted the user with initials for a second or two.
        self.botFaces = Self.cachedBotFaces(host: store.host)
        // Same credential as the icon and preview calls: the access token from the one credential
        // this environment keeps per host, resolved against whatever host is paired right now.
        self.computer = BotComputerClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        self.desktop = DesktopReportClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        self.workspace = WorkspaceClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        // The log, saved where it can be read: a plain bearer POST, never the relay socket, so a
        // streaming conversation cannot stand in front of it.
        self.model.clientLogUploader = ClientLogUploadClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        // Attachment bytes: the PDF, Word file or spreadsheet a bubble names, fetched over the same
        // `GET /v1/attachments/{profile}/{name}` route and the same device access token the pictures
        // already travel on.
        self.model.attachmentClient = AttachmentFileClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return (creds.host.baseURL, try await credential.bearer())
        })
        // The daemon's turn stream: a bot that runs on the harness is sent to over HTTP and its
        // reply and approval cards arrive on `GET /v1/bots/{bot}/events`. It takes the credential
        // itself, not a bearer string, because the stream is the one call that lives for minutes:
        // it has to be able to attach a fresh token at dial time and re-dial once after a refresh.
        //
        // `origin` is the one route that takes no credential: `GET /v1/health` answers to anyone, so
        // the connection probe must not depend on minting one.
        self.model.botEvents = BotEventsClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
            return HostEndpoint(baseURL: creds.host.baseURL, credential: credential)
        }, origin: {
            (await box.credentials())?.host.baseURL
        })
        self.updates = UpdateChecker()
        // The first host the app opens is the one the cache is namespaced by; `activate` re-points
        // it when the owner picks another, so two hosts are two directories.
        if let open = self.store.host {
            self.model.pointCache(at: open.cacheScope, name: open.displayName)
        }
        // A launch with more than one saved host asks which one first. Set here rather than in a
        // view: it is a fact about what is stored, not about what has been drawn.
        self.isHostChoicePending = self.store.hosts.filter { self.store.hasCredential($0) }.count > 1
        // A session revoked from the host's device list must sign this phone out on its next call,
        // not 401 on every screen. The credential calls this once (`HostCredential.markNeedsSignIn`);
        // the hop to the main actor is made inside `HostCredentials`.
        Task { @MainActor [weak self] in
            await credentials.setSignOutHandler { [weak self] message in
                Task { @MainActor in await self?.signedOut(message) }
            }
        }
    }

    // MARK: - Derived

    /// The display name of the paired host; "dunebot" until something is paired, which is
    /// what the connection banner says while unpaired.
    var hostLabel: String {
        store.host?.host ?? model.hostName
    }

    /// Canonical local host identity: the paired origin, never its editable display label. Two
    /// hosts may share a name, and a rename must not look like a host switch.
    var hostOrigin: String {
        store.host?.baseURL.absoluteString ?? ""
    }

    var isPaired: Bool { store.host != nil }

    var isCredentialRestorePending: Bool { store.credentialRestorePending }

    // MARK: - What the app shows before the list

    /// A fresh install: nothing saved, nothing open. The two onboarding pages, in order.
    ///
    /// **Never once a host has a credential.** One saved host with a credential is the app: an
    /// onboarding screen in front of a connected phone is a wall between the owner and their bots.
    var needsOnboarding: Bool { store.host == nil && store.hosts.isEmpty }

    /// One saved host, signed out: the connect page for it rather than a picker with one row.
    var needsSignedOutConnectStep: Bool {
        store.host == nil && store.hosts.count == 1 && !store.hasCredential(store.hosts[0])
    }

    /// No host open and more than one saved: which one?
    var needsHostPicker: Bool { store.host == nil && store.hosts.count > 1 }

    /// The saved hosts as the rows a picker or Settings draws.
    var savedRows: [SavedHostRow] { store.savedRows }

    /// The hosts this phone has signed in to before, most recent first — names only, so the sign-in
    /// sheet can offer one instead of asking for a tailnet name again.
    var knownHosts: KnownHosts { store.knownHosts }

    /// What the banner and the pill are allowed to say. An unpaired app is `.idle`, never
    /// "offline" — there is no host to be offline from.
    var visibleConnection: AppModel.Connection {
        guard store.isPaired else { return .idle }
        if store.credentialRestorePending { return .connecting }
        // A public health 200 is not authenticated readiness yet: show the debounced connecting
        // state until an authenticated host route answers, so no "direct" claim precedes it.
        if model.connection.isLive, model.hostAuthorization == .unknown, model.botEvents != nil {
            return .connecting
        }
        return model.connection
    }

    /// `AppModel.refreshLatency()` owns the measurement; the pill reads it, never invents
    /// a number when the host stayed silent.
    var effectiveRTT: Int? { model.latencyMS }

    var defaultDeviceName: String {
        #if canImport(UIKit)
        let name = UIDevice.current.name
        return name.isEmpty ? "iPhone" : name
        #else
        return "iOS device"
        #endif
    }

    // MARK: - Bots

    /// Re-read the host's bot directory. `AppModel.start()` already does this on connect;
    /// this is the explicit retry behind pull-to-refresh and the list's empty state. Bots
    /// are the only thing this app lists now — there is no session list to keep in step.
    func loadBots() async {
        await model.loadBots()
        await loadBotFaces()
    }

    private func iconService() throws -> (PairedHost, BotIconService) {
        guard let host = store.host, let source = store.credentialSource else { throw BridgeError.noHost }
        return (host, BotIconService(baseURL: host.baseURL, freshBearer: {
            try await BotIconService.bearer(baseURL: host.baseURL, source: source)
        }))
    }

    // MARK: - Bot icon cache

    /// Faces are tiny facts, so they live in `UserDefaults` per host: a re-pair with a different
    /// machine must not wear the old machine's faces.
    ///
    /// Stored as the reference's own value, `#RRGGBB::shape_N`. Three older shapes are read back
    /// through the same migration the host's answer goes through — `shape|color` (the pair build)
    /// and a bare icon id (the build before that) — so the first launch after an upgrade shows the
    /// faces the user already knew, before the host has answered.
    private static func botFaceCacheKey(_ host: String) -> String { "dunebot.botFaces.\(host)" }

    private static func cachedBotFaces(host: PairedHost?) -> [String: BotFaceChoice] {
        guard let host else { return [:] }
        guard let data = UserDefaults.standard.data(forKey: botFaceCacheKey(host.cacheScope)) else { return [:] }
        guard let raw = try? JSONDecoder().decode([String: String].self, from: data) else { return [:] }
        var faces: [String: BotFaceChoice] = [:]
        for (botID, encoded) in raw {
            if let choice = BotFaceChoice(rawValue: encoded) {
                faces[botID] = choice
            } else if let migrated = BotFaceChoice.migrated(legacyToken: encoded)
                        ?? BotFaceChoice.migrated(legacyIcon: encoded) {
                faces[botID] = migrated
            }
        }
        return faces
    }

    private func persistBotFaces(_ faces: [String: BotFaceChoice], host: PairedHost) {
        let raw = faces.mapValues(\.raw)
        guard let data = try? JSONEncoder().encode(raw) else { return }
        UserDefaults.standard.set(data, forKey: Self.botFaceCacheKey(host.cacheScope))
    }

    func loadBotFaces() async {
        iconGeneration += 1
        let generation = iconGeneration
        // Pairing is restored asynchronously at launch, and the list refreshes icons on the same tick as
        // it asks for the roster. That race printed "Could not refresh bot icons: No host is paired yet."
        // in red over a list that then loaded perfectly (reported 2026-11-17, with a screenshot): the
        // host was about to be there. Waiting is the whole fix — the paired/host-change observers call
        // this again — and a real failure still reaches `botFacesError`.
        guard store.isPaired, store.host != nil, store.credentialSource != nil, !isDisconnectedByUser else {
            return
        }
        do {
            let (host, service) = try iconService()
            let loaded = try await service.load()
            let avatars = try await service.loadAvatars()
            guard generation == iconGeneration, store.host == host, !isDisconnectedByUser else { return }
            botFaces = loaded
            botAvatars = avatars
            persistBotFaces(loaded, host: host)
            botFacesError = nil
            // Every load is also what keeps the banners' pictures current: pairing, a launch or a
            // save all pass through here, so a bot never waits for the next restart to get its face.
            await MobileFaceCache.refresh(faces: botFaces, avatars: botAvatars)
        } catch {
            guard generation == iconGeneration, store.isPaired, !isDisconnectedByUser else { return }
            // Losing the credentials between the guard and the call is the same race in a smaller window.
            if case BridgeError.noHost = error {
                botFacesError = nil
                return
            }
            botFacesError = message(for: error)
        }
    }

    func saveBotFace(botID: String, face: BotFaceChoice?) async throws {
        let (host, service) = try iconService()
        try await service.save(botID: botID, face: face)
        guard store.host == host, !isDisconnectedByUser else { throw BridgeError.noHost }
        await loadBotFaces()
        if let error = botFacesError { throw NSError(domain: "BotIcons", code: 1, userInfo: [NSLocalizedDescriptionKey: "Saved, but could not refresh icons: \(error)"]) }
    }

    /// Save one bot's face — one family, with the other cleared, in a single request. The host
    /// validates the definition and answers a 400 with its reason, which this throws to the editor.
    ///
    /// The banner cache follows immediately — invalidated and redrawn — so the first notification
    /// after a save shows the new face, and the one after a clear goes back to the bot's shape.
    func saveBotAvatar(botID: String, selection: BotAvatarSelection?) async throws {
        let (host, service) = try iconService()
        try await service.saveAvatar(botID: botID, document: selection?.document, face: selection?.face)
        guard store.host == host, !isDisconnectedByUser else { throw BridgeError.noHost }
        // Drop the previous face outright — file and rendered bytes — before anything can read it.
        // The reload below refreshes the cache, so the new face is drawn once, here, and never
        // inside a notification.
        MobileFaceCache.invalidate(botID: botID)
        await loadBotFaces()
        await MobileFaceCache.refresh(faces: botFaces, avatars: botAvatars)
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
            throw NSError(domain: "BotIcons", code: 1, userInfo: [NSLocalizedDescriptionKey: "Saved, but could not refresh icons: \(error)"])
        }
    }

    // MARK: - Voice

    /// The transport a conversation's `VoiceController` should use right now.
    ///
    /// Built from the *current* pairing, so a re-pair or a host switch cannot leave the
    /// controller talking to the old host; each request then mints its own single-use
    /// ticket inside `VoiceService` — the voice routes consume tickets by contract
    /// (`duned/src/voice.rs` calls `routes::require_device`), which is the only place a ticket is a bearer.
    /// Unpaired means `.unavailable`, which reports itself instead of guessing a host.
    func makeVoiceTransport() -> VoiceTransport {
        guard let host = store.host, let source = store.credentialSource else { return .unavailable }
        let service = VoiceService(baseURL: host.baseURL, freshTicket: {
            try await BotIconService.mintTicket(baseURL: host.baseURL, source: source)
        })
        return VoiceTransport(
            transcribe: { audio, mimeType in
                try await service.transcribe(audio: audio, mimeType: mimeType)
            },
            synthesize: { text in
                try await service.synthesize(text: text)
            }
        )
    }

    // MARK: - Lifecycle

    /// Boot: mirror credentials, connect if there is a host, then fill in the facts the
    /// conversation header needs. An unpaired app stays `.idle` — not "offline", which
    /// would blame a host that was never paired.
    func start() async {
        await syncCredentials()
        // A launch with several hosts asks which one before dialling any: connecting the first
        // and hiding the rest is how an owner concludes the rest are gone.
        guard store.isPaired, !isHostChoicePending else { return }
        if store.credentialRestorePending {
            scheduleCredentialRestore()
            return
        }
        await beginHostSession()
    }

    /// Start the wire and the background facts for the open host. Split from `start()` so a
    /// credential restored after launch follows the exact same path.
    private func beginHostSession() async {
        guard store.isPaired, !isHostChoicePending else { return }
        isDisconnectedByUser = false
        await model.start()
        await loadBotFaces()
        await loadDevices()
        await model.refreshLatency()
    }

    private var credentialRestoreTask: Task<Void, Never>?

    /// Retry a temporarily unavailable Keychain read without showing a login screen. The saved host
    /// record is the verified local identity; the credential is only the network key. A bounded
    /// retry covers protected-data becoming available shortly after launch, and foreground/
    /// protected-data notifications call `restoreCredentialIfNeeded()` immediately.
    private func scheduleCredentialRestore() {
        guard credentialRestoreTask == nil, store.credentialRestorePending else { return }
        credentialRestoreTask = Task { @MainActor [weak self] in
            guard let self else { return }
            for _ in 0..<80 {
                if Task.isCancelled { break }
                if self.store.retryCredentialRestore() {
                    await self.syncCredentials()
                    await self.beginHostSession()
                    break
                }
                if !self.store.credentialRestorePending { break }
                try? await Task.sleep(nanoseconds: 150_000_000)
            }
            self.credentialRestoreTask = nil
        }
    }

    /// Called when the app returns to the foreground or protected data becomes available.
    func restoreCredentialIfNeeded() async {
        guard store.credentialRestorePending else { return }
        if store.retryCredentialRestore() {
            await syncCredentials()
            await beginHostSession()
        } else if store.isPaired {
            scheduleCredentialRestore()
        }
    }

    // MARK: - Notifications

    /// A bot the user asked to read by tapping a banner. The bots tab watches this, pushes the
    /// conversation and clears it: a tap is an event, not a setting.
    @Published var botToOpenRequest: String?
    /// A tapped group-chat banner; held until the room roster has restored on a cold launch.
    @Published var roomToOpenRequest: String?

    /// Banners and the app-icon badge. Wired once, at launch, because the model's sink is what
    /// fires when a *reply* arrives while the app is running — and iOS needs it in place before
    /// the first refresh lands.
    func startReplyNotifications() {
        MobileReplyNotifier.shared.onGraphite = { [weak self] botID in
            guard let self else { return }
            self.botToOpenRequest = botID
        }
        MobileReplyNotifier.shared.onOpenRoom = { [weak self] roomID in
            guard let self else { return }
            self.roomToOpenRequest = roomID
        }
        model.replyNotificationRead = { conversationID in
            MobileReplyNotifier.shared.clearDelivered(for: conversationID)
        }
        // Approval action scope: only the currently paired host and a request still pending in
        // the restored model may be approved/denied from an old notification.
        MobileReplyNotifier.shared.validateApprovalScope = { [weak self] hostID, _botID, requestID in
            guard let self else { return false }
            guard hostID == nil || hostID == self.model.cacheScopeKey else { return false }
            return self.model.pendingRequests.contains { "\($0.id)" == requestID }
        }
        MobileReplyNotifier.shared.requestAuthorizationIfNeeded()
        MobileReplyNotifier.shared.refreshAuthorization()
        model.replyNotificationSink = { note in
            MobileReplyNotifier.shared.post(note)
        }
        model.pendingRequestRaised = { [weak self] request, botID in
            guard let self else { return }
            let name = self.model.bots.first(where: { $0.id == botID })?.displayName ?? botID.capitalized
            MobileReplyNotifier.shared.postApproval(botID: botID, botName: name,
                                                    hostID: self.model.cacheScopeKey,
                                                    request: request)
        }
        model.pendingRequestCleared = { id in
            MobileReplyNotifier.shared.clearApproval(id: "\(id)")
        }
        MobileReplyNotifier.shared.onApprovalAction = { [weak self] request, approve in
            guard let self else { return }
            Task { @MainActor in
                if approve {
                    await self.model.approve(request)
                } else {
                    await self.model.deny(request)
                }
            }
        }
        // A banner is this device's own early warning that a reply exists: the sweep sees it over
        // HTTP, the transcript needs the socket, so the wire is woken rather than left to its backoff.
        MobileReplyNotifier.shared.onWake = { [weak self] in
            guard let self else { return }
            Task { await self.model.connectNow(reason: "reply notification") }
        }
        MobileReplyNotifier.shared.updateBadge(model.badgeCount)
        // Ask iOS to wake us later; the run itself is the only way a suspended app can learn of
        // a reply, and iOS decides when (and whether) it happens.
        ReplyBackgroundRefresh.schedule()
    }

    /// Leaving the foreground is the moment to book the next background refresh.
    func appDidEnterBackground() {
        MobileReplyNotifier.shared.updateBadge(model.badgeCount)
        ReplyBackgroundRefresh.schedule()
    }

    func reconnect() async {
        guard store.isPaired else {
            isSignInPresented = true
            return
        }
        if store.credentialRestorePending {
            await restoreCredentialIfNeeded()
            return
        }
        isDisconnectedByUser = false
        await syncCredentials()
        // `retryConnection` keeps the open session selected across the reconnect.
        await model.retryConnection()
        await loadBotFaces()
        await loadDevices()
        await model.refreshLatency()
    }

    /// The transport reads credentials at connect time, so they are mirrored here before
    /// every connect; this is also the retry path for a first connect that failed.
    func syncCredentials() async {
        await box.update(host: store.host, source: store.credentialSource)
    }

    /// Ask for this device's access token now, in the background.
    ///
    /// The token lives five minutes. A phone that wakes after a sleep needs a fresh one, and
    /// letting the first request the person makes (opening a chat) be the one that mints it puts
    /// them behind any dead-socket timeout. Warming on foreground mints while the list is already
    /// on screen and the tap is still a moment away.
    func warmCredential() async {
        guard !store.credentialRestorePending, let creds = await box.credentials() else { return }
        let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
        _ = try? await credential.bearer()
    }

    // MARK: - Signing in

    /// Sign in with a username and password instead of a code.
    ///
    /// The record this writes is the same one `pair(code:host:deviceName:)` writes — a `PairedHost`
    /// with its credential in the Keychain — except the credential is an account session under its
    /// own key. Everything after it is unchanged: `box` carries the source, every client asks for a
    /// bearer the same way, and the roster, a conversation and the settings cannot tell the two
    /// apart.
    ///
    /// The password is an argument and a request body. It is not stored on this type, not logged,
    /// and the refusal shown is the host's own `detail` verbatim (`accounts.rs` answers
    /// "incorrect username or password", or a throttle with `retry_after`).
    @discardableResult
    func signIn(host rawHost: String, username: String, password: String) async -> Bool {
        signInNotice = nil
        // One address rule for both apps and both onboarding pages: `host:port`, `http://…` and
        // `https://…`, normalised to an origin, with a sentence for a path, a query or a space.
        let base: URL
        switch HostAddress.origin(from: rawHost) {
        case .success(let normalised):
            base = normalised
        case .failure(let refusal):
            signInNotice = refusal.sentence
            return false
        }
        isSigningIn = true
        defer { isSigningIn = false }
        do {
            // Before the password travels: a wrong address answers with "not a Dunebot host"
            // rather than with the host's "wrong password", which would be a lie about a host that
            // was never reached.
            _ = try await HostProbe(origin: base).check()
            let session = try await AccountSignInClient(origin: base)
                .login(username: username, password: password, label: defaultDeviceName)
            let host = PairedHost(deviceID: session.sessionID,
                                  deviceName: defaultDeviceName,
                                  host: base.host ?? rawHost,
                                  baseURL: base,
                                  platform: "ios",
                                  pairedAt: Date(),
                                  protocolVersion: session.protocolVersion)
            store.save(host: host, session: session)
            store.rememberHost(origin: base)
            iconGeneration += 1
            botFaces = [:]
            botAvatars = [:]
            botFacesError = nil
            devices = []
            devicesError = nil
            isDisconnectedByUser = false
            // This is the host on screen now: its own cache directory, and no picker waiting.
            model.pointCache(at: store.host?.cacheScope ?? host.cacheScope, name: host.displayName)
            isHostChoicePending = false
            connectPrefill = nil
            isAddHostPresented = false
            await syncCredentials()
            Haptics.success()
            isSignInPresented = false
            await model.start()
            await loadBotFaces()
            await loadDevices()
            await model.refreshLatency()
            return true
        } catch {
            signInNotice = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
            Haptics.error()
            return false
        }
    }

    /// A credential was refused as an account session — revoked from the device list, idled out,
    /// or reset. Put the password door back up with the sentence that says why.
    ///
    /// The host's **row stays**, signed out: a revoked session is not an uninstall, and dropping
    /// the record here would put the fresh-install screens back in front of someone who has had
    /// this host for months.
    func signedOut(_ message: String) async {
        if let record = store.host {
            await signOut(notifyHost: false, record: record)
        } else {
            await unpair()
        }
        signInNotice = message
        isSignInPresented = true
    }

    func unpair() async {
        // Signing out of an account tells the host first, best effort: `POST /v1/account/logout`
        // revokes the session row, which is what removes it from the device list. A host that is
        // asleep, a session already expired, or no network must not keep a credential on this phone,
        // so the local clear happens either way. A device pairing has no equivalent route.
        if let host = store.host,
           let account = store.credentialSource?.account {
            await AccountSignInClient(origin: host.baseURL).logout(account)
        }
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        // The banners' pictures belong to the host that just went away.
        MobileFaceCache.invalidateAll()
        await model.stop()
        // The *row* goes here ("Unpair this phone" is the owner saying they are done); the other
        // saved hosts are untouched. Signing out is the verb that keeps it.
        store.clear()
        await box.update(host: nil, source: nil)
        DeviceKey.forget()
        devices = []
        devicesError = nil
        isHostChoicePending = store.hosts.filter { store.hasCredential($0) }.count > 1
    }

    // MARK: - Several hosts

    /// Open one saved host — the picker's tap, and the tap on a host in Settings.
    ///
    /// A **credential switch**: the phone stops presenting the old host's credential and starts
    /// presenting this one's, which it already holds, and the cache is re-pointed at that host's
    /// directory. Nothing is revoked on either host, so switching back costs no password.
    ///
    /// A row with no credential — signed out — is not a connection: it opens the connect page with
    /// the address it already knows, which is the fix that row needs.
    @discardableResult
    func activate(_ row: SavedHostRow) async -> Bool {
        isHostChoicePending = false
        guard let record = store.hosts.first(where: { $0.baseURL.absoluteString == row.origin }) else {
            connect(to: row)
            return false
        }
        guard store.hasCredential(record) else {
            connect(to: row)
            return false
        }
        if store.host?.baseURL.absoluteString == record.baseURL.absoluteString {
            await reconnect()
            return model.connection.isLive
        }
        // Stop the old host's socket before the credential underneath it changes: a live socket
        // still presenting host A while the phone says host B is the one thing this must not do.
        await model.stop()
        store.activate(record)
        model.pointCache(at: record.cacheScope, name: record.displayName)
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        devices = []
        devicesError = nil
        isDisconnectedByUser = false
        await syncCredentials()
        guard !store.credentialRestorePending else {
            scheduleCredentialRestore()
            return false
        }
        Haptics.selection()
        await model.start()
        await loadBotFaces()
        await loadDevices()
        await model.refreshLatency()
        return model.connection.isLive
    }

    /// Sign one saved host out: its credential goes, its row stays.
    func signOutSavedHost(_ row: SavedHostRow) async {
        guard let record = store.hosts.first(where: { $0.baseURL.absoluteString == row.origin }) else { return }
        if store.host?.baseURL.absoluteString == record.baseURL.absoluteString {
            // The one on screen: the full sign-out, which also tells the host and drops the socket.
            await signOut(notifyHost: true, record: record)
            return
        }
        if let account = store.credential(for: record)?.account {
            // Best effort, same posture as `unpair`: the row is what is left either way.
            await AccountSignInClient(origin: record.baseURL).logout(account)
        }
        store.signOut(record)
        Haptics.selection()
    }

    /// Rename a saved host: the row, the chip and this app's own name for the open host.
    ///
    /// The label is all that changes — the credential, the cache and the connection are keyed by the
    /// origin, so nothing is signed out and nothing re-pairs.
    func renameSavedHost(_ row: SavedHostRow, to newName: String) {
        guard let record = store.hosts.first(where: { $0.baseURL.absoluteString == row.origin }) else { return }
        store.rename(record, to: newName)
        if store.host?.baseURL.absoluteString == row.origin, let renamed = store.host {
            model.nameHost(renamed.displayName)
        }
        Haptics.selection()
    }

    /// Forget a saved host outright: row and credential.
    func forgetSavedHost(_ row: SavedHostRow) {
        guard let record = store.hosts.first(where: { $0.baseURL.absoluteString == row.origin }) else { return }
        if store.host?.baseURL.absoluteString == record.baseURL.absoluteString {
            Task { await unpair() }
            return
        }
        store.forget(record)
        isHostChoicePending = store.hosts.filter { store.hasCredential($0) }.count > 1
    }

    /// Settings → Connection → **Add a host**: the connect page, on its own.
    func addHost() {
        connectPrefill = nil
        isAddHostPresented = true
    }

    /// Open the connect page for a known address: a signed-out row, or "Add another host".
    func connect(to row: SavedHostRow?) {
        connectPrefill = row
        isAddHostPresented = true
        isHostChoicePending = false
        isSignInPresented = false
    }

    /// Sign out of the host on screen, keeping its row.
    ///
    /// The same best-effort `POST /v1/account/logout` as `unpair`, then the local forget — the
    /// difference is exactly one call: `store.signOut` keeps the row, `store.clear` removes it.
    private func signOut(notifyHost: Bool, record: PairedHost) async {
        if notifyHost, let account = store.credential(for: record)?.account {
            await AccountSignInClient(origin: record.baseURL).logout(account)
        }
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        MobileFaceCache.invalidateAll()
        await model.stop()
        store.signOut(record)
        await box.update(host: nil, source: nil)
        devices = []
        devicesError = nil
        isHostChoicePending = store.hosts.filter { store.hasCredential($0) }.count > 1
    }

    /// Drop the socket but keep the pairing: the refresh token stays on this phone, so
    /// `reconnect()` can bring the same host back without another QR code.
    ///
    /// No settings row calls this any more (2026-12-01): the phone's Connection pane carries the same
    /// three actions as the Mac's, and Disconnect is none of them — the wire redials by itself and the
    /// banner's Retry is the reconnect. It is kept because "stop trying, keep the credential" is still
    /// a state the app can be asked to be in, and `reconnect()` is its way back.
    func disconnect() async {
        isDisconnectedByUser = true
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        await model.stop()
    }

    func dismissSignInNotice() {
        signInNotice = nil
    }

    // MARK: - Devices

    func loadDevices() async {
        guard let host = store.host, let source = store.credentialSource else {
            devices = []
            devicesError = "Cannot load devices: this phone is not signed in."
            return
        }
        devicesLoading = true
        devicesError = nil
        // A fresh read of the host's list retires every refusal the last one produced: they were
        // about rows as they stood then.
        removeErrors = [:]
        defer { devicesLoading = false }
        do {
            let fetched: [PairedDevice]
            switch source {
            case .device(let pair):
                // **Assign, never merge.** The host's answer is the whole list. A pane that merged
                // its rows kept devices the host had forgotten — eleven on the phone, four on the
                // host — and then every Remove pressed a row that no longer existed anywhere.
                fetched = try await bridge.devices(for: host, refreshToken: pair.refreshToken)
            case .account(let account):
                // A signed-in phone has no `devices` row; the host's device list is the sessions
                // list, which holds both kinds (`docs/ACCOUNTS.md` §2). One list in Settings.
                fetched = try await AccountSignInClient(origin: host.baseURL)
                    .sessions(account)
                    .map { row in
                        PairedDevice(deviceID: row.sessionID,
                                     name: row.name,
                                     platform: row.paired ? "paired device" : "account sign-in",
                                     createdAt: row.createdAt,
                                     lastSeenAt: row.lastUsedAt,
                                     revoked: row.revokedAt != nil || !row.live)
                    }
            }
            guard store.host == host, store.credentialSource == source else { return }
            devices = fetched
        } catch {
            guard store.host == host, store.credentialSource == source else { return }
            // Keep the last list: a stale device list beats an empty one with a scary
            // error, and Settings shows the error above it.
            devicesError = message(for: error)
        }
    }

    func revoke(_ device: PairedDevice) async {
        guard !cleaningOtherDevices else { return }
        guard let host = store.host, let source = store.credentialSource else {
            devicesError = "Cannot revoke the device: this phone is not signed in."
            return
        }
        devicesError = nil
        do {
            switch source {
            case .device(let pair):
                try await bridge.revoke(deviceID: device.deviceID, on: host, refreshToken: pair.refreshToken)
            case .account(let account):
                // The sessions route revokes a paired device and a password session alike; it is
                // the same row a pairing code writes (`accounts::record_paired_session`).
                try await AccountSignInClient(origin: host.baseURL)
                    .revoke(sessionID: device.deviceID, account: account)
            }
            if let index = devices.firstIndex(where: { $0.deviceID == device.deviceID }) {
                devices[index].revoked = true
            }
            Haptics.success()
            if device.deviceID == host.deviceID {
                // Revoking the phone you are holding ends its own session: drop the
                // credentials rather than pretending the next request will work, and say why the
                // password door is back up.
                let account = source.account != nil
                await unpair()
                if account {
                    signInNotice = HostCredential.reSignInMessage
                    isSignInPresented = true
                }
            }
        } catch {
            devicesError = message(for: error)
            Haptics.error()
        }
    }

    /// Forget a revoked device — the second step, after Revoke.
    ///
    /// Both kinds of row go to the host now: a paired device to `DELETE /v1/devices/{id}/revoked`,
    /// a signed-in phone to the sessions twin of that route. This used to refuse locally for an
    /// account ("there is nothing to remove"), which was true only because the host had no route —
    /// so the row stayed for ever and the button was a lie.
    ///
    /// A refusal is printed beside the row and the row stays: the list is the host's, and only its
    /// answer may change it. After a success the list is re-read, not edited.
    func removeRevoked(_ device: PairedDevice) async {
        guard !removingDevice && !cleaningOtherDevices else { return }
        guard let host = store.host, let source = store.credentialSource else {
            devicesError = "Cannot remove the device: this phone is not signed in."
            return
        }
        removingDevice = true
        removeErrors[device.deviceID] = nil
        defer { removingDevice = false }
        do {
            switch source {
            case .device(let pair):
                try await bridge.removeRevoked(deviceID: device.deviceID, on: host,
                                               refreshToken: pair.refreshToken)
            case .account(let account):
                try await AccountSignInClient(origin: host.baseURL)
                    .purge(sessionID: device.deviceID, account: account)
            }
            Haptics.success()
            await loadDevices()
            if let error = devicesError {
                devicesError = "Device removed, but the list could not refresh: \(error)"
            }
        } catch {
            removeErrors[device.deviceID] = message(for: error)
            Haptics.error()
        }
    }

    /// Use the existing authenticated routes. Every target is revoked before removal; an
    /// already revoked record goes straight to removal. Failed targets remain visible for retry.
    func revokeAndRemoveOtherDevices() async {
        guard !cleaningOtherDevices, !removingDevice,
              let host = store.host, let source = store.credentialSource else { return }
        cleaningOtherDevices = true
        deviceCleanupSummary = nil
        defer { cleaningOtherDevices = false }
        await loadDevices()
        guard store.host == host, store.credentialSource == source, devicesError == nil else { return }
        let sameContext = { self.store.host == host && self.store.credentialSource == source }
        do {
            let result = try await OtherDeviceCleanup.run(
                devices: devices.map { .init(id: $0.deviceID, revoked: $0.revoked) },
                keeping: source.identity, isCurrentContext: sameContext,
                revoke: { id in
                    switch source {
                    case .device(let pair):
                        try await self.bridge.revoke(deviceID: id, on: host, refreshToken: pair.refreshToken)
                    case .account(let account):
                        try await AccountSignInClient(origin: host.baseURL).revoke(sessionID: id, account: account)
                    }
                }, remove: { id in
                    switch source {
                    case .device(let pair):
                        try await self.bridge.removeRevoked(deviceID: id, on: host, refreshToken: pair.refreshToken)
                    case .account(let account):
                        try await AccountSignInClient(origin: host.baseURL).purge(sessionID: id, account: account)
                    }
                })
            guard sameContext() else { return }
            await loadDevices()
            guard sameContext() else { return }
            removeErrors = result.failed
            deviceCleanupSummary = "Removed \(result.removed.count) other \(result.removed.count == 1 ? "device" : "devices")."
                + (result.failed.isEmpty ? "" : " \(result.failed.count) could not be removed; retry after reviewing the errors.")
            if result.failed.isEmpty { Haptics.success() } else { Haptics.error() }
        } catch {
            if sameContext() { devicesError = message(for: error); Haptics.error() }
        }
    }

    // MARK: - Errors

    private func message(for error: Error) -> String {
        (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
    }

    // MARK: - Previews

    /// A fully paired, network-free environment. Screens preview against this and call
    /// `start()` in a `.task`, exactly as the app does.
    static func preview(paired: Bool = true,
                        scenario: PreviewHostClient.Scenario = .sessions) -> AppEnvironment {
        AppEnvironment(client: PreviewHostClient(scenario: scenario),
                       store: HostStore.preview(paired: paired),
                       bridge: PreviewBridgeService())
    }

    /// How a card finds its page: the paired host, this device, and the refresh token that mints a
    /// card session. Nil-safe on purpose — an unpaired phone draws a note, not a broken webview.
    @MainActor
    func genUICards(for bot: String) -> GenUICardsResolver {
        guard let host = store.host, let source = store.credentialSource,
              let origin = URLComponents(url: host.baseURL, resolvingAgainstBaseURL: false)?.url else {
            return .unavailable
        }
        let cards = GenUICards(origin: origin, source: source)
        return GenUICardsResolver(bot: bot,
                                  url: { block in
                                      let palette = await MainActor.run { GenUIPalette.current }
                                      guard let session = await cards.session(for: bot) else { return nil }
                                      return cards.cardURL(bot: bot, block: block,
                                                           session: session, palette: palette)
                                  },
                                  palette: { GenUIPalette.current })
    }

}
