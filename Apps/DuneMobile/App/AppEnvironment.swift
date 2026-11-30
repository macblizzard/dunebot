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
                    guard let credentials = await box.credentials() else {
                        throw BridgeError.noHost
                    }
                    let url = try await bridge.websocketURL(for: credentials.host,
                                                            refreshToken: credentials.token)
                    return GatewayTransport(urlProvider: { url }).bridge()
                },
                // The one pointer both devices share, read/written over the bridge's HTTP surface
                // with this device's access token — one credential for the host, refreshed in
                // place, resolved per request because the paired host can change; a failure just
                // means this phone uses its local cache.
                sessionPointer: BridgeBotSessionPointer(endpoint: {
                    guard let creds = await box.credentials() else { throw BridgeError.noHost }
                    let credential = await credentials.credential(origin: creds.host.baseURL,
                                                                  pair: .init(deviceID: creds.host.deviceID,
                                                                              refreshToken: creds.token))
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
            let credential = await credentials.credential(origin: creds.host.baseURL,
                                                          pair: .init(deviceID: creds.host.deviceID,
                                                                      refreshToken: creds.token))
            return (creds.host.baseURL, try await credential.bearer())
        })
        // Faces before the wire: the icons are the bot list's own look, and waiting for a round
        // trip meant every launch greeted the user with initials for a second or two.
        self.botFaces = Self.cachedBotFaces(host: store.host)
        // Same credential as the icon and preview calls: the access token from the one credential
        // this environment keeps per host, resolved against whatever host is paired right now.
        self.computer = BotComputerClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL,
                                                          pair: .init(deviceID: creds.host.deviceID,
                                                                      refreshToken: creds.token))
            return (creds.host.baseURL, try await credential.bearer())
        })
        self.workspace = WorkspaceClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL,
                                                          pair: .init(deviceID: creds.host.deviceID,
                                                                      refreshToken: creds.token))
            return (creds.host.baseURL, try await credential.bearer())
        })
        // The log, saved where it can be read: a plain bearer POST, never the relay socket, so a
        // streaming conversation cannot stand in front of it.
        self.model.clientLogUploader = ClientLogUploadClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL,
                                                          pair: .init(deviceID: creds.host.deviceID,
                                                                      refreshToken: creds.token))
            return (creds.host.baseURL, try await credential.bearer())
        })
        // Attachment bytes: the PDF, Word file or spreadsheet a bubble names, fetched over the same
        // `GET /v1/attachments/{profile}/{name}` route and the same device access token the pictures
        // already travel on.
        self.model.attachmentClient = AttachmentFileClient(endpoint: {
            guard let creds = await box.credentials() else { throw BridgeError.noHost }
            let credential = await credentials.credential(origin: creds.host.baseURL,
                                                          pair: .init(deviceID: creds.host.deviceID,
                                                                      refreshToken: creds.token))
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
            let credential = await credentials.credential(origin: creds.host.baseURL,
                                                          pair: .init(deviceID: creds.host.deviceID,
                                                                      refreshToken: creds.token))
            return HostEndpoint(baseURL: creds.host.baseURL, credential: credential)
        }, origin: {
            (await box.credentials())?.host.baseURL
        })
        self.updates = UpdateChecker()
    }

    // MARK: - Derived

    /// The display name of the paired host; "dunebot" until something is paired, which is
    /// what the connection banner says while unpaired.
    var hostLabel: String {
        store.host?.host ?? model.hostName
    }

    var isPaired: Bool { store.host != nil }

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
        guard let host = store.host, let token = store.refreshToken else { throw BridgeError.noHost }
        return (host, BotIconService(baseURL: host.baseURL, freshBearer: {
            try await BotIconService.bearer(baseURL: host.baseURL, deviceID: host.deviceID, refreshToken: token)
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
        guard store.isPaired, store.host != nil, store.refreshToken != nil, !isDisconnectedByUser else {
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
        guard let host = store.host, let token = store.refreshToken else { return .unavailable }
        let service = VoiceService(baseURL: host.baseURL, freshTicket: {
            try await BotIconService.mintTicket(baseURL: host.baseURL,
                                                deviceID: host.deviceID,
                                                refreshToken: token)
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
        guard store.isPaired else { return }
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
        await box.update(host: store.host, token: store.refreshToken)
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
            iconGeneration += 1
            botFaces = [:]
            botAvatars = [:]
            botFacesError = nil
            await box.update(host: claim.host, token: claim.refreshToken)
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
        await box.update(host: host, token: token)
        Haptics.success()
        isDisconnectedByUser = false
        await model.start()
        await loadBotFaces()
        await loadDevices()
        await model.refreshLatency()
        return true
    }

    func unpair() async {
        iconGeneration += 1
        botFaces = [:]
        botAvatars = [:]
        botFacesError = nil
        // The banners' pictures belong to the host that just went away.
        MobileFaceCache.invalidateAll()
        await model.stop()
        store.clear()
        await box.update(host: nil, token: nil)
        DeviceKey.forget()
        devices = []
        devicesError = nil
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

    // MARK: - Devices

    func loadDevices() async {
        guard let host = store.host, let token = store.refreshToken else {
            devices = []
            devicesError = "Cannot load devices: this phone is not paired."
            return
        }
        devicesLoading = true
        devicesError = nil
        defer { devicesLoading = false }
        do {
            devices = try await bridge.devices(for: host, refreshToken: token)
        } catch {
            // Keep the last list: a stale device list beats an empty one with a scary
            // error, and Settings shows the error above it.
            devicesError = message(for: error)
        }
    }

    func revoke(_ device: PairedDevice) async {
        guard let host = store.host, let token = store.refreshToken else {
            devicesError = "Cannot revoke the device: this phone is not paired."
            return
        }
        devicesError = nil
        do {
            try await bridge.revoke(deviceID: device.deviceID, on: host, refreshToken: token)
            if let index = devices.firstIndex(where: { $0.deviceID == device.deviceID }) {
                devices[index].revoked = true
            }
            Haptics.success()
            if device.deviceID == host.deviceID {
                // Revoking the phone you are holding ends its own session: drop the
                // credentials rather than pretending the next request will work.
                await unpair()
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
        guard let host = store.host, let token = store.refreshToken else {
            devicesError = "Cannot remove the device: this phone is not paired."
            return
        }
        removingDevice = true
        defer { removingDevice = false }
        devicesError = nil
        do {
            try await bridge.removeRevoked(deviceID: current.deviceID, on: host, refreshToken: token)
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
        guard let host = store.host, let token = store.refreshToken, !token.isEmpty,
              let origin = URLComponents(url: host.baseURL, resolvingAgainstBaseURL: false)?.url else {
            return .unavailable
        }
        let cards = GenUICards(origin: origin, deviceID: host.deviceID, refreshToken: token)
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
