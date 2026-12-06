import Foundation

// MARK: - What the app can ask for

/// Every capability the shells use, in one place, with the daemon route that serves it.
///
/// Dunebot is a harness-only host: every bot runs through the daemon's HTTP surface, and there is
/// no second transport to fall back to. This table is the one answer to "what route does this
/// feature take?" — `duned/src/main.rs` is the authority for the strings.
///
/// A new capability is added here first: one case and one `hostRoute` arm. Swift's exhaustiveness
/// check is what makes "one place" true — a case without an arm does not compile.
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

    // What a bot is, and what it remembers.
    case botSoul
    case botMemory

    // The host's own logins for its drivers.
    case providers
    case credentials

    // The conversation's own lifecycle: one endless conversation per bot, served by the daemon.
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

    // What a bot runs on its own, on a schedule.
    case routines
}

// MARK: - Support

public extension HostRoute {

    /// Where a call goes, decided in one place.
    enum Path: Equatable, Sendable {
        /// The daemon's HTTP route (the string is the table's own `hostRoute`).
        case host(String)
        /// The route the host cannot serve, with the sentence a caller shows instead.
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

    /// The daemon route that serves this capability.
    var hostRoute: String? {
        switch self {
        case .botsList: return "GET /v1/bots"
        case .botCreate: return "POST /v1/bots"
        case .botEdit: return "PATCH /v1/bots/{bot}"
        case .botDelete: return "DELETE /v1/bots/{bot}"
        case .transcript: return "GET /v1/bots/{bot}/messages"
        case .send: return "POST /v1/bots/{bot}/messages"
        case .cancel: return "POST /v1/bots/{bot}/stop"
        case .answer: return "POST /v1/bots/{bot}/messages/{turn}/answer"
        case .attach: return "POST /v1/bots/{bot}/attachments"
        // A bot's soul and its memory are one resource: the persona
        // (`GET|PUT /v1/bots/{bot}/instructions`) and one named document behind it.
        case .botSoul: return "GET|PUT /v1/bots/{bot}/instructions"
        case .botMemory: return "GET|PUT /v1/bots/{bot}/instructions/{name}"
        // The harness surface: the host's own login per driver.
        case .providers: return "GET /v1/harness/providers"
        case .credentials: return "POST /v1/harness/{driver}/credentials"
        case .sessionsList: return "GET /v1/bots/{bot}/messages"
        // The lifecycle verbs are the daemon's own (`duned/src/conversation.rs`). A title and a
        // hidden flag are two fields of the conversation, not two resources.
        case .sessionCreate: return "POST /v1/bots/{bot}/conversation/reset"
        case .sessionArchive: return "POST /v1/bots/{bot}/conversation/archive"
        case .sessionTitle, .sessionHidden: return "PATCH /v1/bots/{bot}/conversation"
        case .sessionCompress: return "POST /v1/bots/{bot}/conversation/compress"
        // A steer is a correction to a *turn*, so the route is addressed by turn.
        case .sessionSteer: return "POST /v1/bots/{bot}/messages/{turn}/steer"
        // `session.close` has no route: one endless conversation per bot, and archiving it is the
        // same act.
        case .sessionClose: return nil
        // A bot's instructions: its persona and the named documents behind it.
        case .skillsManage: return "GET|PUT /v1/bots/{bot}/instructions"
        // The host's own routine store: list, create, retitle/reschedule/enable (`PATCH`), delete
        // and run-now — `duned/src/routines_host.rs`.
        case .routines: return "GET|POST /v1/routines"
        }
    }

    /// Whether a person can operate this from a control in the UI (as opposed to plumbing the app
    /// runs on its own: a hidden flag, a steer the composer never sends).
    var isUserControl: Bool {
        switch self {
        case .botsList, .botCreate, .botEdit, .botDelete: return true
        case .transcript, .send, .cancel, .answer, .attach: return true
        case .botSoul, .botMemory, .providers, .credentials: return true
        case .sessionsList: return true
        case .sessionCreate, .sessionCompress, .sessionTitle, .sessionArchive, .sessionSteer: return true
        case .sessionClose, .sessionHidden: return false
        case .skillsManage: return true
        case .routines: return true
        }
    }

    /// One short sentence for a control this host cannot serve. Shown as the disabled item's text.
    var reason: String {
        switch self {
        case .sessionClose:
            return "A Dunebot conversation is archived rather than closed."
        case .sessionSteer:
            return "Steering needs a turn that is running on this host."
        default:
            return "This host cannot serve that."
        }
    }

    /// Where a call to this capability goes.
    func path() -> Path {
        guard let route = hostRoute else { return .unavailable(reason) }
        return .host(route)
    }

    /// How a shell draws the control for this capability.
    func presentation() -> Presentation {
        if hostRoute == nil { return isUserControl ? .disabled(reason: reason) : .hidden }
        return .available
    }
}

// MARK: - Refusing, in words

/// A capability this host cannot serve.
///
/// Thrown before a call is composed, so a control with no route reads as the host's sentence
/// instead of a request that could only fail.
public struct HostRouteRefusal: Error, Equatable, LocalizedError, Sendable {
    public let route: HostRoute

    public init(_ route: HostRoute) {
        self.route = route
    }

    public var message: String { route.reason }
    public var errorDescription: String? { message }
}

// MARK: - A capability only an engine can serve

/// `503 engine_only` — the route the call asked for was the engine's, and this host has no engine
/// answering it. The sheets print `sentence` where a list would be, with no retry.
public struct EngineOnlyRefusal: Error, Equatable, LocalizedError, Sendable {
    /// The host's sentence, verbatim: it names the engine method the capability needs.
    public let sentence: String

    public init(sentence: String) {
        self.sentence = sentence
    }

    public var message: String { sentence }
    public var errorDescription: String? { sentence }
}
