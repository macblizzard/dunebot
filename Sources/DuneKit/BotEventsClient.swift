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
/// ```
///
/// No third-party dependency: `URLSession.bytes(for:)` is the stream, and `SSEFrameParser` is the
/// framing. Cancellation is the task's cancellation — `stop()` cancels the pump, which tears down
/// the connection the same way the socket's `disconnect()` does.
public actor BotEventsClient {
    /// One freshly minted single-use ticket per request, exactly like `BotComputerClient` and
    /// `BridgeBotSessionPointer`: a subscription is re-dialled with a new ticket, never a spent one.
    public typealias Endpoint = @Sendable () async throws -> (baseURL: URL, ticket: String)
    /// Injected so the reconnect ladder can be tested without waiting on a clock.
    public typealias Sleeper = @Sendable (TimeInterval) async throws -> Void

    private let endpoint: Endpoint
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

    public init(endpoint: @escaping Endpoint,
                session: URLSession = .shared,
                timeout: TimeInterval = 20,
                sleep: @escaping Sleeper = { seconds in
                    try await Task.sleep(nanoseconds: UInt64(max(0, seconds) * 1_000_000_000))
                }) {
        self.endpoint = endpoint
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
            if Task.isCancelled || gen != generation { return }
            attempt += 1
            do {
                try await sleep(BotEventsBackoff.delay(attempt: attempt, hint: retryHint))
            } catch {
                return
            }
        }
    }

    private func read(bot: String, generation gen: Int) async throws {
        var request = URLRequest(url: try await eventsURL(bot: bot))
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

        let (bytes, response) = try await session.bytes(for: request)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        guard http.statusCode == 200 else {
            throw BotEventsError.rejected(status: http.statusCode, detail: nil)
        }

        var parser = SSEFrameParser()
        // Bytes, not `.lines`: the blank line is what dispatches a frame, and a line reader that
        // dropped empty lines would hold every event until the socket closed.
        var line = Data()
        for try await byte in bytes {
            if Task.isCancelled || gen != generation { return }
            if byte == 0x0A {
                if let frame = parser.consume(line: String(decoding: line, as: UTF8.self)) {
                    if let hint = parser.retryMilliseconds {
                        retryHint = Double(hint) / 1000
                    }
                    if let id = parser.lastEventID { resumeID = id }
                    deliver(frame)
                }
                line.removeAll(keepingCapacity: true)
            } else {
                line.append(byte)
            }
        }
        if let id = parser.lastEventID { resumeID = id }
    }

    /// One frame, into the model's own vocabulary.
    private func deliver(_ frame: BotEventFrame) {
        // The turn id an answer is posted under comes from here and nowhere else.
        if frame.event == "message.start",
           let payload = BotEventDecoder.payload(frame),
           let turn = payload["turn_id"]?.stringValue,
           !turn.isEmpty,
           let bot = subscribed {
            liveTurnIDs[bot] = turn
        }
        guard let events = BotEventDecoder.events(frame: frame, session: attribution) else {
            hub.yield(.unknown(type: frame.event, payload: BotEventDecoder.payload(frame) ?? .null))
            return
        }
        for event in events { hub.yield(event) }
    }

    private func eventsURL(bot: String) async throws -> URL {
        let endpoint = try await endpoint()
        return try Self.eventsURL(bot: bot, base: endpoint.baseURL)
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
        request.setValue("Bearer \(endpoint.ticket)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["text": text])

        let (data, response) = try await session.data(for: request)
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
        post.setValue("Bearer \(endpoint.ticket)", forHTTPHeaderField: "Authorization")
        post.httpBody = try JSONSerialization.data(withJSONObject: [
            "id": request.description,
            "result": try Self.object(result),
        ])

        let (data, response) = try await session.data(for: post)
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

    private func send(_ method: HTTPVerb, url: URL) async throws -> (Data, URLResponse) {
        let endpoint = try await endpoint()
        var request = URLRequest(url: url)
        request.httpMethod = method.rawValue
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.ticket)", forHTTPHeaderField: "Authorization")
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

/// Kept tiny and explicit so `send(_:url:)` has one verb type instead of a bare string.
enum HTTPVerb: String, Sendable {
    case get = "GET"
    case post = "POST"
}
