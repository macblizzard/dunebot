import Foundation

// MARK: - The wire name

/// One JSON-RPC method name this client can put on the engine's socket.
///
/// Constructible only inside this file (`fileprivate init`), which is the whole point: the wire
/// names live in the table below and nowhere else, so a call site cannot invent one. That is what
/// makes `grep 'perform("'` a complete answer to "is any engine route still ad-hoc?" — after this
/// file, there is nothing left to grep for.
public struct EngineRPC: Hashable, Sendable, CustomStringConvertible {
    public let rawValue: String

    fileprivate init(_ raw: String) { self.rawValue = raw }

    public var description: String { rawValue }
}

// MARK: - What the app can ask for

/// Every capability the shells use, in one place, with the two ways to reach it.
///
/// The apps grew up on the engine's socket and then learned the daemon's HTTP routes one report at
/// a time — `profiles.list` here, `session.interrupt` there — so "which path does this feature
/// take, and what happens on a host with no engine?" had as many answers as there were files. This
/// table is the one answer:
///
/// * `hostRoute` — the daemon route that serves the capability, if one exists (`duned/src/main.rs`
///   is the authority for the strings; `docs/APP_ROUTING.md` repeats them for readers).
/// * `engineRPC` — the engine method the app used before there was a host route.
/// * `support` — whether the capability works on a host whose roster said `harness: true` and whose
///   engine route was refused.
///
/// A new capability is added here first: one case, three switch arms (`hostRoute`, `engineRPC`,
/// `support`) and one line in `docs/APP_ROUTING.md`. Swift's exhaustiveness check is what makes
/// "one place" true — a case without an arm does not compile.
public enum HostRoute: String, CaseIterable, Sendable {
    // The bot list and its lifecycle.
    case botsList
    case botCreate
    case botEdit
    case botDelete

    // One bot's conversation.
    case transcript
    case send
    case cancel
    case answer
    case attach

    // What a bot is, and what it remembers. Two editors the owner opens on both shells, and both of
    // them used to take a path the host could not serve (the engine's `profiles.configure` for the
    // soul, the bridge's `/v1/bots/{bot}/memory` for the memory — a 422 on this host's name rule
    // while the bot's own text sat untouched in its instruction documents).
    case botSoul
    case botMemory

    // The host's own logins for its drivers.
    case providers
    case credentials

    // The conversation's own lifecycle. What used to be the engine's session verbs: a Dunebot host
    // keeps one endless conversation per bot, so "another session", its name, its archive and its
    // compaction are the conversation's own verbs, served by the daemon from its own store.
    case sessionsList
    case sessionCreate
    case sessionArchive
    case sessionClose
    case sessionTitle
    case sessionSteer
    case sessionCompress
    case sessionHidden

    // A bot's own features.
    case skillsManage

    // What a bot runs on its own, on a schedule. The host has grown its own scheduler
    // (`duned/src/routines_host.rs`): these are no longer only the engine's `cron.manage`.
    case routines

    // The handshake.
    case capabilities
}

// MARK: - Support

public extension HostRoute {

    /// How a host serves this capability.
    ///
    /// The three states are the owner's words, and each one has a *behaviour*, not just a label:
    /// a `.host` route is used, an `.engineOnly` capability keeps its control (disabled, with the
    /// reason) on a host that has no engine, and an `unsupportedOnEngineFreeHost` capability is not
    /// shown there at all — it is not a degraded version of anything, it is a different model of
    /// what a conversation is.
    ///
    /// No capability is in the third state any more: `duned` grew the conversation verbs
    /// (`conversation.rs`) and the instructions routes (`instructions.rs`), so what was "the wrong
    /// shape for a host with one transcript" is now that host's own work. The state stays declared
    /// because the next capability with genuinely no equivalent needs a word for it — and a test
    /// asserts that nothing drifts back into it silently.
    enum Support: String, CaseIterable, Sendable {
        /// The daemon serves it over HTTP. Preferred for any bot the daemon owns, and the only
        /// route on a host with no engine.
        case host
        /// Only the engine can do it. No host route exists or is planned; on a host with no engine
        /// the control stays visible and disabled, saying why.
        case engineOnly
        /// Only the engine can do it, and it makes no sense on a host with no engine (a second
        /// conversation, an archive, a compaction of a transcript the daemon owns). Hidden there.
        case unsupportedOnEngineFreeHost
    }

    /// Which host this app is pointed at, as far as routing is concerned.
    enum HostKind: String, CaseIterable, Sendable {
        /// An engine answered this host's relay socket: every route is available.
        case withEngine
        /// The daemon alone: `GET /v1/bots` said `harness: true` and an engine route was refused.
        case engineFree
    }

    /// Where a call goes, decided in one place.
    enum Path: Equatable, Sendable {
        /// The daemon's HTTP route (the string is the table's own `hostRoute`).
        case host(String)
        /// The engine's socket, under the table's own wire name.
        case engine(EngineRPC)
        /// Neither: the host cannot serve this, and the caller must say so instead of dialling.
        case unavailable(String)
    }

    /// How a shell presents the control for this capability.
    enum Presentation: Equatable, Sendable {
        case available
        /// Offered, greyed out, with this sentence as its explanation.
        case disabled(reason: String)
        /// Not offered at all.
        case hidden
    }
}

// MARK: - The table

public extension HostRoute {

    /// The daemon route that serves this capability, or `nil` when only the engine can.
    ///
    /// The strings are the daemon's own (`duned/src/main.rs`); `Tests/test_engine_routes.py`
    /// asserts each one against the router so this table cannot drift from the host it describes.
    var hostRoute: String? {
        switch self {
        case .botsList: return "GET /v1/bots"
        case .botCreate: return "POST /v1/bots"
        case .botEdit: return "PATCH /v1/bots/{bot}"
        case .botDelete: return "DELETE /v1/bots/{bot}"
        case .transcript: return "GET /v1/bots/{bot}/messages"
        case .send: return "POST /v1/bots/{bot}/messages"
        case .cancel: return "POST /v1/bots/{bot}/messages/{turn}/cancel"
        case .answer: return "POST /v1/bots/{bot}/messages/{turn}/answer"
        case .attach: return "POST /v1/bots/{bot}/attachments"
        // A bot's soul and its memory are one resource on a Dunebot host: the persona
        // (`GET|PUT /v1/bots/{bot}/instructions`, `duned/src/instructions.rs`) and one named
        // document behind it. The bridge's `/v1/bots/{bot}/memory` is a *different* store with a
        // stricter name rule (it answered 422 for the names these apps show), which is why the
        // memory pane reads and writes `instructions/memory` instead.
        case .botSoul: return "GET|PUT /v1/bots/{bot}/instructions"
        case .botMemory: return "GET|PUT /v1/bots/{bot}/instructions/{name}"
        // The harness surface. The strings track the daemon's router in this tree; the harness
        // branch (`feat/three-harnesses`) moves it to `GET /v1/providers` with a login per driver,
        // and both lines move with it.
        case .providers: return "GET /v1/harness/providers"
        case .credentials: return "POST /v1/harness/{driver}/credentials"
        case .sessionsList: return "GET /v1/bots/{bot}/messages"
        // The four lifecycle verbs are the daemon's own (`duned/src/conversation.rs`,
        // docs/CONVERSATIONS.md). Two of them share one route: a title and a hidden flag are two
        // fields of the conversation, not two resources.
        case .sessionCreate: return "POST /v1/bots/{bot}/conversation/reset"
        case .sessionArchive: return "POST /v1/bots/{bot}/conversation/archive"
        case .sessionTitle, .sessionHidden: return "PATCH /v1/bots/{bot}/conversation"
        case .sessionCompress: return "POST /v1/bots/{bot}/conversation/compress"
        // A steer is a correction to a *turn*, so the route is addressed by turn rather than by
        // conversation. The host answers `202` when it recorded it and `501 steer_unsupported`
        // when the driver has not been seen queueing a second prompt — and the app calls this
        // route either way, so a driver that learns to steer needs no app change.
        case .sessionSteer: return "POST /v1/bots/{bot}/messages/{turn}/steer"
        // A bot's instructions: its persona and the named documents behind it. One resource, two
        // names — `{name}` is `persona` or a document slug.
        case .skillsManage: return "GET|PUT /v1/bots/{bot}/instructions"
        // The host's own routine store: list, create, retitle/reschedule/enable (`PATCH`), delete
        // and run-now — `duned/src/routines_host.rs`. The per-bot route
        // (`GET|POST /v1/bots/{bot}/routines`, the engine's `cron.manage` translation) is the
        // *fallback*, reached only when the host answers `engine_only` or 404 — an older daemon,
        // or a host whose routines live in the engine. See `hostFallbackRoute`.
        case .routines: return "GET|POST /v1/routines"
        case .sessionClose, .capabilities:
            // `session.close` and the handshake are the engine's own: there is no "close" for a
            // conversation the daemon keeps (archiving it is the same act, and that route exists),
            // and `client.capabilities` is a frame on a socket this host does not have.
            return nil
        }
    }

    /// The route this capability falls back to when the host's own answer is `engine_only` or
    /// `404` — an older daemon that does not know the host store yet, or one that can only point
    /// at the engine. `nil` for a capability with no second door.
    ///
    /// The routines call sites are the one consumer: ask `hostRoute` first, and only this, and
    /// only on those two refusals (`Tests/test_host_routines.py` pins the precedence). A refusal
    /// of any other shape is the host's own answer and travels as-is.
    var hostFallbackRoute: String? {
        switch self {
        case .routines: return "GET|POST /v1/bots/{bot}/routines"
        default: return nil
        }
    }

    /// The engine method this capability used before there was a host route.
    ///
    /// `nil` where the engine's answer is not an RPC at all (`answer` is the JSON-RPC *response*
    /// the app sends; `botMemory`, `providers`, `credentials` and `botDelete` were always HTTP
    /// routes — the bridge's `/v1/bots/{bot}/memory` for the first of those).
    var engineRPC: EngineRPC? {
        switch self {
        case .botsList: return .profilesList
        case .botCreate: return .profilesCreate
        case .botEdit: return .profilesConfigure
        case .botDelete: return nil
        case .transcript: return .sessionResume
        case .send: return .promptSubmit
        case .cancel: return .sessionInterrupt
        case .answer: return nil
        case .attach: return .fileAttach
        // A bot's soul used to be `profiles.configure`'s `soul` field, and that is still the
        // engine's answer for a profile the engine holds. On a host with no engine there is no
        // profile: the persona in `binding.json` is the same text, reached by a route.
        case .botSoul: return .profilesConfigure
        case .botMemory: return nil
        case .providers, .credentials: return nil
        case .sessionsList: return .sessionList
        case .sessionCreate: return .sessionCreate
        case .sessionArchive: return .sessionArchive
        case .sessionClose: return .sessionClose
        case .sessionTitle: return .sessionTitle
        case .sessionSteer: return .sessionSteer
        case .sessionCompress: return .sessionCompress
        case .sessionHidden: return .sessionSetHidden
        case .skillsManage: return .skillsManage
        // No socket frame: an engine bot's schedules are still the engine's `cron.manage`, but the
        // client reaches them over HTTP through the bridge's per-bot proxy route, never over this
        // socket. Declaring an RPC here would name a frame nothing sends.
        case .routines: return nil
        case .capabilities: return .clientCapabilities
        }
    }

    /// Every wire name this capability can speak — one for almost all of them.
    ///
    /// A transcript is read by two engine methods (`session.resume` carries it whole,
    /// `session.history` pages it) and an attachment is two (`file.attach` for a staged file,
    /// `image.attach_bytes` for a picture), so the table records the whole set and
    /// `Tests/test_engine_routes.py` checks it against the adapter's call sites.
    var engineRPCs: [EngineRPC] {
        switch self {
        case .transcript: return [.sessionResume, .sessionHistory, .sessionEventsSince]
        case .attach: return [.fileAttach, .imageAttachBytes]
        // A bot's settings are read before they are written, and the model field is chosen from a
        // catalogue: three more names for the one resource `PATCH /v1/bots/{bot}` already owns.
        case .botEdit: return [.profilesConfigure, .profilesDescribe, .modelOptions]
        // The hub's live ids are the session list's own answer (`session.active_list`).
        case .sessionsList: return [.sessionList, .sessionActiveList]
        // The handshake, whole: what this client can do, and whether the socket is still there.
        case .capabilities: return [.clientCapabilities, .ping]
        default: return engineRPC.map { [$0] } ?? []
        }
    }

    /// Every transport method that performs an engine RPC, and the capability it carries.
    ///
    /// The table answered *which routes exist* but not *who may dial them*, so a typed helper could
    /// sit outside it and still call the engine: `configureSoul` was exactly that, and a soul save on
    /// a host with no engine reported a failure over a route that worked. The table is now the whole
    /// inventory in both directions — a wire method with no capability, or a capability nobody
    /// calls, is a red test (`Tests/test_wire_surface_inventory.py` derives this set out of
    /// `GatewayClientActor` and fails if the two disagree).
    ///
    /// A method belongs to the capability whose `engineRPCs` contains the wire name it sends; when a
    /// method sends more than one (`attach` picks `file.attach` or `image.attach_bytes`) the
    /// capability lists both. Transport plumbing with no capability of its own is folded into the
    /// one it serves: the event replay is the transcript's, the keepalive is the handshake's.
    static let engineMethods: [String: HostRoute] = [
        // The roster, and the one create.
        "listBots": .botsList,
        "canonicalBotChat": .botsList,
        "createProfile": .botCreate,
        // One bot's settings: described, and each field written.
        "describeProfile": .botEdit,
        "configureDescription": .botEdit,
        "configureModel": .botEdit,
        "configureFeatures": .botEdit,
        "modelCatalog": .botEdit,
        "modelOptions": .botEdit,
        // The soul, which on a host with no engine is the persona.
        "configureSoul": .botSoul,
        // One bot's skills index.
        "availableSkills": .skillsManage,
        // The conversation: its transcript, its events, its sends.
        "performResume": .transcript,
        "history": .transcript,
        "historyPage": .transcript,
        "eventReplay": .transcript,
        "submit": .send,
        "rewind": .send,
        "steer": .sessionSteer,
        "interrupt": .cancel,
        "attach": .attach,
        // The conversation's own lifecycle.
        "listSessions": .sessionsList,
        "botChatRow": .sessionsList,
        "liveSessionIDs": .sessionsList,
        "createSession": .sessionCreate,
        "createCanonicalSession": .sessionCreate,
        "titleSession": .sessionTitle,
        "archiveSession": .sessionArchive,
        "unarchiveSession": .sessionArchive,
        "closeSession": .sessionClose,
        "compress": .sessionCompress,
        "setSessionHidden": .sessionHidden,
        // The handshake.
        "ping": .capabilities,
        "advertiseCapabilities": .capabilities,
        "keepaliveTick": .capabilities,
    ]

    /// Whether a person can operate this from a control in the UI (as opposed to plumbing the app
    /// runs on its own: the handshake, a hidden flag, a steer the composer never sends).
    var isUserControl: Bool {
        switch self {
        case .botsList, .botCreate, .botEdit, .botDelete: return true
        case .transcript, .send, .cancel, .answer, .attach: return true
        case .botSoul, .botMemory, .providers, .credentials: return true
        case .sessionsList: return true
        // New conversation, compact, rename, archive and a correction into a running turn are all
        // things a person presses; the hidden flag is the roster's, not a control's.
        case .sessionCreate, .sessionCompress, .sessionTitle, .sessionArchive, .sessionSteer: return true
        case .sessionClose, .sessionHidden: return false
        case .skillsManage: return true
        case .routines: return true
        case .capabilities: return false
        }
    }

    var support: Support {
        switch self {
        case .botsList, .botCreate, .botEdit, .botDelete,
             .transcript, .send, .cancel, .answer, .attach,
             .botSoul, .botMemory, .providers, .credentials,
             .sessionsList:
            return .host
        case .routines:
            // The host serves these from its own store (`duned/src/routines_host.rs`) — a Dunebot
            // host answers them with or without an engine. An engine bot on a host with an engine
            // keeps the engine's `cron.manage`, via `path(on:engineServed:)` and the per-bot
            // proxy route the transport names.
            return .host
        case .sessionCreate, .sessionArchive, .sessionTitle, .sessionCompress, .sessionHidden,
             .skillsManage:
            // The daemon serves these from its own store: one conversation per bot, its title, its
            // archive and its compaction, and the persona and documents behind its turns. A host
            // with no engine gets the same verbs as a host with one — that is the whole point of
            // the routes in `duned/src/conversation.rs` and `duned/src/instructions.rs`.
            return .host
        case .sessionSteer:
            // A route the app *calls*, not one it pre-judges: the host answers `202` when the
            // running turn took the correction and `501 steer_unsupported` when its driver has not
            // been observed queueing a second prompt. The refusal is the host's own sentence, so a
            // driver that gains steering needs no app change.
            return .host
        case .sessionClose, .capabilities:
            // Worth offering on a host that has an engine, and worth explaining on one that does
            // not: closing a session and the handshake are frames on a socket.
            return .engineOnly
        }
    }

    /// One short sentence for a control this host cannot serve. Shown as the disabled item's text.
    var reason: String {
        switch self {
        case .skillsManage:
            return "A bot's instructions live in the agent engine, and this host has none."
        case .sessionSteer:
            return "Steering needs a turn that is running on this host."
        case .routines:
            return "This host does not serve routines, and it has no engine that does."
        case .sessionClose, .capabilities:
            return "This needs the agent engine."
        default:
            return "This host cannot serve that."
        }
    }

    /// Where a call to this capability goes, given how the host and the bot are served.
    ///
    /// - Parameters:
    ///   - engine: `.engineFree` for a host whose roster said `harness: true` and whose engine
    ///     route was refused.
    ///   - engineServed: whether *this bot* is the engine's (a profile) rather than the daemon's
    ///     (a harness binding). A host-capability with no engine RPC is the bridge's either way.
    func path(on engine: HostKind, engineServed: Bool) -> Path {
        switch support {
        case .host:
            guard let route = hostRoute else { return .unavailable(reason) }
            // The host route is the daemon's; it answers for a harness bot on any host, and for
            // every bot on a host with no engine. An engine bot keeps the engine's own path for
            // the capabilities that write profile state — the daemon's PATCH edits a binding, and
            // an engine bot has none.
            if engineServed, let rpc = engineRPC { return .engine(rpc) }
            return .host(route)
        case .engineOnly, .unsupportedOnEngineFreeHost:
            guard engine == .withEngine, let rpc = engineRPC else {
                return .unavailable(reason)
            }
            return .engine(rpc)
        }
    }

    /// How a shell draws the control for this capability.
    func presentation(on engine: HostKind) -> Presentation {
        switch support {
        case .host:
            return .available
        case .engineOnly:
            guard engine == .engineFree else { return .available }
            // A control that exists but cannot work here says so; plumbing the app runs on its own
            // is simply not drawn (there is nothing for a person to press).
            return isUserControl ? .disabled(reason: reason) : .hidden
        case .unsupportedOnEngineFreeHost:
            guard engine == .engineFree else { return .available }
            // Hidden rather than disabled: the feature is not unavailable here, it is the wrong
            // model for a host that keeps one conversation per bot.
            return .hidden
        }
    }
}

// MARK: - The wire names the table knows

public extension EngineRPC {
    static let ping = EngineRPC("ping")
    static let profilesList = EngineRPC("profiles.list")
    static let profilesCreate = EngineRPC("profiles.create")
    static let profilesConfigure = EngineRPC("profiles.configure")
    static let profilesDescribe = EngineRPC("profiles.describe")
    static let sessionList = EngineRPC("session.list")
    static let sessionActiveList = EngineRPC("session.active_list")
    static let sessionResume = EngineRPC("session.resume")
    static let sessionHistory = EngineRPC("session.history")
    static let sessionEventsSince = EngineRPC("session.events.since")
    static let sessionCreate = EngineRPC("session.create")
    static let sessionArchive = EngineRPC("session.archive")
    static let sessionClose = EngineRPC("session.close")
    static let sessionTitle = EngineRPC("session.title")
    static let sessionSteer = EngineRPC("session.steer")
    static let sessionInterrupt = EngineRPC("session.interrupt")
    static let sessionCompress = EngineRPC("session.compress")
    static let sessionSetHidden = EngineRPC("session.set_hidden")
    static let promptSubmit = EngineRPC("prompt.submit")
    static let fileAttach = EngineRPC("file.attach")
    static let imageAttachBytes = EngineRPC("image.attach_bytes")
    static let modelOptions = EngineRPC("model.options")
    static let skillsManage = EngineRPC("skills.manage")
    /// The engine's cron — reached, for a routines call, through the bridge's per-bot proxy route
    /// (`/v1/bots/{bot}/routines`), never as a socket frame this client dials itself.
    static let clientCapabilities = EngineRPC("client.capabilities")
}

// MARK: - Refusing, in words

/// A capability this host cannot serve.
///
/// Thrown instead of letting a call reach a socket that is not there, because the two failures read
/// differently to a person: "not connected" over a host that answered every request until this one
/// is the bug the routing table exists to end. Anything drawing this says the host's own sentence.
public struct HostRouteRefusal: Error, Equatable, LocalizedError, Sendable {
    public let route: HostRoute

    public init(_ route: HostRoute) {
        self.route = route
    }

    public var message: String {
        // `unavailable` on either kind means the same thing to a reader: this capability has no
        // route on this host.
        route.reason
    }

    public var errorDescription: String? { message }
}

// MARK: - A capability only an engine can serve

/// `503 engine_only` — the route the call asked for is the engine's, and this host has no engine
/// answering it.
///
/// For routines this is now a *fallback* condition, not the feature's absence: the host has its own
/// scheduler (`duned/src/routines_host.rs`), and a call only reaches the engine's `cron.manage`
/// proxy — and can only be answered with this refusal — when the host store could not serve the
/// call and the per-bot route says the engine's is the only one. The sentence the host sends still
/// names `cron.manage`; a sheet prints it where a list would be — under no error banner, with no
/// retry, and with the create button gone, because there is genuinely no scheduler this app can
/// add a routine to.
public struct EngineOnlyRefusal: Error, Equatable, LocalizedError, Sendable {
    /// The host's sentence, verbatim: it names the engine method the capability needs.
    public let sentence: String

    public init(sentence: String) {
        self.sentence = sentence
    }

    public var message: String { sentence }
    public var errorDescription: String? { sentence }
}
