import Foundation
import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI
#if canImport(UIKit)
import UIKit
#endif

/// The app's single owner of state: one `AppModel` (what the user sees) over one
/// `GatewayClient` (the wire), plus the pairing/device surface the shared model
/// deliberately does not cover.
///
/// The transport factory is built here because the socket URL is not a constant: every
/// connection (and every reconnect) has to exchange the device's refresh token for a
/// fresh 30-second ticket, so the closure reads the current credentials from
/// `CredentialBox` and asks `BridgeService` for the URL at connect time.
@MainActor
final class AppEnvironment: ObservableObject {

    let model: AppModel
    let store: HostStore
    /// The shared Bot Computer (one desktop for every bot on the host). A value type whose
    /// endpoint closure mints a ticket per request, so it survives a re-pair and a reconnect.
    let computer: BotComputerClient
    /// The bot's workspace: the list of documents and the bytes of one.
    let workspace: WorkspaceClient
    /// The build on this phone against the published one. It is its own `ObservableObject` rather
    /// than state on the environment, because the card and the Settings row both observe it directly
    /// and neither should redraw this whole object when a feed answer arrives. Built in `init`, for
    /// the same reason `HostStore` is: a property default would be evaluated outside the main actor.
    let updates: UpdateChecker

    // MARK: Pairing

    @Published var isPairingPresented = false
    /// A `dunebot://pair?…` link waiting for the pairing sheet: set by a system-camera scan of an
    /// invite QR, absorbed (with its host-confirmation dialog) the next time the sheet is built.
    @Published var pendingPairingLink: String?
    @Published private(set) var isPairing = false
    @Published private(set) var pairingError: String?

    /// The username + password sheet. The other door into a host, reachable from `PairingSheet`
    /// ("Sign in instead") and from a phone with no host at all.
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
    init(client: GatewayClientProtocol? = nil,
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
        let resolvedClient: GatewayClientProtocol
        if let client {
            resolvedClient = client
        } else {
            resolvedClient = GatewayClient(
                makeTransport: { [box, bridge] in
                    guard let creds = await box.credentials() else {
                        throw BridgeError.noHost
                    }
                    let url = try await bridge.websocketURL(for: creds.host, source: creds.source)
                    return GatewayTransport(urlProvider: { url }).bridge()
                },
                // The one pointer both devices share, read/written over the bridge's HTTP surface
                // with this device's access token — one credential for the host, refreshed in
                // place, resolved per request because the paired host can change; a failure just
                // means this phone uses its local cache.
                sessionPointer: BridgeBotSessionPointer(endpoint: {
                    guard let creds = await box.credentials() else { throw BridgeError.noHost }
                    let credential = await credentials.credential(origin: creds.host.baseURL, source: creds.source)
                    return (creds.host.baseURL, try await credential.bearer())
                }))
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
            self.model.pointCache(at: open.baseURL.absoluteString)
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

    var isPaired: Bool { store.host != nil }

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
        store.isPaired ? model.connection : .idle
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
        guard let data = UserDefaults.standard.data(forKey: botFaceCacheKey(host.host)) else { return [:] }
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
        UserDefaults.standard.set(data, forKey: Self.botFaceCacheKey(host.host))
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
    /// (`duned/src/voice.rs::device_from_ticket`), which is the only place a ticket is a bearer.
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
        isDisconnectedByUser = false
        await model.start()
        await loadBotFaces()
        await loadDevices()
        await model.refreshLatency()
    }

    // MARK: - Notifications

    /// A bot the user asked to read by tapping a banner. The bots tab watches this, pushes the
    /// conversation and clears it: a tap is an event, not a setting.
    @Published var botToOpenRequest: String?

    /// Banners and the app-icon badge. Wired once, at launch, because the model's sink is what
    /// fires when a *reply* arrives while the app is running — and iOS needs it in place before
    /// the first refresh lands.
    func startReplyNotifications() {
        MobileReplyNotifier.shared.onGraphite = { [weak self] botID in
            guard let self else { return }
            self.botToOpenRequest = botID
        }
        MobileReplyNotifier.shared.requestAuthorizationIfNeeded()
        MobileReplyNotifier.shared.refreshAuthorization()
        model.replyNotificationSink = { note in
            MobileReplyNotifier.shared.post(note)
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
            isPairingPresented = true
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

    // MARK: - Pairing

    /// Redeem a code and, on success, pair, connect and load the device list.
    @discardableResult
    func pair(code rawCode: String, host rawHost: String, deviceName: String) async -> Bool {
        guard let code = PairingPayload.normalizeCode(rawCode) else {
            pairingError = "Enter the code shown on the host (digits only)."
            return false
        }
        let host = rawHost.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty else {
            pairingError = "Enter the host this phone should talk to."
            return false
        }

        isPairing = true
        pairingError = nil
        defer { isPairing = false }

        do {
            let claim = try await bridge.claim(code: code,
                                               host: host,
                                               deviceName: deviceName.isEmpty ? defaultDeviceName : deviceName)
            store.save(host: claim.host, refreshToken: claim.refreshToken)
            store.rememberHost(origin: claim.host.baseURL)
            iconGeneration += 1
            botFaces = [:]
            botAvatars = [:]
            botFacesError = nil
            await box.update(host: store.host, source: store.credentialSource)
            Haptics.success()
            isDisconnectedByUser = false
            await model.start()
            await loadBotFaces()
            await loadDevices()
            await model.refreshLatency()
            return true
        } catch {
            pairingError = message(for: error)
            Haptics.error()
            return false
        }
    }

    /// Connect with an address and a token instead of a code.
    ///
    /// The second source for the same record `pair(code:host:deviceName:)` creates: a `PairedHost`
    /// in `HostStore` over the Keychain's refresh token. It exists so a server that prints no code —
    /// a container found on the local network — is reachable from this phone at all; the code path
    /// itself is untouched.
    ///
    /// The caller has already had the address checked against `/v1/health` by
    /// `ServerConnectModel.validated()`, which is why the only checks left here are the ones
    /// `PairedHost` itself insists on. The protocol version the health answer carried is recorded on
    /// the pairing, so About can print a real number.
    ///
    /// Returns `false` with `pairingError` set when the address is unusable or the token is empty.
    @discardableResult
    func connectManually(address rawAddress: String,
                         deviceID rawDeviceID: String,
                         token rawToken: String,
                         protocolVersion: Int = 0) async -> Bool {
        guard let base = PairedHost.baseURL(fromHost: rawAddress) else {
            pairingError = "That address cannot be used. Use https://name.ts.net, or 127.0.0.1:8788 for this machine."
            return false
        }
        let token = rawToken.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !token.isEmpty else {
            pairingError = "Paste the device token from the server."
            return false
        }
        let deviceID = rawDeviceID.trimmingCharacters(in: .whitespacesAndNewlines)
        let host = PairedHost(deviceID: deviceID,
                              deviceName: defaultDeviceName,
                              host: base.host ?? rawAddress,
                              baseURL: base,
                              platform: "ios",
                              pairedAt: Date(),
                              protocolVersion: protocolVersion)

        isPairing = true
        pairingError = nil
        defer { isPairing = false }

        store.save(host: host, refreshToken: token)
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        await box.update(host: store.host, source: store.credentialSource)
        Haptics.success()
        isDisconnectedByUser = false
        await model.start()
        await loadBotFaces()
        await loadDevices()
        await model.refreshLatency()
        return true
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
            model.pointCache(at: base.absoluteString, name: host.displayName)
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
        model.pointCache(at: record.baseURL.absoluteString, name: record.displayName)
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        devices = []
        devicesError = nil
        isDisconnectedByUser = false
        await syncCredentials()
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
    /// `reconnect()` can bring the same host back without another QR code. Settings offers
    /// this next to *Re-pair*, which is the action that replaces the credentials.
    func disconnect() async {
        isDisconnectedByUser = true
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        await model.stop()
    }

    func dismissPairingError() {
        pairingError = nil
    }

    func dismissSignInNotice() {
        signInNotice = nil
    }

    // MARK: - Devices

    func loadDevices() async {
        guard let host = store.host, let source = store.credentialSource else {
            devices = []
            devicesError = "Cannot load devices: this phone is not paired."
            return
        }
        devicesLoading = true
        devicesError = nil
        defer { devicesLoading = false }
        do {
            switch source {
            case .device(let pair):
                devices = try await bridge.devices(for: host, refreshToken: pair.refreshToken)
            case .account(let account):
                // A signed-in phone has no `devices` row; the host's device list is the sessions
                // list, which holds both kinds (`docs/ACCOUNTS.md` §2). One list in Settings.
                devices = try await AccountSignInClient(origin: host.baseURL)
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
        } catch {
            // Keep the last list: a stale device list beats an empty one with a scary
            // error, and Settings shows the error above it.
            devicesError = message(for: error)
        }
    }

    func revoke(_ device: PairedDevice) async {
        guard let host = store.host, let source = store.credentialSource else {
            devicesError = "Cannot revoke the device: this phone is not paired."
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

    func removeRevoked(_ device: PairedDevice) async {
        guard !removingDevice else { return }
        guard let current = devices.first(where: { $0.deviceID == device.deviceID }), current.revoked else {
            devicesError = "Only revoked devices can be removed. Refresh the list and try again."
            return
        }
        guard let host = store.host, let source = store.credentialSource else {
            devicesError = "Cannot remove the device: this phone is not paired."
            return
        }
        guard case .device(let pair) = source else {
            // `DELETE /v1/account/sessions/{id}/revoked` does not exist: a revoked session is a
            // tombstone the sessions list already shows, not a row to purge.
            devicesError = "A revoked sign-in stays in the host's list; there is nothing to remove."
            return
        }
        removingDevice = true
        defer { removingDevice = false }
        devicesError = nil
        do {
            try await bridge.removeRevoked(deviceID: current.deviceID, on: host, refreshToken: pair.refreshToken)
            await loadDevices()
            if let error = devicesError {
                devicesError = "Device removed, but the list could not refresh: \(error)"
            }
            Haptics.success()
        } catch {
            devicesError = "Could not remove \(current.name): \(message(for: error))"
            Haptics.error()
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
                        scenario: PreviewGatewayClient.Scenario = .sessions) -> AppEnvironment {
        AppEnvironment(client: PreviewGatewayClient(scenario: scenario),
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
