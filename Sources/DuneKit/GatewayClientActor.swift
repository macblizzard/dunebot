import Foundation

/// Everything the protocol core can fail with.
///
/// Deliberately typed instead of `NSError`-ish: the UI has to distinguish "the backend answered no"
/// (show the message) from "we never heard back" (offer retry) from "the socket died" (reconnect),
/// and a rewind that the gateway refused on purpose must be able to ask for confirmation.
public enum GatewayError: Error, Sendable, Equatable, LocalizedError {
    /// No connection: the socket is down and a reconnect has not finished yet.
    case notConnected
    /// The first frame (`gateway.ready`) never arrived.
    case handshakeTimedOut
    /// A call got no response frame in time. Never reported as an empty result — a silent
    /// `session.list` on a cold profile is a timeout, not "you have no sessions"
    /// (`fixtures/NOTES.md` §4).
    case timeout(method: String, seconds: TimeInterval)
    case transportClosed(String)
    /// A JSON-RPC error frame from the backend (`-32601`, `4009`, `4028`, …).
    case rpc(RPCError)
    /// The frame was not shaped like the contractual result for that method.
    case malformedResponse(method: String)
    /// `prompt.submit` refused the cut: it would erase the whole transcript (`4028`).
    case needsEmptyTranscriptConfirmation(String)
    /// `prompt.submit` refused the cut: it would archive later user turns (`4033`).
    case needsDeepCutConfirmation(String)
    case cancelled

    /// The backend's own error, when there was one — for matching Dunebot' 4009/4029 family.
    public var rpcError: RPCError? {
        if case .rpc(let error) = self { return error }
        return nil
    }

    public var message: String {
        switch self {
        case .notConnected: return "not connected"
        case .handshakeTimedOut: return "the gateway did not send gateway.ready"
        case .timeout(let method, let seconds): return "\(method) timed out after \(Int(seconds))s"
        case .transportClosed(let reason): return reason
        case .rpc(let error): return error.message
        case .malformedResponse(let method): return "\(method) returned an unexpected result"
        case .needsEmptyTranscriptConfirmation(let message): return message
        case .needsDeepCutConfirmation(let message): return message
        case .cancelled: return "cancelled"
        }
    }

    /// Without this conformance every failure surfaced to the user as the NSError bridge text
    /// — `The operation couldn't be completed. (DuneKit.GatewayError error 2.)` — which says
    /// nothing about what the gateway actually answered. `message` already carries the backend's
    /// own wording, so the UI shows that instead.
    public var errorDescription: String? { message }
}

/// The production client.
///
/// One actor owns one connection at a time. It correlates JSON-RPC ids, bounds every call with a
/// timeout, performs the mandatory `gateway.ready` → `client.capabilities` handshake, unwraps the
/// `method:"event"` envelope, routes server→client requests (or refuses them with `-32601` so the
/// agent fails in one round trip), and re-attaches after a drop so no approval card or half-written
/// turn is lost.
public actor GatewayClient: GatewayClientProtocol {

    // MARK: - Tuning

    /// How long an open socket may carry no frame at all before the client asks it something.
    ///
    /// The gateway relays one socket between the phone and the host with no application traffic on
    /// it at all when nobody is typing: `client.capabilities` at the handshake, then silence. In
    /// the owner's log a socket that lived through such a silence was closed at 14 m 32 s, 14 m 42 s
    /// and 15 m 15 s — two devices, three sockets, one ~15-minute ceiling — and the relay recorded
    /// every one as an abnormal termination (`client read error: … Connection reset without closing
    /// handshake`), not as a close either endpoint asked for. Fifteen minutes is the classic idle
    /// cutoff of a proxy or a NAT, and the hop in front of `duned` (`tailscale serve`) is not ours
    /// to configure; a question every four minutes is. `ping` is the gateway's cheapest method — it
    /// answers `{"pong": true}` without touching the session database — so a keepalive costs four
    /// bytes a minute and removes the idle window entirely.
    ///
    /// Four minutes, not sixty seconds: anything under the ~15-minute cutoff stops the close, and
    /// the point is to be invisible on a phone's battery and data, not to poll the host.
    public static let keepaliveInterval: TimeInterval = 240

    public struct Timeouts: Sendable, Equatable {
        /// How long one `session.resume` may take before the client stops waiting for it.
        ///
        /// Named, and never zero: this call carries a whole transcript — measured 6.2 s and
        /// 7.5 MiB for the owner's 6,778-row Bot Chat on an idle host, more under load — so a
        /// short timer would abort a resume that was going to answer. The pane does not wait this
        /// long in silence: `AppModel.openDeadline` puts a sentence and a Retry over the cached
        /// rows at 12 s while this call keeps running.
        public static let resumeTimeout: TimeInterval = 120

        /// Every ordinary call. `session.list` and `session.resume` can be slow on a cold profile,
        /// which is why they are separate — 60 s of silence from `session.list` was observed on a
        /// real gateway, so the ceiling has to be generous but finite.
        public var call: TimeInterval
        public var sessionList: TimeInterval
        public var sessionResume: TimeInterval
        public var handshake: TimeInterval
        /// `session.compress` is a real model turn on the host (write a summary of the session) and
        /// the host budgets it to `compression.context_total_ceiling_seconds` (600 s by default). A
        /// 120 s client ceiling cut that turn off mid-summary and reported "session.compress timed
        /// out after 120s" on a 218k-token bot, so this is the host's ceiling plus a margin.
        public var compress: TimeInterval

        public init(call: TimeInterval = 30,
                    sessionList: TimeInterval = 120,
                    sessionResume: TimeInterval = Timeouts.resumeTimeout,
                    handshake: TimeInterval = 20,
                    compress: TimeInterval = 660) {
            self.call = call
            self.sessionList = sessionList
            self.sessionResume = sessionResume
            self.handshake = handshake
            self.compress = compress
        }
    }

    public struct ReconnectPolicy: Sendable, Equatable {
        public var enabled: Bool
        public var maxAttempts: Int
        public var initialDelay: TimeInterval
        public var multiplier: Double
        public var maxDelay: TimeInterval

        public init(enabled: Bool = true,
                    maxAttempts: Int = 5,
                    initialDelay: TimeInterval = 0.5,
                    multiplier: Double = 2,
                    maxDelay: TimeInterval = 30) {
            self.enabled = enabled
            self.maxAttempts = maxAttempts
            self.initialDelay = initialDelay
            self.multiplier = multiplier
            self.maxDelay = maxDelay
        }

        public static let disabled = ReconnectPolicy(enabled: false, maxAttempts: 0)
    }

    /// Builds a *fresh* transport per connection. A bridge carries one `AsyncStream`; reusing it
    /// after a drop delivers nothing, so reconnects must mint a new one (new socket, new URL
    /// ticket in the real app).
    public typealias TransportFactory = @Sendable () async throws -> TransportBridge

    /// Server→client request methods this client can surface to the UI. Everything else is answered
    /// `-32601` immediately — the backend's `server_requests.send` treats an error response as "the
    /// renderer cannot do this" and the tool fails fast instead of waiting out clarify's 300 s.
    public static let answerableServerRequests: Set<String> = [
        "approval", "clarify", "sudo", "secret", "vault.code", "terminal.read",
    ]

    // MARK: - Identity of a connection

    private struct PendingCall {
        let method: String
        let signal: OneShotSignal<JSONValue?>
    }

    /// Where a session's replay watermark came from. A `seq` is only comparable inside one server
    /// process, so the epoch travels with it — comparing a stale watermark against a restarted
    /// backend silently returns nothing (`event_replay.py`).
    private struct Watermark {
        let seq: Int
        let epoch: String?
    }

    private let makeTransport: TransportFactory
    /// The bridge-owned answer to "which stored session is this bot's conversation". `nil` for a
    /// client with no bridge credentials; every read then answers `nil` and every publish is a
    /// no-op, which is exactly the pre-sync behaviour.
    private let sessionPointer: BotSessionPointerStore?
    private let timeouts: Timeouts
    private let policy: ReconnectPolicy
    private let stateBox = TransportStateBox()
    private nonisolated let eventHub = ClientEventHub()

    /// Each read registers a fresh, independent, bounded live subscription. Cancelling one
    /// observer never finishes another subscription or the transport's event pump.
    public nonisolated var events: AsyncStream<ClientEvent> { eventHub.subscribe() }

    // MARK: - Mutable connection state

    private var transport: TransportBridge?
    private var pump: Task<Void, Never>?
    private var connectionGeneration = 0
    private var connectTask: Task<Void, Error>?
    private var reconnectTask: Task<Void, Never>?
    private var reconnectGeneration = 0
    private var isIntentionalDisconnect = false
    /// The idle keepalive, alive only while a socket is open (see `keepaliveInterval`).
    private var keepaliveTask: Task<Void, Never>?
    /// When a frame last crossed this connection in either direction. A keepalive tick that finds
    /// this fresh says nothing: a socket carrying a streaming turn is not idle.
    private var lastTrafficAt = Date()

    private var sawReady = false
    private var readySignal: OneShotSignal<Void>?
    private var replayEpoch: String?
    private var advertised: Set<String> = []

    private var nextRequestIDSuffix: Int64 = 0
    private var pending: [RPCID: PendingCall] = [:]
    private var openServerRequests: [ServerRequestID: ServerRequest] = [:]
    private var watermarks: [SessionID: Watermark] = [:]

    /// The in-flight / recently answered read calls, keyed by what was asked.
    ///
    /// Launching either app asks the host for the same things several times: measured on the live
    /// bridge, one launch posted `profiles.list` twice, `session.list` five times and
    /// `model.options` three times within three seconds (the last of them costing 3.7 s), and a
    /// reconnect after a compaction repeated the burst. The gateway answers those one at a time, so
    /// the transcript the user is actually waiting for queues behind work nobody asked for — which
    /// is most of "the chats take some time to load". Collapsing identical read calls into the call
    /// already in flight costs one round trip instead of five and cannot change an answer.
    private struct ReadKey: Hashable {
        let method: String
        let params: JSONValue?
    }

    private struct ReadFlight {
        /// The call in flight, if one is. Every later caller awaits this same task.
        var task: Task<JSONValue?, Error>?
        /// The answer it produced, kept so a burst that lands one tick later is free too.
        var value: JSONValue?
        /// When that answer arrived — `freshFor` reads age out.
        var at: Date
    }

    private var reads: [ReadKey: ReadFlight] = [:]

    /// The `session.resume` in flight for one conversation, so a retry joins it.
    ///
    /// The same argument as `reads`, for the one call where it matters most: the host builds the
    /// WHOLE transcript for every resume and its projection holds the interpreter while it does
    /// (measured 6.2 s per call on 6,778 rows; three sent at once answered at 6.2 s, 12.6 s and
    /// 18.5 s). The open path can ask more than once while it waits — a deadline Retry, a banner,
    /// a reconnect — and every one of those used to queue another full render behind the first,
    /// which is how a slow open became a 120 s timeout. A repeat now awaits the call already in
    /// flight: one render, one answer, both callers.
    private struct ResumeKey: Hashable {
        let profile: String
        let id: SessionID
    }

    /// `session.resume` calls in flight, keyed by the conversation they resolve.
    private var resumeFlights: [ResumeKey: Task<GatewayPayloadDecoder.Resume, Error>] = [:]

    /// The runtime id every session-scoped call needs, and the durable id only `session.resume`
    /// accepts. They are different values on the wire and both have to be remembered.
    /// The bot this connection is bound to. A stored session id is only resolvable inside its
    /// profile on a multiplexed gateway, and the reconnect path has no other way to know which.
    private var boundProfile: String?
    private var attachedRuntimeID: SessionID?
    private var attachedStoredID: SessionID?
    private var lastSnapshot: SessionResume?
    private var rewindSurvivors: [SessionID: [Int64?]] = [:]

    public init(makeTransport: @escaping TransportFactory,
                sessionPointer: BotSessionPointerStore? = nil,
                timeouts: Timeouts = Timeouts(),
                reconnect: ReconnectPolicy = ReconnectPolicy()) {
        self.makeTransport = makeTransport
        self.sessionPointer = sessionPointer
        self.timeouts = timeouts
        self.policy = reconnect
    }

    // MARK: - GatewayClientProtocol

    /// Readable without `await`: the connection chip polls it, and the protocol's `get async`
    /// requirement is satisfied by a nonisolated synchronous getter.
    public nonisolated var state: TransportState { stateBox.current }

    public func connect() async throws {
        isIntentionalDisconnect = false
        reconnectTask?.cancel()
        reconnectTask = nil
        reconnectGeneration += 1
        if case .open = stateBox.current, sawReady { return }
        if let existing = connectTask {
            try await existing.value
            return
        }
        // A socket that exists but has not finished its handshake is NOT "no connection": dialing a
        // second one here abandoned the first (deallocated `URLSessionWebSocketTask` → close 1001
        // "client closed"), which is what a normal `start()` from a view `.task` during a handshake
        // or a reconnect used to do. The gateway then published the turn's `message.delta` frames to
        // the abandoned socket and the reply only appeared after the next resume re-read history.
        if transport != nil {
            if case .failed = stateBox.current { /* fall through and dial a replacement */ }
            else {
                try await waitForExistingSocket()
                return
            }
        }
        let task = Task { try await self.performConnect() }
        connectTask = task
        defer { connectTask = nil }
        try await task.value
    }

    public func disconnect() async {
        isIntentionalDisconnect = true
        reconnectTask?.cancel()
        reconnectTask = nil
        reconnectGeneration += 1
        stopKeepalive()
        failAllPending(GatewayError.transportClosed("client closed"))
        failReady(GatewayError.transportClosed("client closed"))
        await dropConnection(reason: "client closed")
        setState(.closed(reason: "client closed"))
    }

    /// Dial now instead of on the ladder's clock.
    ///
    /// The reconnect ladder sleeps up to `policy.maxDelay` (30 s) between attempts, and nothing
    /// outside the transport can shorten that pause. A notification about a message this app has not
    /// drawn yet, and a resume that died with the socket, are both evidence that something is waiting
    /// on the other end *now* — so the pause is ended and the dial happens immediately.
    ///
    /// `connect()` cancels the ladder it replaces, which would leave a failed call with no scheduled
    /// attempt at all; that is why the failure path re-arms it rather than giving up.
    public func retryNow() async {
        do {
            try await connect()
        } catch {
            guard !isIntentionalDisconnect, policy.enabled, reconnectTask == nil else { return }
            scheduleReconnect(after: "the forced attempt failed")
        }
    }

    // MARK: Sessions

    public func ping() async throws {
        let result = try await perform(.ping, params: .object([:]), timeout: timeouts.call)
        guard result?["pong"]?.boolValue == true else {
            throw GatewayError.malformedResponse(method: EngineRPC.ping.rawValue)
        }
    }

    public func listBots() async throws -> [Bot] {
        let result = try await performRead(.profilesList, params: .object([:]), timeout: timeouts.call)
        return try GatewayPayloadDecoder.bots(result)
    }

    public func listSessions(limit: Int) async throws -> [SessionSummary] {
        try await listSessions(limit: limit, profile: nil, includeHidden: true)
    }

    /// `include_hidden` is sent on *every* path, including the unscoped one: without it a normal
    /// profile answers 0 rows on this backend (measured: `assistant` 0 with the filter, 1 with it), and
    /// "no sessions" is a lie the UI would render as an empty bot.
    public func listSessions(limit: Int, profile: String?, includeHidden: Bool) async throws -> [SessionSummary] {
        var params: [String: JSONValue] = [
            "limit": .int(Int64(limit)),
            "include_hidden": .bool(includeHidden),
        ]
        if let profile, !profile.isEmpty {
            params["profile"] = .string(profile)
        }
        let result = try await performRead(.sessionList, params: .object(params), timeout: timeouts.sessionList)
        return try GatewayPayloadDecoder.sessionSummaries(result)
    }

    public func resumeSession(_ id: SessionID) async throws -> SessionResume {
        try await resumeSession(id, profile: nil)
    }

    public func resumeSession(_ id: SessionID, profile: String?) async throws -> SessionResume {
        if let profile, !profile.isEmpty { boundProfile = profile }
        let resumed = try await resumeOnce(id, profile: profile ?? boundProfile)
        attach(resumed, announced: false)
        return resumed.resume
    }

    /// One `session.resume` per conversation at a time. See `resumeFlights`.
    private func resumeOnce(_ id: SessionID,
                            profile: String?) async throws -> GatewayPayloadDecoder.Resume {
        let key = ResumeKey(profile: profile ?? "", id: id)
        if let flight = resumeFlights[key] {
            ClientLog.note("resume of \(id) joined the one already in flight "
                           + "(one transcript build, not two)",
                           level: .info, category: "session")
            let joined = try await flight.value
            // Awaiting an unstructured task does not observe the caller's cancellation, and the
            // open path relies on it (`endOpen` cancels the open, not the host's work).
            if Task.isCancelled { throw CancellationError() }
            return joined
        }
        let flight = Task { try await performResume(id, profile: profile) }
        resumeFlights[key] = flight
        defer { resumeFlights[key] = nil }
        let resumed = try await flight.value
        // The shared call outlives any one caller, so the leaving pane is checked here rather than
        // trusting cancellation to have reached the host: an `attach` for a conversation the user
        // left would adopt a runtime id the open chat does not own.
        if Task.isCancelled { throw CancellationError() }
        return resumed
    }

    public func warmResume(_ id: SessionID, profile: String) async throws -> SessionResume {
        // Same wire call as a pane's resume, none of the client state: `attach` would adopt this
        // runtime id as *the* attached session and `boundProfile` would follow the bot being warmed,
        // and then `addressableID` would translate the open chat's stored id with a stranger's
        // runtime id — `4001 session not found` on the next send. The profile travels explicitly in
        // the params instead (`performResume`), which is all the host needs to resolve the stored id.
        let resumed = try await resumeOnce(id, profile: profile)
        return resumed.resume
    }

    public func liveSessionIDs() async throws -> Set<SessionID> {
        // `session.active_list` is Desktop-polled and answers from `_sessions` under its own lock, so
        // it is the host's own view of what is live — not an inference from the last answer. Fresh
        // (`freshFor: 0`): a remembered snapshot would miss a session another device just opened, and
        // the sweep would then close somebody's pane.
        let result = try await performRead(.sessionActiveList, params: .object([:]),
                                           timeout: timeouts.call, freshFor: 0)
        return GatewayPayloadDecoder.liveSessionIDs(result)
    }

    public func closeSession(_ id: SessionID) async throws {
        // Runtime id, deliberately: `session.close` pops `_sessions[session_id]`, and a stored id is
        // not a key there. A session that is already gone is the state this call wants, so the host's
        // 4007 for it is swallowed rather than raised at the caller.
        do {
            _ = try await perform(.sessionClose, params: .object(["session_id": .string(id)]),
                                  timeout: timeouts.call)
        } catch GatewayError.rpc(let rpc) where rpc.code == 4007 || rpc.code == 4001 {
            return
        }
    }

    public func createSession(model: String?, provider: String?) async throws -> SessionID {
        try await createSession(model: model, provider: provider, profile: nil)
    }

    public func createSession(model: String?, provider: String?, profile: String?) async throws -> SessionID {
        try await createSession(model: model, provider: provider, profile: profile, idempotencyKey: nil)
    }

    public func createSession(model: String?, provider: String?, profile: String?,
                              idempotencyKey: String?) async throws -> SessionID {
        var params: [String: JSONValue] = [:]
        if let model { params["model"] = .string(model) }
        if let provider { params["provider"] = .string(provider) }
        // `profile` binds the new session to that bot for its whole life: the gateway stores the
        // resulting profile_home and re-binds DUNE_HOME on every turn.
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        // A deterministic key lets a second device that opened the same bot at the same moment land
        // on this session instead of minting a twin (`methods_session.py` dedupes within 300 s while
        // the session is live).
        if let idempotencyKey, !idempotencyKey.isEmpty { params["idempotency_key"] = .string(idempotencyKey) }
        let result = try await perform(.sessionCreate, params: .object(params), timeout: timeouts.sessionResume)
        return try completeCreate(result, profile: profile)
    }

    /// `session.create` with the canonical chat's identity baked in (`CanonicalBotChat.title`).
    ///
    /// Two fields do the work, and both are Desktop's, measured on a live host:
    /// `title` is the registry key Bot Mode resolves by exact name, and `hidden` keeps the row out of
    /// any session list the user might see (the canonical chat is always born hidden —
    /// `apps/desktop/src/plugins/dunebot-bots/canonical-chat.ts`). `follow_profile_config` makes the
    /// chat track the bot's own model/provider instead of freezing whatever this connection was
    /// using, which is what a Bot Chat means.
    public func createCanonicalSession(profile: String, idempotencyKey: String?) async throws -> SessionID {
        var params: [String: JSONValue] = [
            "title": .string(CanonicalBotChat.title),
            "hidden": .bool(true),
            "follow_profile_config": .bool(true),
            "source": .string("bot_chat")
        ]
        if !profile.isEmpty { params["profile"] = .string(profile) }
        if let idempotencyKey, !idempotencyKey.isEmpty { params["idempotency_key"] = .string(idempotencyKey) }
        let result = try await perform(.sessionCreate, params: .object(params), timeout: timeouts.sessionResume)
        return try completeCreate(result, profile: profile)
    }

    /// Which conversation the host says is this bot's canonical Bot Chat.
    ///
    /// Deliberately `perform`, not `performRead`: `performRead` memoises by (method, params), and an
    /// identity answer that stale is actively dangerous — a cached "no Bot Chat" right after this
    /// connection minted one is how a client creates a second one.
    public func canonicalBotChat(forProfile profile: String) async throws -> CanonicalBotChat.HostState {
        var params: [String: JSONValue] = ["include_sessions": .bool(true)]
        if !profile.isEmpty { params["profile"] = .string(profile) }
        let result = try await perform(.profilesList, params: .object(params), timeout: timeouts.call)
        guard let raw = try GatewayPayloadDecoder.canonicalBotChatID(result, profile: profile),
              let id = CanonicalBotChat.usableID(raw)
        else { return .absent }
        return .canonical(id)
    }

    /// `session.title` — the adoption step. A draft has no row yet, so the host answers `pending`
    /// and applies the name on the first turn; either answer means "the host accepted it".
    public func titleSession(_ session: SessionID, title: String, profile: String?) async throws {
        var params: [String: JSONValue] = [
            "session_id": .string(session),
            "title": .string(title)
        ]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        _ = try await perform(.sessionTitle, params: .object(params), timeout: timeouts.call)
    }

    /// `session.archive` — retire a conversation without deleting its history.
    public func archiveSession(_ session: SessionID, profile: String?) async throws {
        var params: [String: JSONValue] = ["session_id": .string(session)]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        _ = try await perform(.sessionArchive, params: .object(params), timeout: timeouts.call)
    }

    /// The same route with `archived: false` — the roll's undo.
    ///
    /// The host reads this as a flag (`methods_session.py`: `archived = is_truthy_value(params.get(
    /// "archived", True))`), so clearing it puts the row back in every list it came from without
    /// touching a message.
    public func unarchiveSession(_ session: SessionID, profile: String?) async throws {
        var params: [String: JSONValue] = ["session_id": .string(session),
                                           "archived": .bool(false)]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        _ = try await perform(.sessionArchive, params: .object(params), timeout: timeouts.call)
    }

    /// `session.set_hidden` — the other half of what frees the canonical title.
    ///
    /// `hidden` is a required field on the host (`"hidden required"` otherwise), and passing the
    /// stored id is enough: the host resolves a live record first and the profile's database second.
    public func setSessionHidden(_ hidden: Bool, session: SessionID, profile: String?) async throws {
        var params: [String: JSONValue] = ["session_id": .string(session),
                                           "hidden": .bool(hidden)]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        _ = try await perform(.sessionSetHidden, params: .object(params), timeout: timeouts.call)
    }

    /// The canonical row and the host's own count for it: `session.list {title: "Bot Chat"}`.
    ///
    /// An exact-title lookup, which the host answers window-free — one row plus one display-count
    /// query — and which hides an archived row, so `nil` after a roll means "there is no Bot Chat
    /// to measure" rather than "0 messages". `perform`, not `performRead`: a memoised count would
    /// keep serving the pre-roll number to the very open that rolled it.
    public func botChatRow(profile: String) async throws -> BotChatRow? {
        var params: [String: JSONValue] = [
            "title": .string(CanonicalBotChat.title),
            "limit": .int(1),
        ]
        if !profile.isEmpty { params["profile"] = .string(profile) }
        let result = try await perform(.sessionList, params: .object(params), timeout: timeouts.sessionList)
        return GatewayPayloadDecoder.botChatRow(result)
    }

    /// The tail every create shares: learn both ids, bind the profile, and answer with the **stored**
    /// one.
    ///
    /// Stored, not runtime: every caller treats the result as a session-list identity and hands it to
    /// `session.resume`, which refuses a runtime id (`4007`). Returning the runtime id here made
    /// "new chat" open a session that could not be resumed.
    private func completeCreate(_ result: JSONValue?, profile: String?) throws -> SessionID {
        guard let runtimeID = result?["session_id"]?.stringValue else {
            throw GatewayError.malformedResponse(method: EngineRPC.sessionCreate.rawValue)
        }
        let storedID = result?["stored_session_id"]?.stringValue ?? runtimeID
        if let profile, !profile.isEmpty { boundProfile = profile }
        attachedRuntimeID = runtimeID
        attachedStoredID = storedID
        return storedID
    }

    public func history(_ id: SessionID, limit: Int) async throws -> [TranscriptEntry] {
        try await history(id, limit: limit, profile: nil)
    }

    public func history(_ id: SessionID, limit: Int, profile: String?) async throws -> [TranscriptEntry] {
        // No `limit` on the wire: the gateway's `session.history` contract is `SessionParams`
        // (`session_id`, `profile`) and its pydantic model refuses extra inputs, so asking for one
        // made every prefetch fail with "limit: Extra inputs are not permitted". The decoder trims
        // to `limit` on this side instead (`GatewayPayloadDecoder.history`), which is where the
        // truncation always happened anyway.
        //
        // `profile` is the other half of that contract, and leaving it out is what made the sweep
        // fail with "session not found": a multiplexed gateway resolves a stored id only inside an
        // explicit profile, so every bot but the default one was refused.
        var params: [String: JSONValue] = ["session_id": .string(id)]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        let result = try await performRead(.sessionHistory,
                                           params: .object(params),
                                           timeout: timeouts.call)
        return try GatewayPayloadDecoder.history(result, limit: limit)
    }

    /// One page of rows older than the transcript a resume delivered.
    ///
    /// `cursor` travels to the bridge, which answers from the copy of this connection's own resume
    /// — the rows the user is already reading. The gateway itself only holds the live session's
    /// MODEL history, which is a different (shorter) set, so this call is never forwarded.
    public func historyPage(_ id: SessionID, profile: String?, cursor: Int, limit: Int) async throws -> HistoryPage {
        var params: [String: JSONValue] = [
            "session_id": .string(id),
            "cursor": .int(Int64(cursor)),
            "limit": .int(Int64(limit)),
        ]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        let result = try await performRead(.sessionHistory,
                                           params: .object(params),
                                           timeout: timeouts.call)
        return try GatewayPayloadDecoder.historyPage(result)
    }

    /// `GET /v1/cards/{id}?session=…` — one card a `::card{…}` line names.
    ///
    /// Not a JSON-RPC method: the card is a file on the host's disk, and the bridge is the only
    /// thing that knows where a session's working directory is. It therefore rides the pointer
    /// store with the other `/v1` reads, where a single-use ticket is minted per request. A client
    /// built without bridge credentials has nothing to ask, and answers with the same
    /// `CardFetchError` the transcript already draws as `Card not available`.
    public func card(id: String, session: SessionID, message: String) async throws -> CardFetch {
        guard let sessionPointer else {
            throw CardFetchError.unreachable("this connection has no bridge to read cards from")
        }
        return try await sessionPointer.card(id: id, session: session, message: message)
    }

    /// Whether there is a bridge to ask. `AppModel` reads it before it lets the host own reactions:
    /// with no bridge the app keeps them on the device, exactly as it did before.
    ///
    /// `nonisolated` because it is a fact about how the client was built, not about the connection:
    /// the protocol asks for it synchronously, and a view must be able to ask without `await`.
    public nonisolated var bridgeAvailable: Bool { sessionPointer != nil }

    /// `GET /v1/reactions?bot=…&session=…` — the host's copy of one conversation's reactions.
    public func reactions(bot: String, session: SessionID) async throws -> [String: Reaction] {
        guard let sessionPointer else { throw ReactionSyncError.noBridge }
        return try await sessionPointer.reactions(bot: bot, session: session)
    }

    /// `PUT /v1/reactions` — set or clear one, and let the host tell the other device.
    public func setReaction(bot: String, session: SessionID, message: String,
                            emoji: String?, by: String) async throws {
        guard let sessionPointer else { throw ReactionSyncError.noBridge }
        try await sessionPointer.setReaction(bot: bot, session: session, message: message,
                                             emoji: emoji, by: by)
    }

    /// `POST /v1/messages/delete` — the host retires the rows on every device, and the caller
    /// re-resumes. No bridge means no route, which is `noBridge` and not an invented success.
    public func deleteMessages(bot: String, session: SessionID,
                               messageIDs: [Int64]) async throws -> MessageRetireResult {
        guard let sessionPointer else { throw MessageRetireError.noBridge }
        return try await sessionPointer.deleteMessages(bot: bot, session: session,
                                                       messageIDs: messageIDs)
    }

    /// `POST /v1/messages/truncate` — the other half of edit-and-resend.
    public func truncateMessages(bot: String, session: SessionID,
                                 fromMessageID: Int64) async throws -> MessageRetireResult {
        guard let sessionPointer else { throw MessageRetireError.noBridge }
        return try await sessionPointer.truncateMessages(bot: bot, session: session,
                                                         fromMessageID: fromMessageID)
    }

    // MARK: Shared conversation pointer

    /// The bridge's answer, not the gateway's: the pointer is HTTP on the bridge surface, so it
    /// travels through a `BotSessionPointerStore` rather than a JSON-RPC method. No store (tests,
    /// previews, a client built without bridge credentials) means "nothing known", which sends the
    /// caller to its local cache.
    public func sharedSessionID(forBot profile: String) async throws -> SessionID? {
        guard let sessionPointer else { return nil }
        return try await sessionPointer.storedSessionID(for: profile)
    }

    /// The bridge's read of every bot's newest message. No pointer store means no bridge to ask,
    /// which is the empty answer the caller falls back from.
    public func botPreviews() async throws -> [String: BotConversationPreview] {
        guard let sessionPointer else { return [:] }
        return try await sessionPointer.previews()
    }

    /// Rows and unread counts from the same read, so a badge can never describe a different moment
    /// than the line above it.
    public func botPreviews(since marks: [String: Double]) async throws -> BotPreviewFeed {
        guard let sessionPointer else { return BotPreviewFeed() }
        return try await sessionPointer.previews(since: marks)
    }

    /// Fire-and-forget by nature, but `throws` so the caller can log that the other device will
    /// keep its own pointer. Never retried here: an unreachable bridge is the caller's problem to
    /// ignore, not something to queue behind a conversation that already opened.
    public func publishSharedSessionID(_ id: SessionID?, forBot profile: String) async throws {
        guard let sessionPointer else { return }
        try await sessionPointer.publish(storedSessionID: id, for: profile)
    }

    /// Bot management is the bridge's, like the pointer: no store means an older host, which
    /// must fail loudly instead of faking a delete.
    public func deleteBot(_ profile: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.deleteBot(profile)
    }

    /// `POST /v1/bots/{profile}/prewarm` — ask the host to open the bot's harness now.
    ///
    /// Fire-and-forget from the app's side: the daemon spawns the child and opens the ACP session
    /// so the next message starts at the prompt. No store means no bridge, and a bridge with no
    /// such route answers 404 — both are swallowed by the caller, which logs instead of surfacing.
    public func prewarmBot(_ profile: String) async throws {
        guard let sessionPointer else { return }
        try await sessionPointer.prewarm(profile: profile)
    }

    /// `GET /v1/models?bot=` — the host's own catalogue for the driver this bot runs.
    ///
    /// `HostRoute.botEdit` is the capability: a host serves it over HTTP, an engine over
    /// `model.options`. This is the HTTP half, and it refuses (rather than answering an empty list)
    /// when there is no bridge behind the client.
    public func hostModelCatalogue(bot: String) async throws -> ModelCatalog {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.modelCatalogue(bot: bot)
    }

    /// `GET /v1/bots/{bot}/usage` — what the bot and its conversation have spent.
    public func botUsage(bot: String) async throws -> BotUsage {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.botUsage(bot: bot)
    }

    /// `GET /v1/bots/{bot}` — the bot's own binding (its model and driver).
    ///
    /// The authoritative read for the composer's pill: it is the host's stored model, not a
    /// catalogue that may not have answered yet.
    public func botBinding(bot: String) async throws -> HostBotBinding {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.botBinding(bot: bot)
    }

    /// `POST /v1/bots` — the host's own create, for a bot the daemon owns.
    ///
    /// The routing table's `botCreate` (`HostRoute.botCreate`): on a host with no engine this is
    /// the *only* way to make a bot, and it is the daemon's write either way, so it never touches
    /// the socket.
    public func createBot(name: String, persona: String?, driver: String?,
                          model: String?) async throws -> String {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.createBot(name: name, persona: persona,
                                                  driver: driver, model: model)
    }

    /// `PATCH /v1/bots/{bot}` — persona/model/driver of a bot the daemon owns.
    public func editBot(_ profile: String, persona: String?, model: String?,
                        driver: String?) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.editBot(profile, persona: persona, model: model, driver: driver)
    }

    public func setBotEnabled(_ profile: String, enabled: Bool) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.setBotEnabled(profile, enabled: enabled)
    }

    public func disabledBots() async throws -> Set<String> {
        guard let sessionPointer else { return [] }
        return try await sessionPointer.disabledBots()
    }

    /// `POST /v1/bots/{profile}/ask` — the desktop pet's one call.
    ///
    /// The wait belongs to the host: it holds the question until the bot's turn finishes or its own
    /// timeout expires, then answers either way. A hint that arrived before the pointer is
    /// `.unreachable` rather than a silent `nil`, so the balloon says so.
    public func askBot(profile: String, question: String, from: String,
                       timeout: Double) async throws -> BotAnswer {
        guard let sessionPointer else { throw BotAskError.unreachable }
        return try await sessionPointer.ask(profile: profile, question: question,
                                            from: from, timeout: timeout)
    }

    /// The fleet-wide approval mode lives on the bridge, like the other admin reads.
    public func approvalSettings() async throws -> ApprovalSettings {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.approvalSettings()
    }

    public func setApprovalMode(_ mode: ApprovalMode) async throws -> ApprovalSettings {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.setApprovalMode(mode)
    }


    /// The effort level and aux/vision model are the bridge's: they live in the profile's config, which
    /// `profiles.describe` does not report and `profiles.configure` does not write. No store means an
    /// older host, which must say so rather than draw every bot on "provider default".
    public func modelSettings(_ profile: String) async throws -> BotModelSettings {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.modelSettings(profile)
    }

    public func setModelSettings(_ profile: String, effort: String?,
                                 visionProvider: String?, visionModel: String?) async throws -> BotModelSettings {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.setModelSettings(profile, effort: effort,
                                                         visionProvider: visionProvider,
                                                         visionModel: visionModel)
    }

    /// Schedules are the bridge's too: no store means an older host, which must say so rather than
    /// answer "this bot has no routines".
    public func routines(_ profile: String) async throws -> [BotRoutine] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.routines(profile)
    }

    public func createRoutine(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.createRoutine(profile, draft: draft)
    }

    public func setRoutinePaused(_ profile: String, jobID: String, paused: Bool) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.setRoutinePaused(profile, jobID: jobID, paused: paused)
    }

    /// The host store's verbs. Routing by bot is the caller's (`AppModel.routines(for:)` asks the
    /// table); these are what a host-served bot's pane calls — the store first, the engine's
    /// per-bot proxy only on `engine_only`/404 (`EndlessSessionPointer.isHostFirstFallback`).
    public func routinesOnHost(_ profile: String) async throws -> [BotRoutine] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.routinesOnHost(profile)
    }

    public func createRoutineOnHost(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.createRoutineOnHost(profile, draft: draft)
    }

    public func setRoutinePausedOnHost(_ profile: String, jobID: String, paused: Bool) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.setRoutinePausedOnHost(profile, jobID: jobID, paused: paused)
    }

    /// A delete serves both kinds of bot: the host store answers 404 for an engine bot's id and
    /// the per-bot fallback takes it from the engine's cron.
    public func deleteRoutine(_ profile: String, id: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.deleteRoutine(profile, id: id)
    }

    /// Run-now is the host store's own verb: the engine's cron has no "run now", and an engine
    /// bot's sheet does not draw it (`AppModel` routes by bot).
    public func runRoutine(_ profile: String, id: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.runRoutine(profile, id: id)
    }

    /// Memory is the bridge's as well: it is a file in the bot's own home, which the gateway's
    /// `profiles.describe` does not report and its `profiles.configure` does not write.
    public func memory(_ profile: String) async throws -> BotMemory {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.memory(profile)
    }

    /// One document, read fresh: the same file, the same route, one at a time.
    public func memoryDocument(_ profile: String, name: String) async throws -> BotMemoryDocument {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.memoryDocument(profile, name: name)
    }

    /// A save is the bridge's too: the owner's text replaces the file the agent reads.
    public func saveMemoryDocument(_ text: String, name: String,
                                   for profile: String) async throws -> BotMemoryDocument {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.saveMemoryDocument(text, name: name, for: profile)
    }

    /// Notes are the bridge's, like the memory beside them.
    public func notes(_ profile: String) async throws -> BotNotes {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.notes(profile)
    }

    public func saveNotes(_ text: String, for profile: String) async throws -> BotNotes {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.saveNotes(text, for: profile)
    }

    /// Categories are the bridge's too: one file on the host, read by both apps.
    public func botCategories() async throws -> BotCategoryState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.botCategories()
    }

    public func createBotCategory(name: String) async throws -> BotCategoryState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.createBotCategory(name: name)
    }

    public func renameBotCategory(id: String, name: String) async throws -> BotCategoryState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.renameBotCategory(id: id, name: name)
    }

    public func deleteBotCategory(id: String) async throws -> BotCategoryState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.deleteBotCategory(id: id)
    }

    public func setBotCategory(profile: String, categoryID: String?) async throws -> BotCategoryState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.setBotCategory(profile: profile, categoryID: categoryID)
    }

    public func reorderBotCategories(ids: [String]) async throws -> BotCategoryState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.reorderBotCategories(ids: ids)
    }

    public func credentialCards() async throws -> [CredentialCard] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.credentialCards()
    }

    public func answerCredentialCard(id: String, values: [String: String]) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.answerCredentialCard(id: id, values: values)
    }

    public func cancelCredentialCard(id: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.cancelCredentialCard(id: id)
    }

    public func vaultItems() async throws -> [VaultItem] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.vaultItems()
    }

    public func deleteVaultItem(name: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.deleteVaultItem(name: name)
    }

    public func editVaultItem(name: String, rename: String, value: String?) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.editVaultItem(name: name, rename: rename, value: value)
    }

    public func createCredentialCard(site: String, fields: [String], store: Bool,
                                     saveAs: String?, note: String?) async throws -> CredentialCard {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.createCredentialCard(site: site, fields: fields,
                                                             store: store, saveAs: saveAs,
                                                             note: note)
    }

    public func integrations() async throws -> IntegrationsState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.integrations()
    }

    /// `GET /v1/integrations/{name}` — a mask and the source in force; never the key.
    public func integrationKey(_ name: String) async throws -> IntegrationKeyState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.integrationKey(name)
    }

    /// `POST /v1/integrations/{name}` — the value goes in the body and comes back only as a mask.
    public func setIntegrationKey(_ name: String, key: String) async throws -> IntegrationKeyState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.setIntegrationKey(name, key: key)
    }

    public func deleteIntegrationKey(_ name: String) async throws -> IntegrationKeyState {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.deleteIntegrationKey(name)
    }

    public func connectIntegration(slug: String, alias: String?) async throws -> String {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.connectIntegration(slug: slug, alias: alias)
    }

    public func integrationKeyFields(slug: String) async throws -> [IntegrationKeyField] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.integrationKeyFields(slug: slug)
    }

    public func connectIntegrationWithKey(slug: String, values: [String: String]) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.connectIntegrationWithKey(slug: slug, values: values)
    }

    public func renameIntegration(slug: String, accountID: String, alias: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.renameIntegration(slug: slug, accountID: accountID, alias: alias)
    }

    public func disconnectIntegration(slug: String, accountID: String?) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.disconnectIntegration(slug: slug, accountID: accountID)
    }

    /// Search and the bot-to-bot record are the bridge's: it is the one process that can read every
    /// profile's transcript in one request.
    public func searchTranscripts(_ query: String, limit: Int, offset: Int) async throws -> BotSearchPage {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.searchTranscripts(query, limit: limit, offset: offset)
    }

    public func botTransfers(between first: String, and second: String,
                             limit: Int) async throws -> [BotTransfer] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.botTransfers(between: first, and: second, limit: limit)
    }

    /// Roster-level configuration is the bridge's: one file on the host, both apps reading it.
    public func botDefaults() async throws -> BotDefaults {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.botDefaults()
    }

    public func setDefaultSoul(_ text: String) async throws -> BotDefaults {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.setDefaultSoul(text)
    }

    public func exportBackup() async throws -> Data {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.exportBackup()
    }

    public func exportBackupZip() async throws -> Data {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.exportBackupZip()
    }

    public func importPrompt() async throws -> String {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.importPrompt()
    }

    public func importBackup(_ file: Data, mode: BotImportMode, dryRun: Bool) async throws -> BackupImportResult {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.importBackup(file, mode: mode, dryRun: dryRun)
    }

    public func restoreBackup(_ document: Data) async throws -> BackupRestoreResult {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.restoreBackup(document)
    }

    /// The host's file store: one route, both apps, and the web page reads the same rows.
    public func hostFiles(bot: String? = nil) async throws -> [HostFile] {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.hostFiles(bot: bot)
    }

    public func deleteHostFile(bot: String, name: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.deleteHostFile(bot: bot, name: name)
    }

    /// Banners are the bridge's too: it is the process that sees every bot's replies.
    public func registerPushRelay(_ url: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.registerPushRelay(url)
    }

    public func reportPresence(bot: String?) async throws {
        guard let sessionPointer else { return }
        try await sessionPointer.reportPresence(bot: bot)
    }

    public func sendTestPush() async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.sendTestPush()
    }

    public func uploadPushIcon(bot: String, png: Data, sha256: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.uploadPushIcon(bot: bot, png: png, sha256: sha256)
    }

    /// Rooms are the bridge's, like the pointer and bot management.
    public func rooms() async throws -> [RoomSummary] {
        guard let sessionPointer else { return [] }
        return try await sessionPointer.rooms()
    }

    public func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.createRoom(name: name, members: members)
    }

    public func roomPage(_ roomID: String, since: Int?) async throws -> RoomPage {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        return try await sessionPointer.roomPage(roomID, since: since)
    }

    public func sendRoomMessage(_ roomID: String, text: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.sendRoomMessage(roomID, text: text)
    }

    public func disbandRoom(_ roomID: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.disbandRoom(roomID)
    }

    public func renameRoom(_ roomID: String, name: String) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.renameRoom(roomID, name: name)
    }

    public func sendRoomMessage(_ roomID: String, text: String,
                                attachments: [RoomAttachment]) async throws {
        guard let sessionPointer else { throw BotAdminUnavailable() }
        try await sessionPointer.sendRoomMessage(roomID, text: text, attachments: attachments)
    }

    // MARK: Turns

    public func submit(session: SessionID, text: String) async throws -> TurnDelivery {
        // `status` comes back streaming / queued / steered / redirected; all four mean the prompt was
        // accepted, and the difference is what the app tells the user happened to their message.
        let result = try await perform(.promptSubmit,
                                       params: .object(["session_id": .string(addressableID(session)), "text": .string(text)]),
                                       timeout: timeouts.call)
        let status: String
        switch result {
        case .object(let fields): status = fields["status"]?.stringValue ?? ""
        default: status = ""
        }
        return TurnDelivery(rawValue: status.lowercased()) ?? .unknown
    }

    public func steer(session: SessionID, text: String) async throws {
        _ = try await perform(.sessionSteer,
                              params: .object(["session_id": .string(addressableID(session)), "text": .string(text)]),
                              timeout: timeouts.call)
    }

    public func interrupt(session: SessionID) async throws {
        _ = try await perform(.sessionInterrupt,
                              params: .object(["session_id": .string(addressableID(session))]),
                              timeout: timeouts.call)
    }

    /// The id the gateway will accept for the session the caller is holding.
    ///
    /// The session list hands out **stored** ids (`20261103_063640_d774e4`), but a live turn is
    /// addressed by the **runtime** id that `session.resume` / `session.create` returns
    /// (`4586a350`). Submitting the stored id to a resumed session is refused with
    /// `4001 session not found` in ~2 ms — measured against the real gateway, and exactly the
    /// failure the app showed. After a resume both ids are known, so translate here rather than
    /// making every call site remember which one it has.
    private func addressableID(_ session: SessionID) -> SessionID {
        if let stored = attachedStoredID, let runtime = attachedRuntimeID, session == stored {
            return runtime
        }
        return session
    }

    /// Rewind + resend, cut at a durable row id.
    ///
    /// `truncate_before_row_id` is preferred over the legacy ordinal because a row id cannot drift
    /// when the transcript is compacted. `confirm_deep_truncate` is sent because pointing at a row
    /// *is* the confirmation — everything after it goes, which the caller already showed. The empty
    /// case is deliberately not confirmed here: wiping the whole transcript needs its own explicit
    /// answer, delivered through the overload below.
    public func rewind(session: SessionID, toRowID: Int64, then text: String) async throws {
        try await rewind(session: session, toRowID: toRowID, then: text, confirmingEmptyTranscript: false)
    }

    /// The same rewind, after the user agreed that the cut erases the entire transcript (`4028`).
    public func rewind(session: SessionID,
                       toRowID: Int64,
                       then text: String,
                       confirmingEmptyTranscript: Bool) async throws {
        var params: [String: JSONValue] = [
            "session_id": .string(session),
            "text": .string(text),
            "truncate_before_row_id": .int(toRowID),
            "confirm_truncate": .bool(true),
            "confirm_deep_truncate": .bool(true),
        ]
        if confirmingEmptyTranscript {
            params["confirm_empty_truncate"] = .bool(true)
        }
        do {
            let result = try await perform(.promptSubmit, params: .object(params), timeout: timeouts.call)
            // After a cut the gateway re-mints row ids for any survivor it had to rewrite; the UI
            // holds the old ones in its cached bubbles.
            if let survivors = result?["survivor_user_row_ids"]?.arrayValue {
                rewindSurvivors[session] = survivors.map { $0.intValue }
            }
        } catch let error as GatewayError {
            throw Self.rewindError(error)
        }
    }

    // MARK: Discovery

    public func modelOptions() async throws -> [ModelOption] {
        let result = try await performRead(.modelOptions, params: .object([:]), timeout: timeouts.call, freshFor: 120)
        return try GatewayPayloadDecoder.modelOptions(result)
    }

    public func modelCatalog() async throws -> ModelCatalog {
        let result = try await performRead(.modelOptions, params: .object([:]), timeout: timeouts.call, freshFor: 120)
        return try GatewayPayloadDecoder.modelCatalog(result)
    }

    public func modelCatalog(profile: String?) async throws -> ModelCatalog {
        var params: [String: JSONValue] = [:]
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        let result = try await performRead(.modelOptions, params: .object(params), timeout: timeouts.call, freshFor: 120)
        return try GatewayPayloadDecoder.modelCatalog(result)
    }

    /// `profiles.configure`, model section only. The bridge refuses every other section, so this
    /// can change a bot's model and nothing else about it.
    public func configureModel(profile: String, model: String, provider: String,
                               confirm: Bool) async throws -> ProfileModelChange {
        var params: [String: JSONValue] = [
            "name": .string(profile),
            "model": .string(model),
            "provider": .string(provider),
        ]
        if confirm { params["confirm_expensive_model"] = .bool(true) }
        let result = try await perform(.profilesConfigure, params: .object(params),
                                       timeout: timeouts.sessionResume)
        if result?["confirm_required"]?.boolValue == true {
            let message = result?["confirm_message"]?.stringValue
            return .confirmationRequired(message: message ?? "The host wants confirmation for this model.")
        }
        guard result?["ok"]?.boolValue != false else {
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
        let applied = result?["applied"]?.objectValue
        return .applied(model: applied?["model"]?.stringValue ?? model,
                        provider: applied?["provider"]?.stringValue ?? provider)
    }

    /// `profiles.configure`, description section only.
    ///
    /// Exactly two params go on the wire — `name` and `description`. Sending the model fields too
    /// (with the values the client last saw) would turn a description edit into a model change and
    /// could trip the host's expensive-model confirmation for no reason.
    public func configureDescription(profile: String, description: String) async throws {
        let result = try await perform(.profilesConfigure, params: .object([
            "name": .string(profile),
            "description": .string(description),
        ]), timeout: timeouts.sessionResume)
        if result?["confirm_required"]?.boolValue == true {
            // A description is never an expensive model; if the host asks, something is wrong.
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
        guard result?["ok"]?.boolValue != false else {
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
    }

    // MARK: Bot lifecycle

    /// `profiles.create` — one call that makes a bot, with its identity already in place.
    ///
    /// `mirror_credentials` is left at the host default (on): a bot without a provider answers
    /// nothing, and the owner asked to *create* a bot, not to configure a model.
    public func createProfile(name: String, description: String?, soul: String?) async throws -> String {
        var params: [String: JSONValue] = ["name": .string(name)]
        if let description, !description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            params["description"] = .string(description)
        }
        if let soul, !soul.isEmpty { params["soul"] = .string(soul) }
        let result = try await perform(.profilesCreate, params: .object(params),
                                       timeout: timeouts.sessionResume)
        guard result?["ok"]?.boolValue != false,
              let created = result?["name"]?.stringValue, !created.isEmpty else {
            throw GatewayError.malformedResponse(method: EngineRPC.profilesCreate.rawValue)
        }
        return created
    }

    /// `profiles.describe` — the editor snapshot for one bot.
    public func describeProfile(_ profile: String) async throws -> ProfileDescription {
        let result = try await performRead(.profilesDescribe, params: .object(["name": .string(profile)]),
                                       timeout: timeouts.sessionResume)
        guard let result else { throw GatewayError.malformedResponse(method: EngineRPC.profilesDescribe.rawValue) }
        let skills = (result["skills"]?.arrayValue ?? []).compactMap { entry -> ProfileSkill? in
            guard let name = entry["name"]?.stringValue else { return nil }
            return ProfileSkill(name: name, enabled: entry["enabled"]?.boolValue ?? true)
        }
        let servers = (result["mcp_servers"]?.arrayValue ?? []).compactMap { entry -> ProfileMCPServer? in
            guard let name = entry["name"]?.stringValue else { return nil }
            return ProfileMCPServer(name: name,
                                    enabled: entry["enabled"]?.boolValue ?? true,
                                    transport: entry["transport"]?.stringValue ?? "stdio")
        }
        return ProfileDescription(
            name: result["name"]?.stringValue ?? profile,
            description: result["description"]?.stringValue ?? "",
            soul: result["soul"]?.stringValue ?? "",
            model: result["model"]?["default"]?.stringValue,
            provider: result["model"]?["provider"]?.stringValue,
            skills: skills.sorted { $0.name < $1.name },
            mcpServers: servers
        )
    }

    /// `profiles.configure`, soul section only.
    public func configureSoul(profile: String, soul: String) async throws {
        let result = try await perform(.profilesConfigure, params: .object([
            "name": .string(profile),
            "soul": .string(soul),
        ]), timeout: timeouts.sessionResume)
        if result?["confirm_required"]?.boolValue == true {
            // A SOUL.md is never an expensive model; if the host asks, something is wrong.
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
        guard result?["ok"]?.boolValue != false else {
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
    }

    /// `skills.manage {action: list}` — the bot's real skill index, flattened out of its categories.
    public func availableSkills(profile: String) async throws -> [String] {
        let result = try await perform(.skillsManage, params: .object([
            "action": .string("list"),
            "profile": .string(profile),
        ]), timeout: timeouts.sessionResume)
        // The host groups by category: `{"skills": {"research": ["arxiv", …], …}}`.
        guard let grouped = result?["skills"] else { return [] }
        if case let .object(byCategory) = grouped {
            return byCategory.values
                .flatMap { $0.arrayValue ?? [] }
                .compactMap { $0.stringValue }
                .sorted()
        }
        return grouped.arrayValue?.compactMap { $0.stringValue }.sorted() ?? []
    }

    /// `profiles.configure` for the two feature lists.
    ///
    /// The host replaces each list rather than merging into it, which is why this takes the whole set:
    /// sending "the one skill I turned off" would silently enable every other skill on the bot.
    public func configureFeatures(profile: String, disabledSkills: [String]?,
                                  enabledMCPServers: [String]?) async throws {
        var params: [String: JSONValue] = ["name": .string(profile)]
        if let disabledSkills { params["disabled_skills"] = .array(disabledSkills.map { .string($0) }) }
        if let enabledMCPServers { params["enabled_mcp_servers"] = .array(enabledMCPServers.map { .string($0) }) }
        let result = try await perform(.profilesConfigure, params: .object(params),
                                       timeout: timeouts.sessionResume)
        if result?["confirm_required"]?.boolValue == true {
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
        guard result?["ok"]?.boolValue != false else {
            throw GatewayError.malformedResponse(method: EngineRPC.profilesConfigure.rawValue)
        }
    }

    // MARK: Attachments

    /// The client's decoded-byte ceiling; refused here as well so the user sees the limit
    /// instead of a rejected frame. In sync with `AttachmentBudget.maximumBytes` in the phone
    /// app: 8 MiB decodes from ~10.7 MiB of base64, safely under the 16 MiB websocket frame.
    private static let maxAttachmentBytes = 8 * 1024 * 1024

    public func attach(session: SessionID, name: String, data: Data,
                       isImage: Bool) async throws -> AttachmentReceipt {
        guard !data.isEmpty, data.count <= Self.maxAttachmentBytes else {
            throw GatewayError.rpc(RPCError(code: -32000,
                                            message: "attachment must be 1 byte to 8 MB"))
        }
        guard !name.isEmpty, name != ".", name != "..", name.utf8.count <= 255,
              name.rangeOfCharacter(from: CharacterSet(charactersIn: "/\\\0\n\r")) == nil else {
            throw GatewayError.rpc(RPCError(code: -32000, message: "invalid attachment name"))
        }
        let encoded = data.base64EncodedString()
        // Two wire names for one capability (`HostRoute.attach` lists both, and the daemon answers
        // both at `POST /v1/bots/{bot}/attachments`).
        let rpc = isImage ? EngineRPC.imageAttachBytes : EngineRPC.fileAttach
        var params: [String: JSONValue] = ["session_id": .string(addressableID(session))]
        if isImage {
            params["filename"] = .string(name)
            params["content_base64"] = .string(encoded)
        } else {
            params["name"] = .string(name)
            params["data_url"] = .string("data:application/octet-stream;base64," + encoded)
        }
        let result = try await perform(rpc, params: .object(params), timeout: timeouts.sessionResume)
        guard result?["attached"]?.boolValue == true else {
            throw GatewayError.malformedResponse(method: rpc.rawValue)
        }
        // Images are queued by the host; only a staged file produces a reference the prompt needs.
        // Either way the reply names where the host put it, which is the name the transcript will
        // quote back — the handle that lets a picture survive a relaunch.
        return AttachmentReceipt(refText: isImage ? nil : result?["ref_text"]?.stringValue,
                                 path: result?["path"]?.stringValue)
    }

    // MARK: Compaction

    /// `session.compress` with the **runtime** id.
    ///
    /// The host addresses a live session by the id `session.resume` handed back; a stored id is
    /// refused with `4001` even on a healthy socket (the same translation `prompt.submit` needs).
    /// The reply carries no transcript, so the caller re-resumes to see the compacted history.
    public func compress(session: SessionID) async throws {
        _ = try await perform(.sessionCompress,
                              params: .object(["session_id": .string(addressableID(session))]),
                              timeout: timeouts.compress)
    }

    // MARK: Server → client requests

    public func answer(_ request: ServerRequestID, with result: JSONValue) async throws {
        try await sendResponse(id: request, result: result, error: nil)
    }

    public func decline(_ request: ServerRequestID, with error: RPCError) async throws {
        try await sendResponse(id: request, result: nil, error: error)
    }

    // MARK: - Additions (not in the frozen protocol, safe for the apps to ignore)

    /// The snapshot the automatic reconnect just produced for the attached session.
    ///
    /// A reconnecting app cannot call `resumeSession` itself without racing the client, and the
    /// `ClientEvent` enum has no "resumed" case (the turn's text must not arrive as a fake delta).
    /// Apps read the inflight bubble and the restored question cards from here.
    public func reconnectSnapshot() -> SessionResume? { lastSnapshot }

    /// Survivor row ids from the last rewind of *session*, positionally matching the user turns the
    /// gateway kept; `nil` entries mean "drop the cached id for that turn".
    public func survivorRowIDs(for session: SessionID) -> [Int64?]? { rewindSurvivors[session] }

    /// Server→client requests still awaiting an answer on this connection.
    public func pendingServerRequests() -> [ServerRequest] {
        openServerRequests.values.sorted { $0.id.description < $1.id.description }
    }

    /// The server→client methods this backend said it may send (`client.capabilities` reply).
    public func advertisedServerRequestMethods() -> [String] { advertised.sorted() }

    // MARK: - Handshake

    private func performConnect(retrying: Bool = false) async throws {
        let generation = beginConnection()
        // A reconnect already told the UI `.reconnecting(attempt:)`; downgrading the chip to plain
        // `.connecting` mid-retry reads as "we lost it again".
        if !retrying { setState(.connecting) }

        let bridge: TransportBridge
        do {
            bridge = try await makeTransport()
        } catch {
            setState(.failed(String(describing: error)))
            throw GatewayError.transportClosed("could not create transport: \(error)")
        }

        transport = bridge
        do {
            try await bridge.connect()
        } catch {
            transport = nil
            setState(.failed(String(describing: error)))
            throw GatewayError.transportClosed("connect failed: \(error)")
        }

        startPump(bridge, generation: generation)
        do {
            try await waitForReady(generation: generation)
            try await advertiseCapabilities()
        } catch {
            // A socket that opened and then failed the handshake must not be left half-alive: the
            // chip would sit on "connecting" while nothing is listening.
            let message = (error as? GatewayError)?.message ?? String(describing: error)
            await dropConnection(reason: "handshake failed")
            setState(.failed(message))
            throw error
        }
        setState(.open)
        startKeepalive()
    }

    /// Wait for a socket that is **already dialed** to finish its handshake, without touching
    /// `readySignal` (the connect/reconnect task that owns the handshake holds that).
    ///
    /// A caller that arrives mid-handshake must not dial a second socket: the first one is then
    /// released by `beginConnection`, the OS closes it as 1001 "client closed", and any event the
    /// gateway had already routed to it (a streaming turn) is lost.
    private func waitForExistingSocket() async throws {
        let deadline = Date().addingTimeInterval(timeouts.handshake)
        while Date() < deadline {
            if sawReady { return }
            // The socket went away: whoever owns the dial reports its own outcome through the state
            // events, and turning that into an error here would paint a failure over a reconnect.
            if transport == nil { return }
            try? await Task.sleep(nanoseconds: 50_000_000)
        }
        if sawReady { return }
        throw GatewayError.transportClosed("gateway did not become ready")
    }

    /// `gateway.ready` is always the first frame, so waiting for it is what turns "socket opened"
    /// into "this is a Dunebot gateway". A socket that opens and never speaks is a failure, not a
    /// slow connection.
    private func waitForReady(generation: Int) async throws {
        if sawReady { return }
        let signal = OneShotSignal<Void>()
        readySignal = signal
        let limit = timeouts.handshake
        let timer = Self.armTimer(seconds: limit) { [weak self] in
            await self?.expireReady(generation: generation)
        }
        defer { timer?.cancel() }
        do {
            try await signal.wait()
        } catch {
            if readySignal === signal { readySignal = nil }
            throw error
        }
    }

    /// Exactly once per connection, *after* ready. Without it the gateway refuses every
    /// approval/clarify/sudo it would otherwise send us and the agent waits out its deadline.
    private func advertiseCapabilities() async throws {
        do {
            let result = try await perform(.clientCapabilities,
                                           params: .object(["server_requests": .bool(true)]),
                                           timeout: timeouts.call)
            advertised = Set((result?["server_requests"]?.arrayValue ?? []).compactMap { $0.stringValue })
        } catch let error as GatewayError {
            // An older backend answers -32601 here. That is a version skew, not a dead connection:
            // keep the session usable and let approvals fail fast on the server.
            if case .rpc(let rpc) = error, rpc.code == -32601 {
                advertised = []
                return
            }
            throw error
        }
    }

    // MARK: - Frame pump

    private func startPump(_ bridge: TransportBridge, generation: Int) {
        pump?.cancel()
        pump = Task.detached(priority: .userInitiated) { [weak self] in
            for await event in bridge.events {
                guard let self else { return }
                let keepGoing = await self.handle(event, generation: generation)
                if !keepGoing { return }
            }
            await self?.streamEnded(generation: generation)
        }
    }

    /// Returns `false` when this pump should stop (superseded connection or a lost socket).
    private func handle(_ event: GatewayTransport.Event, generation: Int) async -> Bool {
        guard generation == connectionGeneration else { return false }
        switch event {
        case .state(let transportState):
            switch transportState {
            case .open:
                // The socket is up; the client does not report `.open` until the handshake is done.
                return true
            case .closed(let reason), .failed(let reason):
                return connectionLost(reason: reason)
            case .idle, .connecting, .reconnecting:
                return true
            }
        case .frame(let frame):
            await handle(frame)
            return generation == connectionGeneration
        case .malformed(let line):
            // -32700 is the gateway's own parse-error code; a torn frame is the same class of event.
            // A torn frame names no conversation, so it carries the attached one — `""` when there is
            // none — and the app decides whether that is the pane on screen.
            yield(.error(session: attachedStoredID ?? "", code: -32700,
                         message: "malformed frame: \(line)"))
            return true
        }
    }

    private func handle(_ frame: IncomingFrame) async {
        lastTrafficAt = Date()
        switch frame {
        case .response(let id, let result, let error):
            if let error {
                settle(id: id, .failure(GatewayError.rpc(error)))
            } else {
                settle(id: id, .success(result))
            }
        case .notification(let method, let params):
            // The envelope: method is always "event" and the real name is inside params.type.
            if method == "event" {
                handleEvent(params)
            } else {
                yield(.unknown(type: method, payload: params))
            }
        case .request(let request):
            await route(request)
        }
    }

    /// The key the replay bookkeeping uses — deliberately **not** the attribution key.
    ///
    /// `watermarks` is compared against `session.events.since`, which addresses the session by its
    /// **runtime** id, so this must stay on the wire identity. Keying it by the stored id silently
    /// disabled replay: the watermark for the runtime id was never found, `last_seen` went missing,
    /// and deltas written during a disconnect were never fetched (caught by
    /// `testMissedDeltasAreReplayedWhenTheEpochMatches`).
    private func watermarkKey(_ explicit: String?) -> SessionID {
        if let explicit, !explicit.isEmpty { return explicit }
        return attachedRuntimeID ?? attributedSession(explicit)
    }

    /// Which session an event belongs to.
    ///
    /// Measured on the wire: the events of a live turn carry **no** session id at all — their
    /// envelope is `{"type":"message.delta","payload":{"text","turn_id","segment","offset"}}`, and
    /// `message.start` is `{"turn_id"}`, `thinking.delta` is `{"text"}`. One connection is attached
    /// to one session, so those events belong to it. Reading `session_id` alone yielded `""`, and a
    /// UI that filters events by session therefore dropped every delta: the reply streamed past a
    /// window stuck on "working".
    ///
    /// An explicit id is still honoured when present (other surfaces do send one), and it is
    /// normalized to the *stored* id because that is the identity the session list and the UI use —
    /// the runtime id is only an address for calls.
    private func attributedSession(_ explicit: String?) -> SessionID {
        if let explicit, !explicit.isEmpty {
            if explicit == attachedRuntimeID, let stored = attachedStoredID { return stored }
            return explicit
        }
        return attachedStoredID ?? ""
    }

    private func handleEvent(_ params: JSONValue) {
        guard let type = params["type"]?.stringValue else {
            yield(.unknown(type: "", payload: params))
            return
        }
        let session = attributedSession(params["session_id"]?.stringValue)
        let payload = params["payload"] ?? .null

        if let seq = params["seq"]?.intValue {
            watermarks[watermarkKey(params["session_id"]?.stringValue)] = Watermark(seq: Int(seq), epoch: replayEpoch)
        }

        if type == "gateway.ready" {
            replayEpoch = payload["replay_epoch"]?.stringValue
            sawReady = true
            let signal = readySignal
            readySignal = nil
            signal?.settle(.success(()))
            yield(.ready(replayEpoch: replayEpoch))
            return
        }

        if type == "request.cancel" {
            guard let id = RPCID(json: payload["id"]) else {
                yield(.unknown(type: type, payload: payload))
                return
            }
            openServerRequests.removeValue(forKey: id)
            yield(.requestCancelled(id: id, reason: payload["reason"]?.stringValue))
            return
        }

        if let events = GatewayEventDecoder.events(type: type, session: session, payload: payload) {
            for event in events { yield(event) }
        } else {
            yield(.unknown(type: type, payload: payload))
        }
    }

    private func route(_ request: RPCRequest) async {
        guard Self.answerableServerRequests.contains(request.method) else {
            // The agent is blocked on this frame right now. Refusing explicitly beats dropping it:
            // the tool fails in one round trip instead of waiting out its deadline.
            let refusal = RPCError(code: -32601,
                                   message: "unknown method: \(request.method) — not available in this client")
            try? await sendResponse(id: request.id, result: nil, error: refusal)
            yield(.unknown(type: request.method, payload: request.params ?? .null))
            return
        }
        let serverRequest = ServerRequest(id: request.id, method: request.method, params: request.params ?? .null)
        openServerRequests[request.id] = serverRequest
        yield(.request(serverRequest))
    }

    private func streamEnded(generation: Int) {
        guard generation == connectionGeneration else { return }
        _ = connectionLost(reason: "transport stream ended")
    }

    // MARK: - Calls

    /// The one place a frame is put on the engine's socket.
    ///
    /// `rpc` is a table token, never a string: `EngineRPC` has no public initialiser, so the only
    /// wire names this client can send are the ones `HostRoute.swift` declares. A capability that
    /// the table marks `engineOnly` or `unsupportedOnEngineFreeHost` is refused by the caller
    /// (`HostRoute.path(on:engineServed:)`) before it gets here — see `AppModel.path(for:)`.
    private func perform(_ rpc: EngineRPC, params: JSONValue?, timeout: TimeInterval) async throws -> JSONValue? {
        // A call made while the socket is coming back waits for that attempt instead of failing:
        // the UI's refresh-on-reconnect would otherwise race the client and surface a spurious
        // "not connected". The reconnect is bounded by its own policy, so this cannot hang forever.
        if transport == nil, !isIntentionalDisconnect, let reconnect = reconnectTask {
            await reconnect.value
        }
        guard transport != nil, !isIntentionalDisconnect else { throw GatewayError.notConnected }
        let id = RPCID.int(nextRequestID())
        let signal = OneShotSignal<JSONValue?>()
        pending[id] = PendingCall(method: rpc.rawValue, signal: signal)
        let timer = Self.armTimer(seconds: timeout) { [weak self] in
            await self?.expire(id: id, method: rpc.rawValue, seconds: timeout)
        }
        defer { timer?.cancel() }

        // The waiter has to be parked before the frame goes out: the response can arrive while the
        // send is still suspended, and a signal created afterwards would drop it.
        async let answer = signal.wait()
        do {
            try await send(id: id, method: rpc.rawValue, params: params)
        } catch {
            pending.removeValue(forKey: id)
            signal.settle(.failure(error))
            _ = try? await answer
            throw error
        }
        let value = try await answer
        if Self.readsExpire(after: rpc) { reads.removeAll() }
        return value
    }

    /// The methods whose answer changes what a read would say, so remembering a read across one of
    /// them would be a lie. Kept as a list because the alternative — a `forgetReads()` at every
    /// write's call site — is four places to forget.
    private static func readsExpire(after rpc: EngineRPC) -> Bool {
        rpc == .profilesConfigure || rpc == .profilesCreate || rpc == .sessionCompress
    }

    /// One read call, shared with anyone else asking the same thing at the same moment.
    ///
    /// `freshFor` is the exception to "only dedupe": a catalogue that costs the host seconds and
    /// changes when the user changes a model is worth keeping for a couple of minutes. Everything
    /// else is forwarded once per distinct question and never served from an old answer.
    private func performRead(_ rpc: EngineRPC, params: JSONValue?, timeout: TimeInterval,
                             freshFor: TimeInterval = 0) async throws -> JSONValue? {
        let key = ReadKey(method: rpc.rawValue, params: params)
        if let entry = reads[key] {
            if let inFlight = entry.task { return try await inFlight.value }
            if freshFor > 0, Date().timeIntervalSince(entry.at) < freshFor { return entry.value }
        }
        let task = Task<JSONValue?, Error> { [weak self] in
            guard let self else { throw GatewayError.notConnected }
            return try await self.perform(rpc, params: params, timeout: timeout)
        }
        reads[key] = ReadFlight(task: task, value: nil, at: Date())
        do {
            let value = try await task.value
            reads[key] = ReadFlight(task: nil, value: value, at: Date())
            return value
        } catch {
            // A refusal is not an answer: the next caller has to ask again rather than inherit it.
            reads.removeValue(forKey: key)
            throw error
        }
    }

    /// Drop every remembered read. Called by the writes that change what those reads answer —
    /// a bot's model, its description, its skill list, and anything that rewrites a transcript —
    /// so a cached catalogue can never outlive the change that invalidated it.
    public func forgetReads() {
        reads.removeAll()
    }

    private func send(id: RPCID, method: String, params: JSONValue?) async throws {
        guard let transport else { throw GatewayError.notConnected }
        let line = try JSONRPCCodec.encodeToString(RPCRequest(id: id, method: method, params: params))
        do {
            try await transport.send(text: line)
            lastTrafficAt = Date()
        } catch {
            throw GatewayError.transportClosed("send failed: \(error)")
        }
    }

    private func sendResponse(id: RPCID, result: JSONValue?, error: RPCError?) async throws {
        guard let transport else { throw GatewayError.notConnected }
        do {
            try await transport.send(text: JSONRPCCodec.encodeToString(RPCResponse(id: id, result: result, error: error)))
        } catch {
            throw GatewayError.transportClosed("send failed: \(error)")
        }
        openServerRequests.removeValue(forKey: id)
    }

    private func settle(id: RPCID, _ result: Result<JSONValue?, Error>) {
        guard let call = pending.removeValue(forKey: id) else { return }  // late answer after a timeout
        call.signal.settle(result)
    }

    private func expire(id: RPCID, method: String, seconds: TimeInterval) {
        guard let call = pending.removeValue(forKey: id) else { return }
        call.signal.settle(.failure(GatewayError.timeout(method: method, seconds: seconds)))
    }

    private func failAllPending(_ error: Error) {
        let calls = Array(pending.values)
        pending.removeAll()
        for call in calls { call.signal.settle(.failure(error)) }
    }

    private func failReady(_ error: Error) {
        let signal = readySignal
        readySignal = nil
        signal?.settle(.failure(error))
    }

    private func expireReady(generation: Int) {
        guard generation == connectionGeneration, !sawReady else { return }
        failReady(GatewayError.handshakeTimedOut)
    }

    private func nextRequestID() -> Int64 {
        nextRequestIDSuffix += 1
        return nextRequestIDSuffix
    }

    // MARK: - Connection lifecycle

    private func beginConnection() -> Int {
        connectionGeneration += 1
        pump?.cancel()
        pump = nil
        // A new dial owns the keepalive from here; the old socket's tick must not ping the new one
        // before its handshake has finished.
        stopKeepalive()
        // Never drop a live socket on the floor: a released `URLSessionWebSocketTask` is closed by
        // the OS as 1001 "client closed" while the gateway still believes it is attached, so a turn
        // in flight streams into nothing. Close it deliberately — the bytes cost nothing and the
        // gateway then re-attaches on the next resume instead of publishing to a dead peer.
        if let replaced = transport {
            transport = nil
            Task { await replaced.disconnect(reason: "connection replaced") }
        }
        sawReady = false
        failReady(GatewayError.transportClosed("connection replaced"))
        return connectionGeneration
    }

    /// Retire the current socket without touching the reconnect policy or the pending set.
    private func dropConnection(reason: String) async {
        connectionGeneration += 1
        pump?.cancel()
        pump = nil
        sawReady = false
        let closing = transport
        transport = nil
        await closing?.disconnect(reason: reason)
    }

    private func connectionLost(reason: String) -> Bool {
        failReady(GatewayError.transportClosed(reason))
        failAllPending(GatewayError.transportClosed(reason))
        transport = nil
        stopKeepalive()
        // `openServerRequests` deliberately survives: the agent is still blocked on those questions,
        // and the resume after the reconnect reconciles them (delivering the ones this app has not
        // seen, tearing down the ones the backend no longer waits on).

        guard !isIntentionalDisconnect, policy.enabled else {
            setState(.closed(reason: reason))
            return false
        }
        scheduleReconnect(after: reason)
        return false
    }

    private func scheduleReconnect(after reason: String) {
        guard reconnectTask == nil else { return }
        reconnectGeneration += 1
        let generation = reconnectGeneration
        reconnectTask = Task { [weak self] in
            await self?.runReconnect(after: reason, generation: generation)
        }
    }

    private func runReconnect(after reason: String, generation: Int) async {
        // Only the current reconnect clears the slot: a cancelled one finishing late must not wipe
        // the handle of the attempt that replaced it.
        defer {
            if generation == reconnectGeneration { reconnectTask = nil }
        }
        var attempt = 0
        while attempt < policy.maxAttempts {
            attempt += 1
            if isIntentionalDisconnect || Task.isCancelled { return }
            let delay = min(policy.initialDelay * pow(policy.multiplier, Double(attempt - 1)), policy.maxDelay)
            setState(.reconnecting(attempt: attempt))
            if delay > 0 {
                try? await Task.sleep(nanoseconds: Self.nanoseconds(delay))
            }
            if isIntentionalDisconnect || Task.isCancelled { return }
            do {
                try await performConnect(retrying: true)
                try await restoreAfterReconnect()
                return
            } catch {
                if isIntentionalDisconnect || Task.isCancelled { return }
            }
        }
        let message = "could not reconnect to the gateway (\(reason))"
        setState(.failed(message))
    }

    /// Re-attach, then replay the gap.
    ///
    /// `session.resume` is not optional here: the gateway routes a session's events to the transport
    /// it last attached, so a plain reconnect without a resume keeps writing to the dead socket.
    /// The resume reply is also the only place `inflight` (the turn half-written when we dropped)
    /// and `open_requests` (questions still blocking the agent) are restated in full.
    private func restoreAfterReconnect() async throws {
        guard let storedID = attachedStoredID else { return }
        let previousRuntimeID = attachedRuntimeID
        let watermark = previousRuntimeID.flatMap { watermarks[$0] }

        let resumed = try await performResume(storedID, profile: boundProfile)
        // A different runtime id is a different backend process: every question the old one was
        // blocked on died with it, so nothing it asked is still answerable.
        if let previous = previousRuntimeID, previous != resumed.runtimeID {
            for id in Array(openServerRequests.keys) {
                openServerRequests.removeValue(forKey: id)
                yield(.requestCancelled(id: id, reason: "resolved"))
            }
        }
        attach(resumed, announced: true)
        // Missed deltas, when the backend is the same process (same replay epoch) and the ring has
        // not truncated. Everything else means "you cannot patch this incrementally" and the app is
        // told to refetch — a silent, stale transcript is worse than a reload.
        guard let watermark,
              let epoch = replayEpoch,
              watermark.epoch == epoch,
              previousRuntimeID == resumed.runtimeID else {
            yield(.sessionUpdated(resumed.runtimeID))
            return
        }
        do {
            let replay = try await replaySurvivingOneAbort(session: resumed.runtimeID,
                                                           lastSeen: watermark.seq)
            if replay.truncated || (replay.epoch != epoch && !replay.epoch.isEmpty) {
                yield(.sessionUpdated(resumed.runtimeID))
                return
            }
            for event in replay.events { handleEvent(event) }
            watermarks[resumed.runtimeID] = Watermark(seq: replay.latestSeq, epoch: epoch)
        } catch {
            yield(.sessionUpdated(resumed.runtimeID))
            yield(.error(session: attributedSession(resumed.runtimeID),
                         code: nil,
                         message: "event replay failed: \(error)"))
        }
    }

    private func eventReplay(session: SessionID, lastSeen: Int) async throws -> GatewayPayloadDecoder.EventReplay {
        let result = try await perform(.sessionEventsSince,
                                       params: .object(["session_id": .string(session),
                                                        "last_seen": .int(Int64(lastSeen))]),
                                       timeout: timeouts.call)
        return try GatewayPayloadDecoder.eventReplay(result)
    }

    /// `session.events.since` once, retried once when the send itself was aborted.
    ///
    /// The replay is the first call on a socket that was just dialled, and the owner's log has the
    /// case where the write of that call died on the new socket
    /// (`event replay failed: transportClosed("Software caused connection abort")`, errno 53) — the
    /// old path aborting just as the replacement came up. One retry turns that into a patched
    /// transcript; without it the app is told to reload a whole conversation because one frame was
    /// lost. A second failure is reported exactly as before, because a reload is the honest answer
    /// when the socket will not carry the question.
    private func replaySurvivingOneAbort(session: SessionID,
                                         lastSeen: Int) async throws -> GatewayPayloadDecoder.EventReplay {
        do {
            return try await eventReplay(session: session, lastSeen: lastSeen)
        } catch let error as GatewayError {
            guard Self.isAbortedSend(error) else { throw error }
            try? await Task.sleep(nanoseconds: 250_000_000)
            return try await eventReplay(session: session, lastSeen: lastSeen)
        }
    }

    /// Failures that mean "this write never left the socket", as opposed to an answer.
    static func isAbortedSend(_ error: GatewayError) -> Bool {
        switch error {
        case .notConnected, .transportClosed: return true
        default: return false
        }
    }

    // MARK: - Idle keepalive

    /// Start asking an otherwise silent socket whether anyone is still there.
    ///
    /// One task per open connection, cancelled by `beginConnection`, `connectionLost` and
    /// `disconnect` — the three ways a socket stops existing. It sleeps first: the handshake has
    /// just carried frames, so the first tick is only due after a whole idle interval.
    private func startKeepalive() {
        stopKeepalive()
        lastTrafficAt = Date()
        keepaliveTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: Self.nanoseconds(Self.keepaliveInterval))
                if Task.isCancelled { return }
                guard let self else { return }
                await self.keepaliveTick()
            }
        }
    }

    private func stopKeepalive() {
        keepaliveTask?.cancel()
        keepaliveTask = nil
    }

    /// One idle check. Silent when the socket is not open or has carried a frame inside the last
    /// interval; otherwise one `ping`, so no proxy or NAT in the middle gets a whole idle window to
    /// close the connection in (see `keepaliveInterval`).
    private func keepaliveTick() async {
        guard case .open = stateBox.current, sawReady else { return }
        // A call already waiting on a slow host is not idleness: a `session.resume` holds the
        // engine's projection for seconds (measured 6.2 s, more under load) and a ping queued behind
        // one would time out into a drop of a socket that is working. There is nothing to keep warm
        // while something is on the wire anyway.
        guard pending.isEmpty, resumeFlights.isEmpty else { return }
        guard Date().timeIntervalSince(lastTrafficAt) >= Self.keepaliveInterval else { return }
        do {
            _ = try await perform(.ping, params: .object([:]), timeout: timeouts.call)
        } catch {
            // The socket could not carry a four-byte question: it is dead whatever the state box
            // still says. Hand it to the same path a transport failure takes, so the reconnect
            // ladder (and its `reconnecting` line) does the talking.
            guard case .open = stateBox.current else { return }
            _ = connectionLost(reason: "keepalive failed: \(error)")
        }
    }

    private func performResume(_ id: SessionID, profile: String?) async throws -> GatewayPayloadDecoder.Resume {
        var params: [String: JSONValue] = ["session_id": .string(id)]
        // A stored id is only resolvable inside its bot on a multiplexed gateway; omitting this is
        // "4007 session not found" even for a session the same socket created a second earlier.
        if let profile, !profile.isEmpty { params["profile"] = .string(profile) }
        let result = try await perform(.sessionResume,
                                       params: .object(params),
                                       timeout: timeouts.sessionResume)
        return try GatewayPayloadDecoder.sessionResume(result, requestedID: id)
    }

    private func attach(_ resumed: GatewayPayloadDecoder.Resume, announced: Bool) {
        attachedRuntimeID = resumed.runtimeID
        attachedStoredID = resumed.storedID
        lastSnapshot = resumed.resume
        reconcileOpenRequests(resumed.resume.openRequests, announced: announced)
    }

    /// Bring the client's open-question set in line with an authoritative `open_requests` list.
    ///
    /// A question the app already had is not delivered twice (the gateway's own replay re-delivers
    /// "as if newly arrived", and a reducer that appends blindly would draw two approval cards); a
    /// question the backend no longer lists was answered or withdrawn while we were away, so the
    /// card is torn down rather than left waiting on an agent that moved on.
    private func reconcileOpenRequests(_ requests: [ServerRequest], announced: Bool) {
        let listed = Set(requests.map(\.id))
        for request in requests where openServerRequests[request.id] == nil {
            openServerRequests[request.id] = request
            if announced { yield(.request(request)) }
        }
        let stale = Array(openServerRequests.keys).filter { !listed.contains($0) }
        for id in stale {
            openServerRequests.removeValue(forKey: id)
            if announced { yield(.requestCancelled(id: id, reason: "resolved")) }
        }
    }

    // MARK: - Plumbing

    private func setState(_ new: TransportState) {
        stateBox.set(new)
        yield(.state(new))
    }

    private func yield(_ event: ClientEvent) {
        eventHub.yield(event)
    }

    private static func rewindError(_ error: GatewayError) -> GatewayError {
        guard case .rpc(let rpc) = error else { return error }
        switch rpc.code {
        case 4028: return .needsEmptyTranscriptConfirmation(rpc.message)
        case 4033: return .needsDeepCutConfirmation(rpc.message)
        default: return error
        }
    }

    private static func nanoseconds(_ seconds: TimeInterval) -> UInt64 {
        guard seconds > 0, seconds.isFinite else { return 0 }
        return UInt64(min(seconds * 1_000_000_000, 9_000_000_000_000_000_000))
    }

    /// Arms a one-shot timer; `nil` when the caller asked for no bound at all.
    private static func armTimer(seconds: TimeInterval,
                                 _ body: @escaping @Sendable () async -> Void) -> Task<Void, Never>? {
        guard seconds > 0, seconds.isFinite else { return nil }
        let delay = nanoseconds(seconds)
        return Task.detached {
            try? await Task.sleep(nanoseconds: delay)
            guard !Task.isCancelled else { return }
            await body()
        }
    }
}

#if canImport(Darwin)
extension GatewayClient {
    /// The real thing: a WebSocket per connection, a fresh one per reconnect so each gets its own
    /// single-use ticket from `urlProvider`.
    ///
    /// Darwin-only: `URLSessionWebSocketTask` has no Linux counterpart, and the Linux build exists
    /// to typecheck the protocol core against a fake transport.
    public static func webSocket(urlProvider: @escaping GatewayTransport.URLProvider,
                                 session: URLSession = .shared,
                                 sessionPointer: BotSessionPointerStore? = nil,
                                 timeouts: Timeouts = Timeouts(),
                                 reconnect: ReconnectPolicy = ReconnectPolicy()) -> GatewayClient {
        GatewayClient(makeTransport: {
            GatewayTransport(urlProvider: urlProvider, session: session).bridge()
        }, sessionPointer: sessionPointer, timeouts: timeouts, reconnect: reconnect)
    }
}
#endif
