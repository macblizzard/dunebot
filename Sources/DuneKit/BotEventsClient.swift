import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// MARK: - Which path a bot's turns take

/// Where one bot's turns are served from.
///
/// **One bot, one path.** A bot carries `harness/binding.json` on the host or it does not, and that
/// one file decides everything: a bound bot's turns are the daemon's own HTTP turn
/// (`POST /v1/bots/{bot}/messages`, streamed on `GET /v1/bots/{bot}/events`) and an unbound bot's
/// are the engine's, delivered over the relay socket exactly as before. The two paths never share a
/// turn, so **neither may draw the other's frames**: a transcript that took a `message.delta` from
/// both would print every reply twice, and a `message.complete` from the path that did not run
/// would close a turn the other one is still writing.
///
/// The choice is the host's, asked once per bot with `GET /v1/bots/{bot}/turn` (`200` bound, `404`
/// not) and cached. It is never inferred from a frame and never guessed from a message: sending to
/// the wrong path is not a rendering bug, it is a lost turn.
public enum BotTurnRoute: String, Sendable, Equatable, CaseIterable {
    case relay
    case harness
}

// MARK: - Errors

public enum BotEventsError: Error, Sendable, Equatable, LocalizedError {
    /// The bot key was empty after trimming.
    case noBot
    /// The host answered with something that is not HTTP at all.
    case notHTTP
    /// A non-2xx the caller has to read: 404 for an unbound bot, 409 for a turn already running.
    case rejected(status: Int, detail: String?)
    /// `GET /v1/bots/{bot}/turn` answered 404: this bot has no harness binding, so the relay owns it.
    case notHarnessBacked
    /// `409 turn_running` — the bot is already answering. One turn per bot, by construction.
    case turnRunning
    /// No `message.start` has been seen for this bot, so there is no turn to answer into. An answer
    /// is never posted against a remembered or guessed id.
    case noTurn
    /// `409 request_not_waiting` — the row was answered, withdrawn, or was never this turn's. The
    /// card the app drew is stale, and a stale card must not read as consent.
    case notWaiting
    /// A 2xx whose body did not carry the shape the contract promises.
    case malformedResponse
    /// `404`/`405` on the provider-credential routes: this host is older than the feature. Said as
    /// "update the host" rather than as a failure, because nothing the person did was wrong.
    case providersUnavailable
    /// A refusal from the bot lifecycle routes (`POST`/`PATCH`/`DELETE /v1/bots…`) that the person
    /// has to act on: `409` a bot with that name exists, `422` a name the host will not take, an
    /// unknown driver, a bad model, a turn still running.
    ///
    /// **The host's sentence, not a paraphrase.** The route answers `{"detail": …, "code": …}`
    /// (`duned/src/bot_admin.rs`), and the app used to swallow it: a create refused with
    /// "a bot called `aria` already exists on this host" reached the sheet as a generic failure, so
    /// the person could not tell a duplicate from a broken host. `message` is that sentence.
    case hostRefused(status: Int, detail: String)

    public var message: String {
        switch self {
        case .noBot:
            return "no bot was named for the turn stream"
        case .notHTTP:
            return "the host's turn answer was not HTTP"
        case .rejected(let status, let detail):
            if let detail, !detail.isEmpty { return "the host refused the turn (\(status)): \(detail)" }
            return "the host refused the turn (\(status))"
        case .notHarnessBacked:
            return "this bot's turns run on the relay, not the harness"
        case .turnRunning:
            return "the bot is already answering a turn — wait for it, or stop it"
        case .noTurn:
            return "no turn has started for this bot yet"
        case .notWaiting:
            return "that request is no longer waiting"
        case .malformedResponse:
            return "the host's turn answer was not readable"
        case .providersUnavailable:
            return "this host does not take harness logins from an app yet — update it, or run `duned auth set` on the host"
        case .hostRefused(let status, let detail):
            // The route's own words, verbatim. A host that answered nothing readable still gets a
            // sentence, because silence is not an explanation.
            let sentence = detail.trimmingCharacters(in: .whitespacesAndNewlines)
            if !sentence.isEmpty { return sentence }
            return "the host refused the request (\(status))"
        }
    }

    public var errorDescription: String? { message }

    /// The one failure the UI shows as a neutral acknowledgement rather than an error: the row is
    /// gone, which is an ordinary race between two devices, not something the person has to fix.
    public var isStaleRequest: Bool { self == .notWaiting }
}

// MARK: - Frames

/// One `text/event-stream` frame: the `event:` name, the joined `data:` lines, and the `id:` when
/// the daemon sent one (axum omits it today; honouring it costs nothing and is what makes
/// `Last-Event-ID` resume possible the day the route starts numbering frames).
public struct BotEventFrame: Sendable, Equatable {
    public let event: String
    public let data: String
    public let id: String?

    public init(event: String = "message", data: String, id: String? = nil) {
        self.event = event
        self.data = data
        self.id = id
    }
}

/// A line-oriented `text/event-stream` parser, byte-correct across chunk boundaries.
///
/// Pure and synchronous on purpose: a server-sent stream is a sequence of lines, and the only part
/// worth testing without a socket is exactly this — the field grammar, the blank line that
/// dispatches, comments (`: keepalive`) that must not become frames, and a UTF-8 character split
/// across two network chunks. Line endings are LF or CRLF; a lone CR is not produced by axum and is
/// not guessed at.
public struct SSEFrameParser: Sendable {
    private var buffer = Data()
    private var dataLines: [String] = []
    private var eventName = ""
    private var frameID: String?
    private var retryHint: Int?

    /// The `id:` of the last frame that carried one — the value of the next `Last-Event-ID`.
    public private(set) var lastEventID: String?

    public init() {}

    /// The daemon's `retry:` hint in milliseconds, if it sent one.
    public var retryMilliseconds: Int? { retryHint }

    /// Feed a chunk of the response body. Returns every frame that chunk completed.
    public mutating func append(_ chunk: Data) -> [BotEventFrame] {
        buffer.append(chunk)
        var frames: [BotEventFrame] = []
        while let index = buffer.firstIndex(of: 0x0A) {
            let line = Data(buffer[buffer.startIndex..<index])
            buffer = Data(buffer[buffer.index(after: index)...])
            if let frame = consume(line: String(decoding: line, as: UTF8.self)) {
                frames.append(frame)
            }
        }
        return frames
    }

    /// Feed one line (without its newline). A frame is dispatched by the empty line that ends it.
    public mutating func consume(line raw: String) -> BotEventFrame? {
        var line = raw
        if line.hasSuffix("\r") { line.removeLast() }
        if line.isEmpty { return dispatch() }
        // A line that starts with a colon is a comment; axum's `KeepAlive` writes one, and a client
        // that turned it into a frame would show an empty message every fifteen seconds.
        if line.hasPrefix(":") { return nil }

        let field: String
        var value: String
        if let colon = line.firstIndex(of: ":") {
            field = String(line[line.startIndex..<colon])
            value = String(line[line.index(after: colon)...])
            // Exactly one leading space belongs to the grammar, not to the value.
            if value.hasPrefix(" ") { value.removeFirst() }
        } else {
            field = line
            value = ""
        }

        switch field {
        case "event": eventName = value
        case "data": dataLines.append(value)
        case "id": if !value.contains("\0") { frameID = value }
        case "retry": retryHint = Int(value)
        default: break // an unknown field is ignored, per the grammar
        }
        return nil
    }

    private mutating func dispatch() -> BotEventFrame? {
        defer {
            eventName = ""
            frameID = nil
            dataLines.removeAll(keepingCapacity: true)
        }
        // A blank line with no data is not a frame (a stray keepalive, or the blank line after one).
        guard !dataLines.isEmpty else { return nil }
        let data = dataLines.joined(separator: "\n")
        if let frameID { lastEventID = frameID }
        return BotEventFrame(event: eventName.isEmpty ? "message" : eventName,
                             data: data,
                             id: frameID)
    }
}

// MARK: - Frames → the events the apps already render

/// Turns the daemon's named SSE frames into the `ClientEvent` values `AppModel` already applies.
///
/// Nothing new is modelled here: `message.delta` becomes the same `.messageDelta` the relay's
/// `message.delta` notification becomes, `server_request` becomes the same `.request(ServerRequest)`
/// the relay's JSON-RPC request frame becomes, and `request.cancel` becomes the same
/// `.requestCancelled` — which the app already treats as a **withdrawal**, never as a deny. That is
/// the whole point of the mapping: the transcript, the approval cards, the clarify cards and the
/// secure-entry cards are drawn by the code that was already there.
public enum BotEventDecoder {
    /// Parse a frame's `data:` as JSON. `nil` for a body that is not JSON at all.
    public static func payload(_ frame: BotEventFrame) -> JSONValue? {
        guard let data = frame.data.data(using: .utf8) else { return nil }
        return try? JSONDecoder().decode(JSONValue.self, from: data)
    }

    /// The events one frame carries, attributed to `session`.
    ///
    /// `session` is the conversation the *app* has open for this bot, not the id the daemon writes
    /// in its own transcript: the daemon names `harness-<bot>`, and a pane keyed by the id its
    /// `session.resume` returned would otherwise drop every frame. The caller supplies the identity
    /// it draws under, exactly as `attributedSession` does for a relay frame that names no session.
    ///
    /// `nil` means "a frame this build does not model" and the caller emits `.unknown`; an empty
    /// array is a modelled frame with nothing to draw (`message.start`, `turn.idle`, `approval` —
    /// the daemon's own observation of an auto-answered permission).
    public static func events(frame: BotEventFrame, session: SessionID) -> [ClientEvent]? {
        // A body that is not JSON cannot be placed on a transcript; `nil` says "not modelled" and
        // the caller emits `.unknown` rather than pretending the frame was understood.
        guard let body = payload(frame) else { return nil }
        switch frame.event {
        case "message.start", "turn.idle", "approval", "cancel":
            // `message.start` is the turn id's only source (see `BotEventsClient.turnID(for:)`) and
            // `turn.idle` says the bot is free again; neither draws anything. `approval` is the
            // harness's own auto-answered permission — an observation, not a card.
            return []

        case "message.delta":
            guard let text = body["text"]?.stringValue, !text.isEmpty else { return [] }
            return [.messageDelta(session: session, text: text)]

        case "message.thought":
            // The model's reasoning, on a stream named for what it is: the daemon publishes an ACP
            // `agent_thought_chunk` as `message.thought` and never as `message.delta`, so reasoning
            // cannot land in the answer bubble. It goes exactly where the relay's `reasoning.delta`
            // goes — `.thinkingDelta`, folded under the reply.
            guard let text = body["text"]?.stringValue, !text.isEmpty else { return [] }
            return [.thinkingDelta(session: session, text: text)]

        case "message.done":
            // `text` is the daemon's final assistant row — the same words the deltas built, so a
            // completion that carries none still finalises with what the bubble already shows
            // (`AppModel` falls back to `streamedText`).
            return [.messageComplete(session: session, text: body["text"]?.stringValue ?? "")]

        case "tool.update":
            guard let callID = body["tool_call_id"]?.stringValue, !callID.isEmpty else { return [] }
            let title = body["title"]?.stringValue ?? ""
            let status = body["status"]?.stringValue ?? ""
            switch status {
            case "completed", "failed", "cancelled":
                return [.toolComplete(session: session,
                                      name: title.isEmpty ? nil : title,
                                      callID: callID,
                                      output: body["detail"]?.stringValue,
                                      ok: status == "completed",
                                      durationMS: nil)]
            default:
                // `pending` and `in_progress` both mean "this call is on screen and running"; the
                // app updates a card it already has rather than adding a second one.
                return [.toolStart(session: session,
                                   name: title,
                                   callID: callID,
                                   input: body["detail"]?.stringValue ?? "")]
            }

        case "server_request":
            // The frame *is* a JSON-RPC request (`{jsonrpc, id, method, params}`), built by the
            // daemon's `OwnerEvent::frame` for every surface so no two can drift. `jsonrpc` is
            // implied by the transport and not carried into `ServerRequest`.
            guard let id = RPCID(json: body["id"]),
                  let method = body["method"]?.stringValue, !method.isEmpty
            else { return [] }
            return [.request(ServerRequest(id: id,
                                           method: method,
                                           params: body["params"] ?? .object([:])))]

        case "request.cancel":
            // A withdrawal. The app removes the card and says nothing about consent — the harness
            // reads a refusal and the turn carries on.
            guard let id = RPCID(json: body["id"]) else { return [] }
            return [.requestCancelled(id: id, reason: body["reason"]?.stringValue)]

        case "error":
            // The partial words stay: a turn that died mid-answer keeps what it said, so the
            // completion below finalises the bubble with the deltas rather than leaving a turn
            // that streams forever. `error` first, so the reason is on screen before the row is
            // written.
            return [.error(session: session,
                           code: body["code"]?.intValue.map { Int($0) },
                           message: body["message"]?.stringValue ?? "the turn failed"),
                    .messageComplete(session: session, text: "")]

        default:
            return nil
        }
    }
}

// MARK: - Reconnect policy

/// The reconnect ladder for one bot's event stream.
///
/// A stream that ends — the daemon restarted, the network moved, a proxy cut an idle connection —
/// is re-dialled with an exponential pause, capped so a host that is down for an hour is asked
/// about twice a minute rather than a thousand times. The daemon's own `retry:` field, when present,
/// sets the base instead of the default, because that is the server saying what it can take.
public enum BotEventsBackoff {
    public static let initial: TimeInterval = 0.5
    public static let maximum: TimeInterval = 30

    public static func delay(attempt: Int, hint: TimeInterval? = nil) -> TimeInterval {
        let base = max(0.1, hint ?? initial)
        let steps = Double(max(0, attempt - 1))
        let raw = base * pow(2, min(steps, 16))
        return min(maximum, raw)
    }
}

// MARK: - One turn, as the daemon names it

/// The reply to `POST /v1/bots/{bot}/messages` for a harness bot:
/// `{bot, turn_id, session_id, status:"accepted"}`.
///
/// `turnID` is recorded for logging and for the 409 sentence only. The id an **answer** is posted
/// under comes from `message.start` on the stream (`BotEventsClient.turnID(for:)`), never from here:
/// the start event is the turn that is actually running, and a POST's id is only a claim that it
/// started.
public struct HarnessTurn: Sendable, Equatable {
    public let bot: String
    public let turnID: String
    public let sessionID: String?
    public let status: String

    public init(bot: String, turnID: String, sessionID: String? = nil, status: String = "accepted") {
        self.bot = bot
        self.turnID = turnID
        self.sessionID = sessionID
        self.status = status
    }
}

// MARK: - The client

/// Where a host is and the credential that speaks for this device: what `BotEventsClient.Endpoint`
/// answers.
///
/// Two fields, and neither is a ticket: the origin to build a route against, and the
/// `HostCredential` that mints the 300-second access token each request carries. The credential is
/// shared by every client this app builds for one host, so a token is minted once and refreshed on
/// the host's own schedule rather than per call site.
public struct HostEndpoint: Sendable {
    public let baseURL: URL
    public let credential: HostCredential

    public init(baseURL: URL, credential: HostCredential) {
        self.baseURL = baseURL
        self.credential = credential
    }
}

/// The daemon's HTTP turn path, as a client: a server-sent event stream in, a message out, an
/// answer back.
///
/// Three routes, all device-authenticated with the same bearer every other bridge call uses
/// (`duned/src/harness_turn.rs`, `docs/HARNESS.md`):
///
/// ```text
/// GET  /v1/bots/{bot}/events                      → text/event-stream of turn frames
/// GET  /v1/bots/{bot}/turn                        → {running, turn_id} | 404 (no binding)
/// POST /v1/bots/{bot}/messages                    → {turn_id, status:"accepted"} | 409 turn_running
/// POST /v1/bots/{bot}/messages/{turn_id}/answer    → {answered:true} | 409 request_not_waiting
/// GET    /v1/harness/providers                      → {drivers:[{driver,…,providers:[{provider,mask}]}]}
/// POST   /v1/harness/{driver}/credentials           → {…,mask,stored,configured,message} | 409 | 422
/// DELETE /v1/harness/{driver}/credentials/{provider} → {removed,configured:false} | 404
/// ```
///
/// The last three are the **host's** harness login, not a bot's: one credential per driver, shared by
/// every bot on the host (`docs/HARNESS.md`). They are here because they are the daemon's HTTP
/// surface and use the same bearer, and because a save screen is the only place a key should be
/// typed — never a chat message, never a shell.
///
/// No third-party dependency: `URLSession.bytes(for:)` is the stream, and `SSEFrameParser` is the
/// framing. Cancellation is the task's cancellation — `stop()` cancels the pump, which tears down
/// the connection the same way the socket's `disconnect()` does.
public actor BotEventsClient {
    /// Where the host is and the credential that speaks for this device.
    ///
    /// **Not a ticket.** This endpoint used to answer a freshly minted 30-second single-use
    /// `ws_ticket` per request, which worked only because `require_device` also redeems tickets: a
    /// value that expired in half a minute and was spent by the request that carried it. It now
    /// answers the host's origin plus a `HostCredential`, which mints a 300-second access token and
    /// refreshes it before it dies (see `HostCredential`). No call in this file writes an
    /// `Authorization` header itself — `HostCredential.send`/`openStream` attach the bearer, which is
    /// what makes "a ticket is never a bearer" a property of the type rather than of each call site.
    public typealias Endpoint = @Sendable () async throws -> HostEndpoint
    /// Injected so the reconnect ladder can be tested without waiting on a clock.
    public typealias Sleeper = @Sendable (TimeInterval) async throws -> Void

    private let endpoint: Endpoint
    /// The host's origin, with no credential in it.
    ///
    /// The health route takes none, and the endpoint closure *resolves the device credential* —
    /// which a host that only ever handed out a one-use pairing ticket cannot do. Reading health
    /// through that closure made a healthy host report `device management requires a device ID and
    /// refresh token` on the connection probe, so the one route that needs no credential is the one
    /// route that asks for none.
    private let origin: @Sendable () async -> URL?
    private let session: URLSession
    private let sleep: Sleeper
    private nonisolated let hub = ClientEventHub()
    private let timeout: TimeInterval

    /// Every frame this client decoded, for every subscription. Each `for await` is independent
    /// and bounded; a cancelled observer never ends another's.
    public nonisolated var events: AsyncStream<ClientEvent> { hub.subscribe() }

    private var pump: Task<Void, Never>?
    private var generation = 0
    private var subscribed: String?
    private var attribution: SessionID = ""
    /// The last `id:` the daemon sent, replayed as `Last-Event-ID` on the next dial of the *same*
    /// bot. Cleared when the subscription moves, because one bot's numbering means nothing to
    /// another's.
    private var resumeID: String?
    private var retryHint: TimeInterval?
    /// Bot → the turn `message.start` announced. The only source an answer is posted under.
    private var liveTurnIDs: [String: String] = [:]
    /// Bot → what the host answered about which path serves it. Asked once, then remembered.
    private var routes: [String: BotTurnRoute] = [:]
    /// Frames decoded on the current dial — zero is what earns the 20-second line.
    private var streamFrames = 0
    /// When `message.start` named a turn, and when its first delta landed. Only used for the
    /// latency line: the words themselves need neither.
    private var turnStartedAt: Date?
    private var firstDeltaAt: Date?

    public init(endpoint: @escaping Endpoint,
                origin: @escaping @Sendable () async -> URL? = { nil },
                session: URLSession = .shared,
                timeout: TimeInterval = 20,
                sleep: @escaping Sleeper = { seconds in
                    try await Task.sleep(nanoseconds: UInt64(max(0, seconds) * 1_000_000_000))
                }) {
        self.endpoint = endpoint
        self.origin = origin
        self.session = session
        self.timeout = timeout
        self.sleep = sleep
    }

    // MARK: Routes (pure, so the URLs can be checked without a host)

    /// How long a stream may carry nothing at all before this client treats it as dead.
    ///
    /// Not the request timeout an ordinary call uses: a subscribed stream is *silent* between
    /// turns, and `KeepAlive` is the only thing on it. Five minutes of no bytes at all is a dead
    /// connection, and re-dialling is cheaper than holding one that will never speak again.
    public static let streamIdleTimeout: TimeInterval = 300

    /// How long a stream may carry **nothing at all** before the log says so, while the turn keeps
    /// its working state. Not a timeout: an answer that has not started talking yet is ordinary, and
    /// the only fault this names is silence with a route that is reading it.
    public static let quietStreamThreshold: TimeInterval = 20

    /// `harness-<bot>` — the transcript session the daemon files a bot's turns under when its driver
    /// cannot resume one (`harness_turn::transcript_session`). Used only when the app has no
    /// conversation open for the bot and still has to give the frames an identity to land on.
    public static func transcriptSession(for bot: String) -> SessionID { "harness-\(bot)" }

    public static func eventsURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["events"])
    }

    public static func messagesURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["messages"])
    }

    /// The answer route, addressed **by turn**: `/v1/bots/{bot}/messages/{turn_id}/answer`.
    ///
    /// The turn id is a required argument, not read from a property, so a caller cannot post an
    /// answer to "whatever turn is current" — the route the daemon serves is per turn, and an id
    /// from a previous turn is the 409 this client turns into "no longer waiting".
    public static func answerURL(bot: String, turnID: String, base: URL) throws -> URL {
        let turn = turnID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !turn.isEmpty else { throw BotEventsError.noTurn }
        return try url(bot: bot, base: base, tail: ["messages", turn, "answer"])
    }

    private static func url(bot: String, base: URL, tail: [String]) throws -> URL {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        // Component by component, so a bot key with a space is percent-encoded rather than
        // reshaping the path. A key outside the daemon's own `^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$`
        // is refused there whatever is built here — this is not the validation, the route is.
        var url = base.appendingPathComponent("v1").appendingPathComponent("bots")
        url = url.appendingPathComponent(name)
        for segment in tail { url = url.appendingPathComponent(segment) }
        return url
    }

    // MARK: Which path serves a bot

    /// Ask the host once: `200` on `GET /v1/bots/{bot}/turn` means the bot has a harness binding and
    /// its turns are the daemon's; `404` means it has none and the relay owns it.
    ///
    /// A host that cannot answer (offline, 5xx) is **not** cached — the question is retried on the
    /// next send, and until then the relay path answers, which is the path every bot had before.
    public func route(for bot: String) async throws -> BotTurnRoute {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        if let known = routes[name] { return known }
        let (data, response) = try await send(.get, url: try statusURL(bot: name))
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        let route: BotTurnRoute
        switch http.statusCode {
        case 200:
            route = .harness
        case 404:
            route = .relay
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
        routes[name] = route
        return route
    }

    /// `GET /v1/bots/{bot}/turn` — the heartbeat the daemon also serves for polling.
    public static func statusURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["turn"])
    }

    private func statusURL(bot: String) async throws -> URL {
        let endpoint = try await endpoint()
        return try Self.statusURL(bot: bot, base: endpoint.baseURL)
    }

    /// `GET /v1/bots/{bot}/turn` — whether the daemon still has a turn running for `bot`.
    ///
    /// Read **once** per stream that ends, never on a clock: this is the answer to "did the turn
    /// finish while my connection was down", not a poll loop standing in for a stream.
    public func turnStatus(bot: String) async throws -> HarnessTurnStatus {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        let (data, response) = try await send(.get, url: try statusURL(bot: name))
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200:
            let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            let running = (object?["running"] as? Bool)
                ?? (object?["running"] as? NSNumber)?.boolValue
                ?? false
            return HarnessTurnStatus(running: running, turnID: object?["turn_id"] as? String)
        case 404:
            throw BotEventsError.notHarnessBacked
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    // MARK: The stream

    /// Subscribe to `bot`'s frames, attributed to `session` (the conversation the app draws).
    ///
    /// Repeating the same call is a no-op, so a view that re-appears does not open a second stream
    /// and double every delta. A *different* bot replaces the subscription: one bot's stream at a
    /// time, because the app draws one bot at a time.
    public func start(bot: String, session attribution: SessionID) async {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        if subscribed == name, self.attribution == attribution, pump != nil { return }
        if subscribed != name {
            // A different bot's numbering means nothing here: the resume mark starts over.
            resumeID = nil
            retryHint = nil
        }
        stopPump()
        subscribed = name
        self.attribution = attribution
        generation += 1
        let gen = generation
        pump = Task { [weak self] in
            await self?.run(bot: name, generation: gen)
        }
    }

    /// Stop the subscription and close the stream. The hub stays open: the app's observer outlives
    /// one bot's stream, and a `finish()` here would end it for the rest of the launch.
    public func stop() {
        stopPump()
        subscribed = nil
        attribution = ""
    }

    private func stopPump() {
        pump?.cancel()
        pump = nil
        generation += 1
    }

    /// The turn `message.start` announced for `bot` — the id an answer is posted under, and `nil`
    /// until a turn has actually started.
    public func turnID(for bot: String) -> String? {
        liveTurnIDs[bot.trimmingCharacters(in: .whitespacesAndNewlines)]
    }

    /// The last `id:` the daemon sent on this subscription, exposed for the log and for tests.
    public var lastEventID: String? { resumeID }

    public var subscribedBot: String? { subscribed }

    private func run(bot: String, generation gen: Int) async {
        var attempt = 0
        while !Task.isCancelled, gen == generation {
            do {
                try await read(bot: bot, generation: gen)
                // A stream that ended without throwing was closed by the daemon (a restart, a
                // deploy). That is a reconnect, not a failure, so the ladder starts over.
                attempt = 0
            } catch is CancellationError {
                return
            } catch {
                // Anything else — a refused status, a dropped connection — climbs the ladder.
            }
            // The connection ended. If a turn this client saw start was still open, ask the turn
            // route **once** whether it is over — not on a clock, and never over another transport.
            // A turn that finished while the stream was down has no `message.done` left to deliver,
            // so one completion is published for the bubble the deltas built; a turn still running
            // keeps its working state and the dial below carries the rest. This is also what stops a
            // dropped stream from leaving a spinner up for ever.
            await settleTurnIfEnded(bot: bot, generation: gen)
            if Task.isCancelled || gen != generation { return }
            attempt += 1
            do {
                try await sleep(BotEventsBackoff.delay(attempt: attempt, hint: retryHint))
            } catch {
                return
            }
        }
    }

    /// One turn-status read after a stream ends, and a completion only when the host says the turn
    /// is over. `generation` is re-checked because the subscription may have moved while the read
    /// was in flight — a completion for the bot that left would close the wrong bubble.
    private func settleTurnIfEnded(bot: String, generation gen: Int) async {
        guard liveTurnIDs[bot] != nil else { return }
        guard let status = try? await turnStatus(bot: bot) else { return }
        guard gen == generation, !Task.isCancelled else { return }
        guard !status.running else { return }
        liveTurnIDs.removeValue(forKey: bot)
        // Empty text: the deltas already said whatever was said, and `AppModel` finalises the
        // bubble with what it holds rather than printing a second, blank row.
        hub.yield(.messageComplete(session: attribution, text: ""))
    }

    /// Tear the current connection down and dial `GET /v1/bots/{bot}/events` again, keeping the bot
    /// and the conversation the frames are drawn into.
    ///
    /// The same `text/event-stream` route, a new connection: a stream that is open but silent is
    /// re-dialled here rather than being replaced by a different transport. `Last-Event-ID` is
    /// kept, because it is the same subscription that is being resumed.
    public func redial() async {
        guard let bot = subscribed, !bot.isEmpty else { return }
        stopPump()
        generation += 1
        let gen = generation
        pump = Task { [weak self] in
            await self?.run(bot: bot, generation: gen)
        }
    }

    private func read(bot: String, generation gen: Int) async throws {
        let endpoint = try await endpoint()
        var request = URLRequest(url: try Self.eventsURL(bot: bot, base: endpoint.baseURL))
        request.httpMethod = "GET"
        request.timeoutInterval = Self.streamIdleTimeout
        request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
        request.setValue("no-cache", forHTTPHeaderField: "Cache-Control")
        if let resumeID {
            // Resume where the last stream stopped, when the daemon numbers its frames. Segments a
            // reconnect missed are the transcript's job (`GET …/messages`), which is why this is a
            // hint and not a guarantee.
            request.setValue(resumeID, forHTTPHeaderField: "Last-Event-ID")
        }

        // **The dial carries the access token.** `openStream` attaches it and re-dials once after a
        // refresh, exactly like `send`. This is where a harness turn's words arrive, so a stream
        // dialled without a credential is a turn that shows nothing at all — the daemon answers
        // `require_device` with 401 and publishes no frame, however long the app waits.
        let openedAt = Date()
        let (bytes, http) = try await endpoint.credential.openStream(request)
        guard http.statusCode == 200 else {
            // Named, once per dial: a refused stream used to loop invisibly up the backoff ladder,
            // and the only sign of it in the log was a silence attributed to the socket.
            ClientLog.note("GET /v1/bots/\(bot)/events answered \(http.statusCode) — the turn stream is not open",
                           level: .warning, category: "session")
            throw BotEventsError.rejected(status: http.statusCode, detail: nil)
        }
        streamFrames = 0
        ClientLog.note("turn stream open: GET /v1/bots/\(bot)/events, HTTP 200 after "
                       + "\(Self.milliseconds(since: openedAt, to: Date())) ms (incremental bytes, not a buffered body)",
                       category: "session")
        // One line, twenty seconds in, if nothing at all has landed. The working state stays up:
        // a stream that has said nothing yet has not failed, and the route it is reading is named so
        // the next report does not have to guess which transport was quiet.
        let watchdog = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(Self.quietStreamThreshold * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await self?.noteQuietStream(bot: bot)
        }
        defer { watchdog.cancel() }

        var parser = SSEFrameParser()
        // Bytes, not `.lines`: the blank line is what dispatches a frame, and a line reader that
        // dropped empty lines would hold every event until the socket closed. Bytes, not `data(for:)`
        // — buffering the body would hold every delta until the turn ended.
        var line = Data()
        for try await byte in bytes {
            if Task.isCancelled || gen != generation { return }
            if byte == 0x0A {
                if let frame = parser.consume(line: String(decoding: line, as: UTF8.self)) {
                    if let hint = parser.retryMilliseconds {
                        retryHint = Double(hint) / 1000
                    }
                    if let id = parser.lastEventID { resumeID = id }
                    deliver(frame, openedAt: openedAt)
                }
                line.removeAll(keepingCapacity: true)
            } else {
                line.append(byte)
            }
        }
        if let id = parser.lastEventID { resumeID = id }
    }

    /// The 20-second line a stream with nothing on it earns — once, and only when it has carried
    /// nothing at all.
    private func noteQuietStream(bot: String) {
        guard subscribed == bot, streamFrames == 0 else { return }
        ClientLog.note("GET /v1/bots/\(bot)/events has carried nothing for "
                       + "\(Int(Self.quietStreamThreshold))s — the turn is still working; reading the same "
                       + "events route (no socket fallback)",
                       level: .info, category: "session")
    }

    /// One frame, into the model's own vocabulary.
    private func deliver(_ frame: BotEventFrame, openedAt: Date) {
        streamFrames += 1
        // First-frame latency, in the log and out loud: "the reply took minutes" and "the reply
        // arrived in 90 ms and the app drew it late" are different bugs, and only this number tells
        // them apart. A delta is what puts words on screen, so the delta is what is timed.
        if frame.event == "message.delta", firstDeltaAt == nil {
            firstDeltaAt = Date()
            let from = turnStartedAt ?? openedAt
            ClientLog.note("first delta for \(subscribed ?? "?") after "
                           + "\(Self.milliseconds(since: from, to: Date())) ms"
                           + (turnStartedAt == nil ? " (from the stream opening)" : " (from message.start)"),
                           category: "session")
        }
        // The turn id an answer is posted under comes from here and nowhere else.
        if frame.event == "message.start",
           let payload = BotEventDecoder.payload(frame),
           let turn = payload["turn_id"]?.stringValue,
           !turn.isEmpty,
           let bot = subscribed {
            liveTurnIDs[bot] = turn
            turnStartedAt = Date()
            firstDeltaAt = nil
        }
        // A turn that has ended cannot have a live id: keeping one would make the next stream that
        // drops believe a turn is still open and publish a completion over a finished bubble.
        if frame.event == "message.done" || frame.event == "error" || frame.event == "turn.idle",
           let bot = subscribed {
            liveTurnIDs.removeValue(forKey: bot)
            turnStartedAt = nil
            firstDeltaAt = nil
        }
        guard let events = BotEventDecoder.events(frame: frame, session: attribution) else {
            hub.yield(.unknown(type: frame.event, payload: BotEventDecoder.payload(frame) ?? .null))
            return
        }
        for event in events { hub.yield(event) }
    }

    private static func milliseconds(since start: Date, to end: Date) -> Int {
        max(0, Int(end.timeIntervalSince(start) * 1000))
    }

    // MARK: Sending a turn

    /// `POST /v1/bots/{bot}/messages` — the harness turn.
    ///
    /// Refused for a bot the host said runs on the relay: the caller must not discover the path by
    /// trying it, because the daemon's engine branch of this same route forwards the prompt to the
    /// engine — a "sent, then sent again" the transcript cannot undo.
    public func send(bot: String, text: String) async throws -> HarnessTurn {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        guard routes[name] == .harness else { throw BotEventsError.notHarnessBacked }

        let endpoint = try await endpoint()
        var request = URLRequest(url: try Self.messagesURL(bot: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["text": text])

        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let turn = object["turn_id"] as? String, !turn.isEmpty
            else { throw BotEventsError.malformedResponse }
            return HarnessTurn(bot: name,
                               turnID: turn,
                               sessionID: object["session_id"] as? String,
                               status: (object["status"] as? String) ?? "accepted")
        case 404:
            throw BotEventsError.notHarnessBacked
        case 409:
            // `409 turn_running` is the one contract the send route has besides a bad body. It is
            // not a lost message: the person's words stay in the composer and the sentence says why.
            throw BotEventsError.turnRunning
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    // MARK: Answering an owner request

    /// `POST /v1/bots/{bot}/messages/{turn_id}/answer` — the app's answer to a `server_request`.
    ///
    /// `result` is the app's own shape (`{"choice": "once"}`, `{"answers": {field: value}}`),
    /// passed through untouched: the daemon's owner hub is the only reader of it, and the only
    /// place the secret rule is enforced. The turn id is looked up from `message.start`; a bot with
    /// no live turn throws `.noTurn` instead of posting against a guess.
    @discardableResult
    public func answer(bot: String, request: ServerRequestID, result: JSONValue) async throws -> Bool {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        guard let turn = liveTurnIDs[name], !turn.isEmpty else { throw BotEventsError.noTurn }

        let endpoint = try await endpoint()
        var post = URLRequest(url: try Self.answerURL(bot: name, turnID: turn, base: endpoint.baseURL))
        post.httpMethod = "POST"
        post.timeoutInterval = timeout
        post.setValue("application/json", forHTTPHeaderField: "Content-Type")
        post.setValue("application/json", forHTTPHeaderField: "Accept")
        post.httpBody = try JSONSerialization.data(withJSONObject: [
            "id": request.description,
            "result": try Self.object(result),
        ])

        let (data, response) = try await perform(post, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            // The turn that asked is over from this card's point of view; a second press is the
            // stale case below, answered by the daemon, not by this cache.
            return true
        case 409:
            // `409 request_not_waiting`: answered on the other device, withdrawn after its timeout,
            // or never this turn's. The card is stale, and the row goes with it.
            throw BotEventsError.notWaiting
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// One authenticated read, bearer attached by the credential.
    private func send(_ method: HTTPVerb, url: URL) async throws -> (Data, URLResponse) {
        let endpoint = try await endpoint()
        var request = URLRequest(url: url)
        request.httpMethod = method.rawValue
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        return try await perform(request, via: endpoint)
    }

    /// The one place a request leaves this client.
    ///
    /// `HostCredential.send` attaches the access token, refreshes **once** on a 401/403 and retries
    /// the same request once; a refused refresh surfaces as `HostCredential.Failure.needsPairing`,
    /// whose `localizedDescription` is the sentence the window shows.
    private func perform(_ request: URLRequest, via endpoint: HostEndpoint) async throws -> (Data, URLResponse) {
        let answer = try await endpoint.credential.send(request)
        return (answer.data, answer.http)
    }

    /// A write with a JSON body: the same bearer and timeout every other route uses, plus the
    /// `Content-Type` a body needs. `POST /v1/bots` and `PATCH /v1/bots/{bot}` are the two callers.
    private func send(_ method: HTTPVerb, url: URL,
                      body: [String: Any]) async throws -> (Data, URLResponse) {
        let endpoint = try await endpoint()
        var request = URLRequest(url: url)
        request.httpMethod = method.rawValue
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.ticket)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        return try await session.data(for: request)
    }

    /// `JSONSerialization` writes `Any`, and a `JSONValue` has to become that. Numbers, strings and
    /// arrays keep their own shape — the caller's answer is passed through, never reshaped: the
    /// daemon reads the fields it knows and refuses a body that is not an object.
    private static func object(_ value: JSONValue) throws -> Any {
        guard let data = try? JSONEncoder().encode(value),
              let object = try? JSONSerialization.jsonObject(with: data)
        else { throw BotEventsError.malformedResponse }
        return object
    }

    private static func detail(from data: Data) -> String? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        return (object["detail"] as? String) ?? (object["error"] as? String)
    }
}

// MARK: - The host's own roster

/// One bot the host can run itself, from `GET /v1/bots`.
///
/// A host with no engine has no `profiles.list` to answer a bot list, so the daemon answers from
/// what it owns: the binding file, its own transcript store and the turn hub. The fields are the
/// route's, not a guess — `harness`, `model` and `persona` come from `harness/binding.json`, and
/// `last`/`unread` from the rows the harness wrote.
public struct HarnessBot: Sendable, Equatable {
    /// The bot id — also the name a host without an engine can honestly state.
    public let id: String
    public let name: String
    /// The driver the binding names (`opencode`, `claude`, …).
    public let harness: String
    /// The binding's model pin, when it carries one.
    public let model: String?
    /// The binding's persona, when it carries one. The app used to read this from the engine's
    /// `profiles.describe`; a harness bot's binding is the authority.
    public let persona: String?
    /// Whether a `harness/binding.json` exists. The route only lists bound bots today; the field
    /// exists so a future roster can say "default harness" the way the web app does.
    public let bound: Bool
    /// The bot is answering a turn right now (the hub's record, not a timer).
    public let live: Bool
    /// The newest conversation row, already collapsed to one line by the host.
    public let lastText: String?
    public let lastRole: String?
    public let lastAt: Date?
    /// Assistant turns since the mark this client sent, or 0 when it sent none.
    public let unread: Int
    /// Why the binding would not load, when it would not. A bot with a problem is still listed:
    /// hiding it would make a broken binding look like a missing bot.
    public let problem: String?

    public init(id: String, name: String? = nil, harness: String, model: String? = nil,
                persona: String? = nil, bound: Bool = true, live: Bool = false,
                lastText: String? = nil, lastRole: String? = nil, lastAt: Date? = nil,
                unread: Int = 0, problem: String? = nil) {
        let trimmed = (name ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.id = id
        self.name = trimmed.isEmpty ? id : trimmed
        self.harness = harness
        self.model = model
        self.persona = persona
        self.bound = bound
        self.live = live
        self.lastText = lastText
        self.lastRole = lastRole
        self.lastAt = lastAt
        self.unread = unread
        self.problem = problem
    }

    /// The roster entry as the app's own `Bot`, so one list type reaches every surface.
    ///
    /// `description` is deliberately nil: the host does not keep one for a harness bot, and the
    /// route's `persona` is not the same thing — it belongs to the bot's settings, not the switcher.
    public var bot: Bot {
        Bot(id: id, name: name, displayName: name, description: nil,
            model: model, persona: persona)
    }

    /// The one line a list row has room for: the first non-blank line, clipped — the same rule
    /// `AppModel.previewLine` applies to an engine preview.
    public var previewLine: String? {
        guard let lastText else { return nil }
        let line = lastText
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty }
        guard let line, !line.isEmpty else { return nil }
        return String(line.prefix(120))
    }
}

/// What `GET /v1/bots` answered: the host's own harness bots **and** the route's own claim.
///
/// The top-level `harness: true` is the daemon saying "this host lists its own bots" — the signal
/// the app uses to stop asking the engine for a roster it will never answer. A 404 is the other
/// answer, and it throws `notHarnessBacked` rather than returning an empty document, because
/// "an older host" and "a host with no bots" are different facts.
public struct HarnessRosterDocument: Sendable, Equatable {
    public let bots: [HarnessBot]
    /// The route's top-level `harness` flag. Defaults to `true` when a host answers rows without
    /// it: a route that lists bots is a route that serves them.
    public let harness: Bool

    public init(bots: [HarnessBot], harness: Bool = true) {
        self.bots = bots
        self.harness = harness
    }
}

/// What `GET /v1/bots/{bot}/turn` answered: `{running, turn_id}`, or a 404 for a bot with no binding.
public struct HarnessTurnStatus: Sendable, Equatable {
    public let running: Bool
    public let turnID: String?

    public init(running: Bool, turnID: String? = nil) {
        self.running = running
        self.turnID = turnID
    }
}

/// One row of `GET /v1/bots/{bot}/messages`.
public struct HarnessTranscriptRow: Sendable, Equatable {
    public let id: Int64
    /// `user`, `assistant`, `tool` or `system` — the daemon's own role vocabulary.
    public let role: String
    public let text: String
    public let at: Date?
    public let turnID: String?
    public let sessionID: String?

    public init(id: Int64, role: String, text: String, at: Date? = nil,
                turnID: String? = nil, sessionID: String? = nil) {
        self.id = id
        self.role = role
        self.text = text
        self.at = at
        self.turnID = turnID
        self.sessionID = sessionID
    }
}

/// A page of a harness bot's stored conversation, in the three names `session.history` uses
/// (`messages`, `cursor`, `total`) so a client that pages one can page the other.
public struct HarnessTranscript: Sendable, Equatable {
    public let bot: String
    public let sessionID: String
    public let total: Int
    /// The oldest id on this page, or nil when the page reaches the beginning.
    public let cursor: Int64?
    public let rows: [HarnessTranscriptRow]

    public init(bot: String, sessionID: String, total: Int, cursor: Int64?,
                rows: [HarnessTranscriptRow]) {
        self.bot = bot
        self.sessionID = sessionID
        self.total = total
        self.cursor = cursor
        self.rows = rows
    }
}

/// What `POST /v1/bots/{bot}/attachments` answered: the reference a turn parses, and how to draw it
/// before the transcript has quoted it back.
public struct HarnessAttachment: Sendable, Equatable {
    public let bot: String
    /// `image` or `file`.
    public let kind: String
    public let name: String
    public let reference: String
    public let size: Int
    public let mime: String

    public init(bot: String, kind: String, name: String, reference: String,
                size: Int = 0, mime: String = "application/octet-stream") {
        self.bot = bot
        self.kind = kind
        self.name = name
        self.reference = reference
        self.size = size
        self.mime = mime
    }

    public var isImage: Bool { kind == "image" }

    /// The path part of the reference — what the transcript will quote and what the byte cache is
    /// keyed by (`AttachmentLocation.reference(profile:path:)`).
    public var relativePath: String {
        for marker in ["@image:", "@file:"] where reference.hasPrefix(marker) {
            return String(reference.dropFirst(marker.count))
        }
        return reference
    }
}

extension BotEventsClient {

    // MARK: Health

    /// `GET /v1/health` — the one route that answers on a host with no engine, and the one route
    /// that takes **no credential at all**.
    ///
    /// This is what "connected" means now: the host answered. The relay socket is a second channel
    /// for engine bots, not the gate — a harness-only host never sends `gateway.ready`, so a client
    /// that waited for it showed "Not connected" over a host that was answering this route all
    /// along.
    ///
    /// The route is deliberately not read through `endpoint()`: that closure resolves the device
    /// credential, and a pairing that is a one-use ticket (or a device whose token has been revoked)
    /// throws there —
    /// which surfaced as `device management requires a device ID and refresh token, not a one-use
    /// ticket` on the *health probe*, over a host that answers this route to anyone. `origin` is the
    /// plain origin; only when this client was built without one does the endpoint closure supply it.
    public func health() async throws -> Bool {
        let base: URL
        if let known = await origin() {
            base = known
        } else {
            base = try await endpoint().baseURL
        }
        var request = URLRequest(url: Self.healthURL(base: base))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        // No `Authorization`: the daemon's `health` says only that the service is alive, and the
        // credential this client holds is spent by the routes that need one.
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        guard http.statusCode == 200 else {
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
        // `status: "ok"` is the body's own claim; a 200 without it is something else answering.
        let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        return (object?["status"] as? String) == "ok"
    }

    public static func healthURL(base: URL) -> URL {
        base.appendingPathComponent("v1").appendingPathComponent("health")
    }

    // MARK: Roster

    public static func botsURL(base: URL) -> URL {
        base.appendingPathComponent("v1").appendingPathComponent("bots")
    }

    /// `GET /v1/bots` — the host's own roster of harness bots, with the caller's read marks applied
    /// so the unread counts mean the same thing they do on the engine path.
    ///
    /// The route's answer, not just its rows: its top-level `harness: true` is how a daemon says
    /// "this host lists its own bots" (`duned/src/bots_index.rs`). A 404 is an older host that does
    /// not know the route at all, and is the one answer that means "ask the engine instead".
    public func roster(since marks: [String: Double] = [:]) async throws -> HarnessRosterDocument {
        let endpoint = try await endpoint()
        var components = URLComponents(url: Self.botsURL(base: endpoint.baseURL),
                                       resolvingAgainstBaseURL: false)
        if !marks.isEmpty {
            // `bot:seconds,bot:seconds` — the route's documented shape. Sorted so two devices asking
            // the same question send the same URL (and a cache, if one is ever added, agrees).
            let encoded = marks
                .filter { $0.key.range(of: "^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$", options: .regularExpression) != nil }
                .map { "\($0.key):\($0.value)" }
                .sorted()
                .joined(separator: ",")
            if !encoded.isEmpty { components?.queryItems = [URLQueryItem(name: "since", value: encoded)] }
        }
        guard let url = components?.url else { throw BotEventsError.malformedResponse }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let rows = object["bots"] as? [[String: Any]]
            else { throw BotEventsError.malformedResponse }
            let bots = rows.compactMap(Self.harnessBot)
            // A route this build does not know (`harness` absent) still answers rows, and taking
            // that as "no harness" would push every bot on it back to the relay.
            let harness = (object["harness"] as? Bool) ?? (object["harness"] as? NSNumber)?.boolValue ?? true
            return HarnessRosterDocument(bots: bots, harness: harness)
        case 404:
            // An older host: no roster route at all, and the engine's list is the only one.
            throw BotEventsError.notHarnessBacked
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// The roster's rows, for the callers that only ever wanted the list.
    public func listBots(since marks: [String: Double] = [:]) async throws -> [HarnessBot] {
        try await roster(since: marks).bots
    }

    /// One roster row. A row without an id is skipped rather than invented: a nameless bot cannot be
    /// opened, and a made-up id is the placeholder this route exists to remove.
    ///
    /// `harness` is accepted as the driver's name **or** as the boolean the route may use to say
    /// "this bot runs on the daemon": both mean the same thing to the app, and a row that says
    /// `harness: true` used to decode as no driver at all.
    static func harnessBot(_ row: [String: Any]) -> HarnessBot? {
        guard let id = (row["bot"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !id.isEmpty
        else { return nil }
        let last = row["last"] as? [String: Any]
        let flag = (row["harness"] as? Bool) ?? (row["harness"] as? NSNumber)?.boolValue ?? false
        let driver = (row["harness"] as? String) ?? (flag ? "harness" : "")
        return HarnessBot(id: id,
                          name: row["name"] as? String,
                          harness: driver,
                          model: (row["model"] as? String).flatMap(Self.nonEmpty),
                          persona: (row["persona"] as? String).flatMap(Self.nonEmpty),
                          bound: (row["bound"] as? Bool) ?? (flag || !driver.isEmpty),
                          live: (row["live"] as? Bool) ?? false,
                          lastText: (last?["text"] as? String).flatMap(Self.nonEmpty),
                          lastRole: last?["role"] as? String,
                          lastAt: Self.date(last?["at"]),
                          unread: (row["unread"] as? NSNumber)?.intValue ?? 0,
                          problem: (row["problem"] as? String).flatMap(Self.nonEmpty))
    }

    /// The route answered, so the answer is remembered: a bot the roster lists is a harness bot, and
    /// its conversation must not then be asked about over the socket.
    public func rememberRoute(_ route: BotTurnRoute, for bot: String) {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        routes[name] = route
    }

    /// Forget a bot's route — a deleted bot must not keep answering `GET /v1/bots/{bot}/turn` from a
    /// cache, and a bot created later with the same name is a different bot.
    public func forgetRoute(for bot: String) {
        routes.removeValue(forKey: bot.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    // MARK: Creating, editing and deleting a bot on the host

    /// `/v1/bots/{bot}` — one bot's settings (the same shape the roster's rows and the create answer
    /// use: `{bot, harness, model, persona, …}`, `duned/src/bot_admin.rs`).
    public static func botURL(bot: String, base: URL) -> URL {
        botsURL(base: base)
            .appendingPathComponent(bot.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// `POST /v1/bots` — make a bot on a host that may have no engine at all.
    ///
    /// `name` is the only required field; `persona` is the sheet's description, `driver` the binding's
    /// `harness` (the daemon accepts both spellings), and `model` the driver's model pin. Leaving the
    /// driver out is a real answer — the host picks the first driver whose program it can execute —
    /// which is why this is `String?` and not a defaulted string: an app must not invent a driver the
    /// host cannot run.
    ///
    /// Throws `.hostRefused(status:detail:)` with the route's own sentence for a `409`/`422`, so the
    /// sheet can print exactly what the host said.
    @discardableResult
    public func createBot(name: String, persona: String? = nil, driver: String? = nil,
                          model: String? = nil) async throws -> HarnessBot {
        let bot = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !bot.isEmpty else { throw BotEventsError.noBot }
        var body: [String: Any] = ["name": bot]
        if let persona = persona.flatMap(Self.nonEmpty) { body["persona"] = persona }
        if let driver = driver.flatMap(Self.nonEmpty) { body["harness"] = driver }
        if let model = model.flatMap(Self.nonEmpty) { body["model"] = model }
        let endpoint = try await endpoint()
        let row = try await lifecycle(.post,
                                      url: Self.botsURL(base: endpoint.baseURL),
                                      body: body,
                                      ok: Set([200, 201]))
        rememberRoute(.harness, for: bot)
        return row
    }

    /// `PATCH /v1/bots/{bot}` — change a bot's persona, model or driver.
    ///
    /// Absent keys are left alone and an explicit `null` clears (`{"model": null}` returns the bot to
    /// "the driver decides"), so each argument here is a tri-state: `nil` is "leave it", `.some(nil)`
    /// is "clear it". The route refuses while a turn is running (`409`), which arrives as
    /// `.hostRefused` and is worth showing: the edit really did not apply.
    @discardableResult
    public func editBot(_ bot: String, persona: String?? = nil, model: String?? = nil,
                        driver: String? = nil) async throws -> HarnessBot {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        var body: [String: Any] = [:]
        switch persona {
        case .some(.some(let text)): body["persona"] = text
        case .some(.none): body["persona"] = NSNull()
        case .none: break
        }
        switch model {
        case .some(.some(let text)): body["model"] = text
        case .some(.none): body["model"] = NSNull()
        case .none: break
        }
        if let driver = driver.flatMap(Self.nonEmpty) { body["harness"] = driver }
        let endpoint = try await endpoint()
        let row = try await lifecycle(.patch,
                                      url: Self.botURL(bot: name, base: endpoint.baseURL),
                                      body: body,
                                      ok: Set([200]))
        return row
    }

    /// `DELETE /v1/bots/{bot}` — remove the bot, its home and its history from the host.
    ///
    /// The route answers `200 {bot, deleted, home, messages_removed}` and `409` while the bot is
    /// answering a turn. The route is deliberately not reached for an engine profile: that has its own
    /// purge, with the archive.
    public func deleteHostBot(_ bot: String) async throws {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        let endpoint = try await endpoint()
        let (data, response) = try await send(.delete, url: Self.botURL(bot: name, base: endpoint.baseURL))
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            forgetRoute(for: name)
            return
        default:
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
    }

    /// One lifecycle call: the request, the status the route promises, and the bot it answered with.
    ///
    /// The body is `[String: Any]` rather than a Codable mirror of `NewBot`/`BotEdit` on purpose: the
    /// two routes take a handful of optional strings with different serde rules, and a second
    /// definition of them in Swift is a second place for the two to drift.
    private func lifecycle(_ method: HTTPVerb, url: URL, body: [String: Any],
                           ok: Set<Int>) async throws -> HarnessBot {
        let (data, response) = try await send(method, url: url, body: body)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        guard ok.contains(http.statusCode) else {
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let row = Self.harnessBot(object)
        else { throw BotEventsError.malformedResponse }
        return row
    }

    // MARK: Transcript

    public static func transcriptURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["messages"])
    }

    /// `GET /v1/bots/{bot}/messages` — the stored conversation, newest page first.
    public func transcript(bot: String, before: Int64? = nil, limit: Int = 50) async throws -> HarnessTranscript {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        let endpoint = try await endpoint()
        var components = URLComponents(url: try Self.transcriptURL(bot: name, base: endpoint.baseURL),
                                       resolvingAgainstBaseURL: false)
        var items = [URLQueryItem(name: "limit", value: String(limit))]
        if let before { items.append(URLQueryItem(name: "before", value: String(before))) }
        components?.queryItems = items
        guard let url = components?.url else { throw BotEventsError.malformedResponse }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let rows = object["messages"] as? [[String: Any]]
            else { throw BotEventsError.malformedResponse }
            let decoded: [HarnessTranscriptRow] = rows.compactMap { row in
                guard let id = (row["id"] as? NSNumber)?.int64Value,
                      let role = row["role"] as? String
                else { return nil }
                return HarnessTranscriptRow(id: id,
                                            role: role,
                                            text: (row["text"] as? String) ?? "",
                                            at: Self.date(row["at"]),
                                            turnID: row["turn_id"] as? String,
                                            sessionID: row["session_id"] as? String)
            }
            return HarnessTranscript(bot: name,
                                      sessionID: (object["session_id"] as? String)
                                          ?? Self.transcriptSession(for: name),
                                      total: (object["total"] as? NSNumber)?.intValue ?? decoded.count,
                                      cursor: (object["cursor"] as? NSNumber)?.int64Value,
                                      rows: decoded)
        case 404:
            // The bot is not harness-backed: its history is `session.history` over the socket.
            throw BotEventsError.notHarnessBacked
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    // MARK: Interrupting a turn

    /// `/v1/bots/{bot}/messages/{turn_id}/cancel`.
    public static func cancelURL(bot: String, turnID: String, base: URL) throws -> URL {
        let turn = turnID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !turn.isEmpty else { throw BotEventsError.noTurn }
        return try url(bot: bot, base: base, tail: ["messages", turn, "cancel"])
    }

    /// `POST /v1/bots/{bot}/messages/{turn_id}/cancel` — stop the turn `message.start` announced.
    ///
    /// `false` — not an error — is the honest answer for the two races the route can lose:
    /// `404 no running turn` (it finished before the press landed) and `409` (a different turn is
    /// running now, because another device already cancelled this one and a new prompt arrived).
    /// Neither is something the person can fix, and an alert over "it had already stopped" is a lie
    /// about what they did. Only a real transport failure throws.
    @discardableResult
    public func cancel(bot: String, turnID: String) async throws -> Bool {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        let endpoint = try await endpoint()
        var request = URLRequest(url: try Self.cancelURL(bot: name, turnID: turnID, base: endpoint.baseURL))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.httpBody = Data("{}".utf8)
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            // The id is deliberately left in place: `liveTurnIDs` has exactly one writer
            // (`deliver`, under `message.start`), and a cancel is not a new turn. An answer posted
            // after the cancel is refused by the daemon as `409 request_not_waiting`, which the app
            // already draws as a stale card — no second source of turn ids is worth that.
            return true
        case 404, 409:
            return false
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    // MARK: The host's harness logins

    /// `GET /v1/harness/providers` — one row per driver, with the masks this host holds.
    ///
    /// Host-scoped, with no bot in the path: one credential serves every bot that runs that driver.
    public static func providersURL(base: URL) -> URL {
        base.appendingPathComponent("v1")
            .appendingPathComponent("harness")
            .appendingPathComponent("providers")
    }

    /// `POST|DELETE /v1/harness/{driver}/credentials[/{provider}]`.
    ///
    /// Component by component, so a driver id with anything odd is percent-encoded rather than
    /// reshaping the path. The host validates both ids whatever is built here — this is not the
    /// check, the route is.
    public static func providerCredentialURL(driver: String, provider: String? = nil,
                                             base: URL) -> URL {
        var url = base.appendingPathComponent("v1")
            .appendingPathComponent("harness")
            .appendingPathComponent(driver)
            .appendingPathComponent("credentials")
        if let provider, !provider.isEmpty {
            url = url.appendingPathComponent(provider)
        }
        return url
    }

    /// What this host holds, as masks. No subprocess on the host and no value anywhere.
    public func providerCredentials() async throws -> [ProviderDriver] {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.providersURL(base: endpoint.baseURL))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let rows = object["drivers"] as? [[String: Any]]
            else { throw BotEventsError.malformedResponse }
            return rows.compactMap(ProviderDriver.decode)
        case 404, 405:
            throw BotEventsError.providersUnavailable
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `POST /v1/harness/{driver}/credentials` — store one provider's key.
    ///
    /// The key travels in this body and nowhere else: not in a URL, not in a header, not in a log
    /// line. The host writes it where the CLI reads it and answers with a mask plus what the CLI's own
    /// check said. The timeout is longer than a read because the host *starts the CLI* to answer
    /// "accepted or not" before replying.
    public func setProviderCredential(driver: String, provider: String, key: String,
                                      label: String? = nil, replace: Bool = false)
        async throws -> ProviderCredentialReport {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.providerCredentialURL(driver: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        request.timeoutInterval = max(timeout, 45)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        var body: [String: Any] = ["provider": provider, "key": key]
        if let label, !label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            body["label"] = label
        }
        if replace { body["replace"] = true }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let report = ProviderCredentialReport.decode(object)
            else { throw BotEventsError.malformedResponse }
            return report
        case 404, 405:
            throw BotEventsError.providersUnavailable
        default:
            // The host's refusal never quotes the body, so this detail is safe to show.
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `DELETE /v1/harness/{driver}/credentials/{provider}` — remove one login.
    ///
    /// `false` — not an error — when the host answers `404`: another device already removed it, and
    /// the row should disappear rather than an alert appear.
    @discardableResult
    public func deleteProviderCredential(driver: String, provider: String) async throws -> Bool {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.providerCredentialURL(driver: name,
                                                                provider: provider,
                                                                base: endpoint.baseURL))
        request.httpMethod = "DELETE"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            return true
        case 404:
            return false
        case 405:
            throw BotEventsError.providersUnavailable
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    // MARK: Attachments

    public static func attachmentsURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["attachments"])
    }

    /// `POST /v1/bots/{bot}/attachments` — the harness turn's way in for a file.
    ///
    /// The relay's `session.attach` is the engine's: with no engine there is nothing behind it. This
    /// route stores the bytes in the bot's own profile folders and answers with the `@image:` /
    /// `@file:` reference the daemon's prompt parser resolves, so the caller never composes a path.
    public func upload(bot: String, name: String, data: Data,
                       isImage: Bool) async throws -> HarnessAttachment {
        let botName = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !botName.isEmpty else { throw BotEventsError.noBot }
        guard !data.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: try Self.attachmentsURL(bot: botName, base: endpoint.baseURL))
        request.httpMethod = "POST"
        // Uploading is slower than a call, but not unbounded: the same 20 s ceiling plus room for a
        // phone on a tailnet.
        request.timeoutInterval = max(timeout, 60)
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue(name, forHTTPHeaderField: "x-dune-filename")
        request.httpBody = data

        let (body, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
                  let reference = object["reference"] as? String, !reference.isEmpty
            else { throw BotEventsError.malformedResponse }
            return HarnessAttachment(bot: botName,
                                     kind: (object["kind"] as? String) ?? (isImage ? "image" : "file"),
                                     name: (object["name"] as? String) ?? name,
                                     reference: reference,
                                     size: (object["size"] as? NSNumber)?.intValue ?? data.count,
                                     mime: (object["mime"] as? String) ?? "application/octet-stream")
        case 404:
            // Not harness-backed, or a host older than this route: the socket's attach is the path.
            throw BotEventsError.notHarnessBacked
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: body))
        }
    }

    private static func nonEmpty(_ value: String) -> String? {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    /// A timestamp from the route. Seconds since 1970, tolerant of a millisecond value because the
    /// two stores on this host disagree about nothing except that.
    static func date(_ value: Any?) -> Date? {
        guard let number = value as? NSNumber else { return nil }
        var seconds = number.doubleValue
        if seconds <= 0 { return nil }
        if seconds > 100_000_000_000 { seconds /= 1000 }
        return Date(timeIntervalSince1970: seconds)
    }
}

/// Kept tiny and explicit so `send(_:url:)` has one verb type instead of a bare string.
enum HTTPVerb: String, Sendable {
    case get = "GET"
    case post = "POST"
    case patch = "PATCH"
    case delete = "DELETE"
}
