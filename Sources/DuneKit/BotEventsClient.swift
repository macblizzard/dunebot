import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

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
    /// `404`/`405` on the harness version board and its update verbs: this host is older than the
    /// routes. Said as "update the host", because nothing the person did was wrong.
    case harnessesUnavailable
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
        case .harnessesUnavailable:
            return "this host does not report harness versions yet — update it to see them here"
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
        case "message.start", "turn.stage", "turn.heartbeat", "turn.idle", "approval", "cancel":
            // `message.start` is the turn id's only source (see `BotEventsClient.turnID(for:)`) and
            // `turn.idle` says the bot is free again; neither draws anything. `approval` is the
            // harness's own auto-answered permission — an observation, not a card.
            //
            // `turn.heartbeat` is the host saying a quiet turn is still running: `elapsed` seconds
            // and the last event kind. It exists so a composer can draw "working 3m12s" instead of
            // a mute spinner; it is recognised here and draws no transcript row of its own.
            //
            // `turn.stage` is the turn's own progress, and it is *recognised* here rather than left
            // to `.unknown` because it is the answer to "why is this turn silent": `queued` (the
            // turn is claimed — `child: warm|cold` says whether a parked child answered it or one
            // is being opened), `sent` (the prompt reached the agent: from here the wait is the
            // model's) and `thinking` (the agent began producing something). No transcript row comes
            // from any of them, so this returns nothing; a composer that wants to say "waiting for
            // the model" reads the stage from the frame's own `stage` field.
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
            //
            // `usage` rides the same frame, and is reported *before* the completion so a reader
            // that stops at "the turn is over" already has the numbers. The block is optional: a
            // driver that reports nothing sends `null`, and a completion with no numbers must not
            // be drawn as "0 tokens".
            var events: [ClientEvent] = []
            if let usage = body["usage"]?.objectValue {
                // The gauge rides the same frame and means something *different* from the spend:
                // `context_used` is the request this turn was handed (or the engine's own
                // `usage_update`), `context_max` the window it was sent into. The daemon keeps the
                // two apart on purpose, and this decoder used to read only the spend — leaving the
                // composer to fill its gauge with `session_total_tokens`, which is why a row read
                // `over 1M` after every turn. Read the pair the daemon sent, and let the total stay
                // the total.
                if let used = usage["context_used"]?.intValue {
                    events.append(.contextUsage(session: session,
                                                used: Int(used),
                                                max: Int(usage["context_max"]?.intValue ?? 0),
                                                // The host states `used`/`max`; a rounded percentage
                                                // would be a second, less exact statement.
                                                percent: nil))
                }
                if let total = usage["total_tokens"]?.intValue {
                    events.append(.turnUsage(session: session,
                                             input: Int(usage["input_tokens"]?.intValue ?? 0),
                                             output: Int(usage["output_tokens"]?.intValue ?? 0),
                                             total: Int(total),
                                             // The daemon's running total already includes this turn;
                                             // a host that omits it (an older build) falls back to the
                                             // turn itself rather than to zero.
                                             sessionTotal: Int(usage["session_total_tokens"]?.intValue ?? total)))
                }
            }
            events.append(.messageComplete(session: session, text: body["text"]?.stringValue ?? ""))
            return events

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

        case "bot.message":
            // One bot addressing another, stored on the host and pushed so an open chat draws it
            // without waiting for a re-read. The payload is the same row `GET …/messages` answers,
            // which is what keeps the two shapes from drifting.
            guard let id = body["id"]?.intValue,
                  let bot = BotEventsClient.botMessage(body["bot_message"])
            else { return [] }
            return [.botMessage(session: session,
                                entry: TranscriptEntry(id: "harness-\(id)",
                                                       rowID: id,
                                                       role: bot.isOutgoing ? .assistant : .user,
                                                       text: bot.text,
                                                       at: body["at"]?.intValue.map { Date(timeIntervalSince1970: Double($0)) },
                                                       botMessage: bot))]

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

        case "reaction.updated":
            // The host broadcasts a reaction set or cleared on another device. `emoji` is `null`
            // when it was removed; `message` is the message half of the reaction key. The frame's
            // own `session` is the durable id, but the pane drawing it is keyed by the attribution
            // this stream was opened with, so prefer that when the frame names nothing usable.
            guard let message = body["message"]?.stringValue, !message.isEmpty else { return [] }
            let named = body["session"]?.stringValue.flatMap { $0.isEmpty ? nil : $0 } ?? session
            return [.reactionUpdated(bot: body["bot"]?.stringValue ?? "",
                                     session: named,
                                     message: message,
                                     emoji: body["emoji"]?.stringValue,
                                     by: body["by"]?.stringValue ?? "")]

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
/// GET    /v1/providers                                   → {drivers:[{id,label,installed,version,
///                                                            transport,login:{state,account,
///                                                            setup:{kind,url,code,instructions,
///                                                            providers:[{id,label,has_key}]}}}]}
/// POST   /v1/providers/{id}/login                        → 202 {login_id,url,code,instructions}
/// GET    /v1/providers/{id}/login/{login_id}             → {state,account,detail}
/// POST   /v1/providers/{id}/login/cancel                 → 202
/// PUT    /v1/providers/{id}/providers/{provider}         → {provider,mask} | 409 | 422
/// DELETE /v1/providers/{id}/providers/{provider}         → {cleared:true} | 404
/// GET    /v1/providers/{id}/models                       → the same catalogue as /v1/models?bot=
/// ```
///
/// The harness block is the **host's** login surface, not a bot's: one login per harness, shared by
/// every bot on the host (`docs/HARNESS.md`). It is here because it is the daemon's HTTP surface and
/// uses the same bearer, and because a sign-in sheet is the only place a key should be typed — never
/// a chat message, never a shell. A `chatgpt` flow is polled through the login's status route; a
/// `provider-picker` flow writes one provider's key and is answered with a mask, never the value.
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
    /// Frames decoded on the current dial — zero is what earns the 20-second line.
    private var streamFrames = 0
    /// When the last complete line (a frame **or** a heartbeat comment) arrived on this dial. The
    /// heartbeat is what makes this a liveness clock rather than a guess: an idle stream still
    /// writes a comment every ten seconds, so silence here means a dead connection.
    private var lastByteAt = Date()
    /// Monotonic companion for the heartbeat watchdog: wall-clock changes must not make a live
    /// stream look dead or keep a dead one alive.
    private var lastByteInstant = ContinuousClock.now
    /// A single SSE line is bounded so a broken/proxy stream cannot grow an unbounded buffer.
    private static let maxStreamLineBytes = 4 * 1024 * 1024
    /// Whether the current dial's stream has answered 200. `ensureStream` waits on this.
    private var streamOpen = false
    /// Callers of `ensureStream` waiting for the dial to finish — resumed when it opens, or with the
    /// failure that ended it, so a send is never held behind a stream that will never open.
    private var openWaiters: [UUID: CheckedContinuation<Void, Error>] = [:]
    /// When the current dial started, for `stream_open_ms`.
    private var dialStartedAt = Date()
    /// This turn's stage marks, for the one line the latency report reads.
    private var streamOpenMs: Int?
    private var postMs: Int?
    private var postAt: Date?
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

    /// How long a stream may carry **no bytes at all** before this client treats it as dead and
    /// re-dials. The daemon writes a comment line every 10 s on an idle stream, so three of them go
    /// missing before this fires — a severed connection and a quiet turn cannot look alike, and a
    /// quiet turn is never re-dialled.
    ///
    /// Before this existed the only bound was `streamIdleTimeout` (five minutes), which is a very
    /// long time to hold a connection that will never speak again.
    public static let heartbeatTimeout: TimeInterval = 30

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
            let text = (object?["text"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            // Unix seconds, as the daemon writes them; `JSONSerialization` hands every number back
            // as an `NSNumber`, so both spellings are read.
            let started = (object?["started_at"] as? NSNumber)?.doubleValue
                ?? (object?["started_at"] as? Double)
            return HarnessTurnStatus(running: running,
                                     turnID: object?["turn_id"] as? String,
                                     text: text,
                                     startedAt: started.map(Date.init(timeIntervalSince1970:)))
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
    ///
    /// This returns as soon as the dial is *started*; [`ensureStream`] is the one to await when the
    /// next thing you do is send a turn, because a POST that beats the dial is a turn whose frames
    /// go out with nobody attached.
    public func start(bot: String, session attribution: SessionID) async {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return }
        startSubscription(bot: name, session: attribution)
    }

    /// Select and start the pump in one actor turn, including from ensureStream.
    private func startSubscription(bot name: String, session attribution: SessionID) {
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

    /// Subscribe **and wait until the stream is open**, then return.
    ///
    /// The send path awaits this before it posts. The daemon now replays a turn to a subscriber that
    /// arrives late, so a race here is no longer fatal — but a stream that is open *first* is a
    /// stream that never has frames to replay, which is the difference between words appearing as
    /// the model says them and words appearing a transcript read later.
    ///
    /// A failed dial is thrown, not retried here: the caller decides whether to send anyway (it
    /// should — the person's words are not the stream's hostage), and the ring covers the gap.
    public func ensureStream(bot: String, session attribution: SessionID) async throws {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        try Task.checkCancellation()
        let id = UUID()
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                if Task.isCancelled {
                    continuation.resume(throwing: CancellationError())
                    return
                }
                // Select and register synchronously in this actor turn; no await can move
                // the subscription between those two operations.
                startSubscription(bot: name, session: attribution)
                if streamOpen {
                    continuation.resume()
                } else {
                    openWaiters[id] = continuation
                }
            }
        } onCancel: {
            Task { await self.cancelOpenWaiter(id) }
        }
        try Task.checkCancellation()
    }

    private func cancelOpenWaiter(_ id: UUID) {
        openWaiters.removeValue(forKey: id)?.resume(throwing: CancellationError())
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
        streamOpen = false
        // Nobody may be left waiting for a dial that has been replaced or stopped: the waiter is
        // resumed with the refusal it would have got from the socket.
        failOpenWaiters(BotEventsError.rejected(status: 0, detail: "the turn stream was replaced"))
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
        // A replaced pump cannot clear the new pump or release its waiters, even if its
        // credential/dial finishes (or throws) after cancellation.
        defer {
            if gen == generation {
                pump = nil
                streamOpen = false
                failOpenWaiters(BotEventsError.rejected(status: 0, detail: "the turn stream stopped"))
            }
        }
        var attempt = 0
        while !Task.isCancelled, gen == generation {
            do {
                try await read(bot: bot, generation: gen)
                // A stream that ended without throwing was closed by the daemon (a restart, a
                // deploy). That is a reconnect, not a failure, so the ladder starts over.
                attempt = 0
            } catch is CancellationError {
                guard gen == generation else { return }
                failOpenWaiters(BotEventsError.rejected(status: 0, detail: "the turn stream was cancelled"))
                return
            } catch {
                guard gen == generation, !Task.isCancelled else { return }
                // Anything else — a refused status, a dropped connection — climbs the ladder, and
                // anyone waiting for this dial to open is told rather than held.
                failOpenWaiters(error)
            }
            guard gen == generation, !Task.isCancelled else { return }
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
        guard gen == generation, !Task.isCancelled, let turn = liveTurnIDs[bot] else { return }
        guard let status = try? await turnStatus(bot: bot) else { return }
        // Another status read or a terminal frame may already have settled this turn.
        // A new start can also arrive while this read is in flight: never settle that turn.
        guard gen == generation, !Task.isCancelled, liveTurnIDs[bot] == turn else { return }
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
        redialCurrentSubscription()
    }

    private func redialCurrentSubscription() {
        guard let bot = subscribed, !bot.isEmpty else { return }
        stopPump()
        generation += 1
        let gen = generation
        pump = Task { [weak self] in
            await self?.run(bot: bot, generation: gen)
        }
    }

    private func read(bot: String, generation gen: Int) async throws {
        guard gen == generation, !Task.isCancelled else { throw CancellationError() }
        dialStartedAt = Date()
        // The stream is not open during backoff, on either EOF or failure. Never clear a
        // replacement subscription when this dial's byte iterator finally unwinds.
        defer {
            if gen == generation { streamOpen = false }
        }
        let endpoint = try await endpoint()
        guard gen == generation, !Task.isCancelled else { throw CancellationError() }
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
        guard gen == generation, !Task.isCancelled else { throw CancellationError() }
        guard http.statusCode == 200 else {
            // Named, once per dial: a refused stream used to loop invisibly up the backoff ladder,
            // and the only sign of it in the log was a silence attributed to the socket.
            ClientLog.note("GET /v1/bots/\(bot)/events answered \(http.statusCode) — the turn stream is not open",
                           level: .warning, category: "session")
            throw BotEventsError.rejected(status: http.statusCode, detail: nil)
        }
        streamFrames = 0
        // The dial is open: the stream is up, and anyone waiting on it (a send that must not beat
        // it) is released. `stream_open_ms` is measured from the dial, not from the request line —
        // the credential's token mint is part of what the person waits for.
        lastByteAt = Date()
        lastByteInstant = ContinuousClock.now
        streamOpen = true
        streamOpenMs = Self.milliseconds(since: dialStartedAt, to: Date())
        // Tell the app a dial came up. The spinner is the app's, and the harness authority on "is a
        // turn still running" is `GET …/turn`; this is the cue to ask it. First dials are included
        // — the answer is cheap and the local flag is normally already false — so the rule is
        // "every stream open", not "every reconnect after the first", which is one state to reason
        // about instead of a counter that can drift.
        let payload: JSONValue = .object(["bot": .string(bot)])
        hub.yield(.unknown(type: "stream.reconnected", payload: payload))
        // And ask the turn route once, for this client's own bookkeeping (`liveTurnIDs`): a dial
        // that came up after the turn ended must not keep an id an answer would be posted under.
        // `settleTurnIfEnded` is a no-op while the host says a turn is still running.
        let dialGeneration = gen
        Task { await self.settleTurnIfEnded(bot: bot, generation: dialGeneration) }
        let opened = openWaiters
        openWaiters.removeAll()
        for waiter in opened.values { waiter.resume() }
        ClientLog.note("turn stream open: GET /v1/bots/\(bot)/events, HTTP 200 after "
                       + "\(Self.milliseconds(since: openedAt, to: Date())) ms (incremental bytes, not a buffered body)",
                       category: "session")
        // Two clocks, one task. At twenty seconds with no *frame* the log says so once — a turn
        // that has not started talking yet is ordinary, and the working state stays up. At
        // `heartbeatTimeout` with no *bytes* the connection is dead, because the daemon writes a
        // comment line every ten seconds: that, and only that, re-dials a live subscription.
        let watchdog = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(Self.quietStreamThreshold * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await self?.noteQuietStream(bot: bot, generation: gen)
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                guard !Task.isCancelled else { return }
                guard let redialled = await self?.redialIfStale(bot: bot, generation: gen) else { return }
                if redialled { return }
            }
        }
        defer { watchdog.cancel() }

        var parser = SSEFrameParser()
        // Bytes, not `.lines`: the blank line is what dispatches a frame, and a line reader that
        // dropped empty lines would hold every event until the socket closed. Bytes, not `data(for:)`
        // — buffering the body would hold every delta until the turn ended.
        var line = Data()
        for try await byte in bytes {
            if Task.isCancelled || gen != generation { return }
            // Every received byte — including a fragmented line or a heartbeat comment — is
            // liveness for the dead-stream watchdog.
            lastByteAt = Date()
            lastByteInstant = ContinuousClock.now
            if byte == 0x0A {
                // A complete line of any kind is liveness: a frame, or the heartbeat comment an
                // idle stream carries. That is what makes silence mean "the connection died".
                if let frame = parser.consume(line: String(decoding: line, as: UTF8.self)) {
                    if let hint = parser.retryMilliseconds {
                        retryHint = Double(hint) / 1000
                    }
                    if let id = parser.lastEventID { resumeID = id }
                    deliver(frame, openedAt: openedAt)
                }
                line.removeAll(keepingCapacity: true)
            } else {
                guard line.count < Self.maxStreamLineBytes else {
                    ClientLog.note("GET /v1/bots/\(bot)/events sent an oversized SSE line (> \(Self.maxStreamLineBytes) bytes); re-dialling",
                                   level: .warning, category: "session")
                    throw BotEventsError.malformedResponse
                }
                line.append(byte)
            }
        }
        if gen == generation, let id = parser.lastEventID { resumeID = id }
    }

    /// Release everyone waiting for the dial: either it opened (success) or it failed (the error the
    /// dial itself got). A continuation is resumed exactly once, so the list is emptied first.
    private func failOpenWaiters(_ error: Error) {
        let waiters = openWaiters
        openWaiters.removeAll()
        for waiter in waiters.values { waiter.resume(throwing: error) }
    }

    /// Check and restart within the same actor turn: a watchdog from a replaced subscription
    /// cannot re-dial its successor between checking the heartbeat and acting on it.
    private func redialIfStale(bot: String, generation gen: Int) -> Bool {
        guard streamIsStale(bot: bot, generation: gen) else { return false }
        // Keep the bot, conversation and Last-Event-ID so missed frames are replayed.
        redialCurrentSubscription()
        return true
    }

    /// Whether this dial has gone silent past `heartbeatTimeout` — the one condition that re-dials a
    /// stream that has not errored. `generation` guards against re-dialling a subscription that has
    /// already been replaced.
    private func streamIsStale(bot: String, generation gen: Int) -> Bool {
        guard gen == generation, subscribed == bot, streamOpen else { return false }
        let silent = lastByteInstant.duration(to: .now)
        guard silent >= .seconds(Int(Self.heartbeatTimeout)) else { return false }
        let seconds = Int(silent.components.seconds)
        ClientLog.note("GET /v1/bots/\(bot)/events has carried no bytes for \(seconds)s — no heartbeat "
                       + "either, so this stream is dead; re-dialling it with its Last-Event-ID",
                       level: .warning, category: "session")
        return true
    }

    /// The 20-second line a stream with nothing on it earns — once, and only when it has carried
    /// nothing at all.
    private func noteQuietStream(bot: String, generation gen: Int) {
        guard gen == generation, subscribed == bot, streamOpen, streamFrames == 0 else { return }
        ClientLog.note("GET /v1/bots/\(bot)/events has carried no complete event frame for "
                       + "\(Int(Self.quietStreamThreshold))s — quiet-stream notice only; heartbeat lines "
                       + "still count as bytes, and GET /v1/bots/\(bot)/turn is the turn-state check "
                       + "(no socket fallback)",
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
            // The whole turn's stages on one line, so the next report compares like with like: the
            // host's `duned turn …` line and this one share two of their three names.
            let streamOpen = streamOpenMs.map(String.init) ?? "-"
            let post = postMs.map(String.init) ?? "-"
            let since = postAt ?? openedAt
            ClientLog.note("turn stage bot=\(subscribed ?? "?") stream_open_ms=\(streamOpen) "
                           + "post_ms=\(post) first_delta_ms=\(Self.milliseconds(since: since, to: Date()))",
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
            let wasLive = liveTurnIDs.removeValue(forKey: bot) != nil
            turnStartedAt = nil
            firstDeltaAt = nil
            // `turn.idle` is the frame that says the turn is over even when `message.done` was the
            // one that rolled out of the ring. It does not draw a row by itself, but a client that
            // saw this turn start must finish its bubble — otherwise a reconnect would leave the
            // spinner up with the answer already in the host's transcript.
            if frame.event == "turn.idle", wasLive {
                hub.yield(.messageComplete(session: attribution, text: ""))
            }
        }
        // A gap means frames this client was owed are gone. The one that matters for the spinner is
        // `turn.idle`; ask the turn route once, exactly as a dropped stream does, so a client that
        // reconnected past the end of a turn stops believing one is still open.
        if frame.event == "replay.gap", let bot = subscribed {
            let gapGeneration = generation
            Task { await self.settleTurnIfEnded(bot: bot, generation: gapGeneration) }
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
    /// One prompt: the host claims the turn, persists the rows and streams the reply.
    public func send(bot: String, text: String, card: Bool = false) async throws -> HarnessTurn {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }

        let endpoint = try await endpoint()
        var request = URLRequest(url: try Self.messagesURL(bot: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        // Where the person is, not where the host is: the bot is told the device's IANA zone with
        // every send, so a travelling owner reads times in their own clock. The host treats it as
        // optional, so an older build that omits it still sends fine.
        var body: [String: Any] = ["text": text]
        let zone = TimeZone.current.identifier
        if !zone.isEmpty { body["timezone"] = zone }
        // A card's button sends its action as a prompt the bot acts on; the flag keeps its words
        // out of every shown transcript (the card's tick is the only visible state).
        if card { body["card"] = true }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        // This turn's stage marks start here, so the one line the next report reads is this turn's
        // and not the previous one's. `first_delta_ms` is measured from the moment the host said
        // "accepted", because that is when the person stopped waiting on the app.
        streamOpenMs = streamOpen ? 0 : streamOpenMs
        postAt = Date()
        let (data, response) = try await perform(request, via: endpoint)
        postMs = Self.milliseconds(since: postAt ?? Date(), to: Date())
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
    /// Whether the warm harness session for this bot is loaded — the ACP child and the session it
    /// holds, which the host keeps across an idle gap (fifteen minutes by default). **Not** "a turn
    /// is in flight": a badge drawn from this stays up after the answer landed, which is exactly the
    /// stuck thinking indicator. Use ``answering`` for that.
    public let live: Bool
    /// The bot is answering a turn right now (the turn registry's `running`, not the warm session).
    public let answering: Bool
    /// The newest conversation row, already collapsed to one line by the host.
    public let lastText: String?
    public let lastRole: String?
    public let lastAt: Date?
    /// Assistant turns since the mark this client sent, or 0 when it sent none.
    public let unread: Int
    /// Why the binding would not load, when it would not. A bot with a problem is still listed:
    /// hiding it would make a broken binding look like a missing bot.
    public let problem: String?
    /// The conversation this bot is having now, as the roster row carries it: its id, the owner's
    /// title for it, and whether it is hidden. The three fields
    /// `PATCH /v1/bots/{bot}/conversation` answers, read here so the list draws the row a rename
    /// changed without a second request — and so a rename field can open with the current name in
    /// it instead of an empty box that would clear a title nobody meant to touch.
    public let conversationID: String?
    public let conversationTitle: String?
    public let hidden: Bool
    /// The owner's group for this bot, as the host keeps it (`categories.json`), or `nil` for
    /// Uncategorized. A field of the bot — which is why the roster carries it and both apps draw the
    /// same heading from it.
    public let category: String?

    public init(id: String, name: String? = nil, harness: String, model: String? = nil,
                persona: String? = nil, bound: Bool = true, live: Bool = false,
                answering: Bool = false,
                lastText: String? = nil, lastRole: String? = nil, lastAt: Date? = nil,
                unread: Int = 0, problem: String? = nil,
                conversationID: String? = nil, conversationTitle: String? = nil,
                hidden: Bool = false, category: String? = nil) {
        let trimmed = (name ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.id = id
        self.name = trimmed.isEmpty ? id : trimmed
        self.harness = harness
        self.model = model
        self.persona = persona
        self.bound = bound
        self.live = live
        self.answering = answering
        self.lastText = lastText
        self.lastRole = lastRole
        self.lastAt = lastAt
        self.unread = unread
        self.problem = problem
        self.conversationID = conversationID
        self.conversationTitle = conversationTitle
        self.hidden = hidden
        let category = (category ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        self.category = category.isEmpty ? nil : category
    }

    /// The roster entry as the app's own `Bot`, so one list type reaches every surface.
    ///
    /// `description` is deliberately nil: the host does not keep one for a harness bot, and the
    /// route's `persona` is not the same thing — it belongs to the bot's settings, not the switcher.
    public var bot: Bot {
        Bot(id: id, name: name, displayName: name, description: nil,
            model: model, persona: persona, category: category)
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
    /// What the running turn has said so far. The daemon keeps a live answer outside its event
    /// window precisely so a client that switched to another bot and came back can draw the turn it
    /// is missing; empty or `nil` means "nothing said yet", never "no turn".
    public let text: String?
    /// When the running turn began, on the host's clock. The one honest anchor for a client that
    /// attached mid-turn: a duration measured from the app's own first frame would restart every
    /// reconnect.
    public let startedAt: Date?

    public init(running: Bool, turnID: String? = nil, text: String? = nil,
                startedAt: Date? = nil) {
        self.running = running
        self.turnID = turnID
        self.text = text
        self.startedAt = startedAt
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
    /// `chat` for everything a person or the agent said, `bot-message` for one bot addressing another.
    public let kind: String
    /// The participants of a bot message, when this row is one.
    public let botMessage: TranscriptEntry.BotMessage?
    /// Position in the host's waiting queue (1-based) when the owner sent this while a turn was
    /// running and the driver cannot steer mid-turn; nil once it has been sent to the model.
    public let queued: Int?

    public init(id: Int64, role: String, text: String, at: Date? = nil,
                turnID: String? = nil, sessionID: String? = nil,
                kind: String = "chat",
                botMessage: TranscriptEntry.BotMessage? = nil,
                queued: Int? = nil) {
        self.id = id
        self.role = role
        self.text = text
        self.at = at
        self.turnID = turnID
        self.sessionID = sessionID
        self.kind = kind
        self.botMessage = botMessage
        self.queued = queued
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

// MARK: - The conversation's own record

/// One conversation, as `duned/src/conversation.rs` answers it.
///
/// Deliberately not a transcript: the title and the hidden flag live beside the conversation, never
/// in it, and neither is a row the bot can read. `compressed` says the conversation carries a
/// summary as its base context (`POST …/conversation/compress`), which is a fact about the *next*
/// turn rather than about the words already stored.
public struct HostConversation: Sendable, Equatable {
    public let sessionID: String
    public let title: String?
    public let hidden: Bool
    public let archived: Bool
    /// Whether a compaction has stored a summary for this conversation.
    public let compressed: Bool
    public let createdAt: Date?
    public let updatedAt: Date?
    public let archivedAt: Date?

    public init(sessionID: String, title: String? = nil, hidden: Bool = false,
                archived: Bool = false, compressed: Bool = false,
                createdAt: Date? = nil, updatedAt: Date? = nil, archivedAt: Date? = nil) {
        self.sessionID = sessionID
        self.title = title
        self.hidden = hidden
        self.archived = archived
        self.compressed = compressed
        self.createdAt = createdAt
        self.updatedAt = updatedAt
        self.archivedAt = archivedAt
    }

    /// What a list row and an inline rename show. `nil` means "this conversation has no name",
    /// which is not the same as an empty string.
    public var displayTitle: String? {
        guard let title = title?.trimmingCharacters(in: .whitespacesAndNewlines),
              !title.isEmpty else { return nil }
        return title
    }
}

/// One row of `GET /v1/bots/{bot}/conversation/archived` — what a reset or an archive kept.
///
/// `messages` is the host's own count for that conversation, so the archive can say how much was
/// put away without paging a single row of it.
public struct HostArchivedConversation: Sendable, Equatable, Identifiable {
    public var id: String { sessionID }
    public let sessionID: String
    public let title: String?
    public let hidden: Bool
    public let messages: Int
    public let firstAt: Date?
    public let lastAt: Date?
    public let createdAt: Date?
    public let archivedAt: Date?

    public init(sessionID: String, title: String? = nil, hidden: Bool = false, messages: Int = 0,
                firstAt: Date? = nil, lastAt: Date? = nil, createdAt: Date? = nil,
                archivedAt: Date? = nil) {
        self.sessionID = sessionID
        self.title = title
        self.hidden = hidden
        self.messages = messages
        self.firstAt = firstAt
        self.lastAt = lastAt
        self.createdAt = createdAt
        self.archivedAt = archivedAt
    }

    public var displayTitle: String? {
        guard let title = title?.trimmingCharacters(in: .whitespacesAndNewlines),
              !title.isEmpty else { return nil }
        return title
    }
}

/// The answer to a reset or an archive: the fresh conversation, and what the old one kept.
public struct HostConversationReset: Sendable, Equatable {
    public let conversation: HostConversation
    public let archived: HostArchivedConversation?

    public init(conversation: HostConversation, archived: HostArchivedConversation? = nil) {
        self.conversation = conversation
        self.archived = archived
    }
}

/// The answer to a compaction: what was folded into the summary and what was kept verbatim.
///
/// `kept` rows are still the transcript the app pages — a compaction changes the *context* the next
/// session is injected with, never the history on screen.
public struct HostCompression: Sendable, Equatable {
    public let sessionID: String
    public let summary: String
    public let summaryChars: Int
    public let folded: Int
    public let kept: Int
    public let total: Int

    public init(sessionID: String, summary: String, summaryChars: Int = 0,
                folded: Int = 0, kept: Int = 0, total: Int = 0) {
        self.sessionID = sessionID
        self.summary = summary
        self.summaryChars = summaryChars
        self.folded = folded
        self.kept = kept
        self.total = total
    }
}

/// What `POST /v1/bots/{bot}/messages/{turn}/steer` answered `202` with.
///
/// `steered: true` is the host saying "said and recorded", never "accepted, maybe later": the route
/// answers only after the turn wrote the row. A driver that cannot be steered answers `501` instead,
/// which reaches the app as `BotEventsError.hostRefused` carrying the host's own sentence.
public struct HostSteerAck: Sendable, Equatable {
    public let bot: String
    public let turnID: String
    public let text: String
    public let at: Date?
    /// The host kept the words behind the running turn instead of injecting them into it, which is
    /// what every driver but omp does: their ACP profile takes one in-flight prompt. The row is
    /// already in the transcript; it fires as the next turn when this one ends.
    public let queued: Bool
    /// Where it sits in that queue, 1-based, when `queued` is true.
    public let position: Int?

    public init(bot: String, turnID: String, text: String, at: Date? = nil,
                queued: Bool = false, position: Int? = nil) {
        self.bot = bot
        self.turnID = turnID
        self.text = text
        self.at = at
        self.queued = queued
        self.position = position
    }
}

/// One instruction document: a bot's persona, or a named document it follows.
///
/// `duned/src/instructions.rs` reads both from the bot's own harness home — the persona from
/// `binding.json` (so a save is what the *next* turn reads) and a document from
/// `bots/{bot}/harness/instructions/{name}.md`. `present` distinguishes "not written yet" from "a
/// file I could not read", which is the difference between an empty editor and a fault.
public struct HostInstructionDocument: Sendable, Equatable, Identifiable {
    public var id: String { name }
    public let name: String
    public let label: String
    public let text: String
    public let chars: Int
    public let bytes: Int
    /// The route's own ceiling for this document, so the editor can say how much room is left.
    public let limit: Int
    public let present: Bool
    public let modifiedAt: Date?
    /// Set when the host found a file it would not read (a symlink, an unreadable document).
    public let error: String?

    public init(name: String, label: String, text: String, chars: Int = 0, bytes: Int = 0,
                limit: Int = 0, present: Bool = true, modifiedAt: Date? = nil,
                error: String? = nil) {
        self.name = name
        self.label = label
        self.text = text
        self.chars = chars
        self.bytes = bytes
        self.limit = limit
        self.present = present
        self.modifiedAt = modifiedAt
        self.error = error
    }

    /// `persona` is the name the route uses for the binding's own field.
    public var isPersona: Bool { name == "persona" }
}

/// `GET /v1/bots/{bot}/instructions` — the persona and every named document behind it.
public struct HostInstructions: Sendable, Equatable {
    public let persona: HostInstructionDocument
    public let documents: [HostInstructionDocument]

    public init(persona: HostInstructionDocument, documents: [HostInstructionDocument] = []) {
        self.persona = persona
        self.documents = documents
    }

    /// Every document the panel lists, persona first: one row per editable thing.
    public var all: [HostInstructionDocument] { [persona] + documents }

    /// The names a bot's pane always lists, in the order it lists them.
    ///
    /// `persona` is `binding.json`'s own field; `soul` and `memory` are the two named documents a
    /// host-served bot reads before anything else. `memory` in particular is **the bot's memory** —
    /// `AppModel.memory(for:)` reads this same route for it (`AppModel.memoryName`) — so a pane that
    /// drops it, because the host has no file for it *yet*, says a bot remembers nothing. It is
    /// listed, empty, and the row says so.
    public static let requiredNames: [String] = ["persona", "soul", "memory"]

    /// The rows a pane draws: the three above, then anything else the host reported, by name.
    ///
    /// A required name the host did not mention becomes an `unwritten` row rather than nothing: the
    /// host only lists documents that have a file, and "no file yet" is a fact about the document,
    /// not a reason to leave it out of the list of what the bot reads.
    public var listing: [HostInstructionDocument] {
        var remaining: [String: HostInstructionDocument] = [:]
        for document in documents where !Self.requiredNames.contains(document.name) {
            remaining[document.name] = document
        }
        var rows: [HostInstructionDocument] = []
        for name in Self.requiredNames {
            if name == persona.name {
                rows.append(persona)
            } else if let document = documents.first(where: { $0.name == name }) {
                rows.append(document)
            } else {
                rows.append(Self.unwritten(name))
            }
        }
        rows.append(contentsOf: remaining.values.sorted { $0.name < $1.name })
        return rows
    }

    /// A document the host has not written yet: present in the list, absent on disk. `chars` is the
    /// zero that is true of it, and `present` is what the row prints instead of a count.
    static func unwritten(_ name: String) -> HostInstructionDocument {
        HostInstructionDocument(name: name, label: name, text: "",
                                chars: 0, bytes: 0, limit: 0,
                                present: false, modifiedAt: nil, error: nil)
    }
}

/// One skill a bot's harness loads, as `GET /v1/bots/{bot}/skills` reports it.
///
/// The route reads the bot's own `.claude/skills/<name>/SKILL.md`; `description` is that file's
/// frontmatter `description:` or its first prose line. It is **empty** when the file says nothing
/// about itself — a client prints the name alone rather than inventing a sentence.
///
/// `enabled` is the host's answer, not a guess: a skill that is off still has its directory and its
/// text, and its marker file is renamed to the name the harness does not load (`SKILL.md.disabled`),
/// so it is listed and can be switched back on. An older host's row has no `enabled` field and
/// decodes as `true` — every skill it lists is one it loads.
public struct HostSkill: Sendable, Equatable, Identifiable {
    public let name: String
    public let description: String
    public let enabled: Bool

    public var id: String { name }

    public init(name: String, description: String = "", enabled: Bool = true) {
        self.name = name
        self.description = description
        self.enabled = enabled
    }
}

/// One MCP server a bot's next session is given, as `GET /v1/bots/{bot}/mcp-servers` reports it.
///
/// No headers and no environment **values**: those carry credentials, and a list never needs them —
/// the host keeps them, puts them in the session, and answers only the **key names** (`envKeys`,
/// `headerKeys`) so a row can say "TOKEN is set" without the sheet holding the token.
public struct HostMCPServer: Sendable, Equatable, Identifiable {
    public let name: String
    /// `http` (or `sse`) or `stdio`, as the host records it.
    public let transport: String
    /// Where an `http` server lives, when it has one.
    public let url: String?
    /// The program a `stdio` server runs, when it has one.
    public let command: String?
    public let enabled: Bool
    /// The `env`/`headers` keys the host is holding for this server — never their values. Empty when
    /// the entry has none, and empty for an older host that did not report keys at all.
    public let envKeys: [String]
    public let headerKeys: [String]

    public var id: String { name }

    public init(name: String, transport: String = "stdio", url: String? = nil,
                command: String? = nil, enabled: Bool = true,
                envKeys: [String] = [], headerKeys: [String] = []) {
        self.name = name
        self.transport = transport
        self.url = url
        self.command = command
        self.enabled = enabled
        self.envKeys = envKeys
        self.headerKeys = headerKeys
    }

    /// What the row prints under the name: the address, or the program, or just the transport.
    public var detail: String {
        if let url, !url.isEmpty { return url }
        if let command, !command.isEmpty { return command }
        return transport
    }

    /// The keys this server is given credentials under, said as a count. A row that held a value
    /// would be a second copy of a secret; a row that says "1 key set" is the whole truth a sheet
    /// needs and can print.
    public var secretSummary: String? {
        let keys = envKeys + headerKeys
        guard !keys.isEmpty else { return nil }
        let names = keys.joined(separator: ", ")
        return keys.count == 1 ? "1 key set: \(names)" : "\(keys.count) keys set: \(names)"
    }
}

/// One MCP server being added, as a sheet fills it in.
///
/// The body of `POST /v1/bots/{bot}/mcp-servers` is built **here**, once, so the Mac's form and the
/// phone's form cannot send two slightly different entries: the transport picks the fields, a blank
/// key/value row is not an entry, and the one field the transport needs is required.
///
/// The values typed into `env`/`headers` go into the request and are never read back — the host does
/// not answer them, so there is nothing for a draft to restore after a save.
public struct MCPServerDraft: Sendable, Equatable {
    public enum Transport: String, CaseIterable, Sendable {
        case stdio
        case http

        /// The picker's own words: what this transport *is*, not its identifier twice.
        public var label: String {
            switch self {
            case .stdio: return "stdio — a command this host runs"
            case .http: return "http — a URL this host calls"
            }
        }
    }

    /// One `env`/`headers` row. Blank rows are dropped from the payload rather than sent as an empty
    /// key, which the host would refuse with a sentence about a row nobody meant to write.
    public struct Variable: Identifiable, Sendable, Equatable {
        public let id: UUID
        public var key: String
        public var value: String

        public init(id: UUID = UUID(), key: String = "", value: String = "") {
            self.id = id
            self.key = key
            self.value = value
        }
    }

    public var name: String
    public var transport: Transport
    /// `stdio`: the program to run.
    public var command: String
    /// `stdio`: the arguments, one per line (spaces work too, for a short list).
    public var args: String
    /// `http`: the address.
    public var url: String
    public var env: [Variable]
    public var headers: [Variable]

    public init(name: String = "", transport: Transport = .stdio, command: String = "",
                args: String = "", url: String = "",
                env: [Variable] = [Variable()], headers: [Variable] = [Variable()]) {
        self.name = name
        self.transport = transport
        self.command = command
        self.args = args
        self.url = url
        self.env = env
        self.headers = headers
    }

    /// The arguments as the array the route takes. Newlines and spaces both separate: a form has one
    /// text field, and an argument with a space in it is not one this sheet can express.
    public var argumentList: [String] {
        args.split(whereSeparator: { $0 == "\n" || $0 == "\r" || $0 == "\t" || $0 == " " })
            .map(String.init)
    }

    /// Whether the Add button may be pressed: a name, and the one field the transport needs. Every
    /// other rule — the name's shape, uniqueness, the URL's scheme — is the host's, and it answers
    /// with a sentence the form prints verbatim.
    public var isReady: Bool {
        guard !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        switch transport {
        case .stdio:
            return !command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .http:
            return !url.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }
    }

    /// The request body. Only the keys the chosen transport has, so a stdio entry cannot arrive
    /// carrying a url and an http entry cannot arrive carrying a command.
    public var payload: [String: Any] {
        var body: [String: Any] = [
            "name": name.trimmingCharacters(in: .whitespacesAndNewlines),
            "transport": transport.rawValue,
        ]
        switch transport {
        case .stdio:
            body["command"] = command.trimmingCharacters(in: .whitespacesAndNewlines)
            let list = argumentList
            if !list.isEmpty { body["args"] = list }
            let filled = Self.filled(env)
            if !filled.isEmpty { body["env"] = filled }
        case .http:
            body["url"] = url.trimmingCharacters(in: .whitespacesAndNewlines)
            let filled = Self.filled(headers)
            if !filled.isEmpty { body["headers"] = filled }
        }
        return body
    }

    /// Rows that name a key. A row with a value but no key is not an entry — the host refuses an
    /// empty key, and an empty row is what an untouched form has.
    private static func filled(_ rows: [Variable]) -> [String: String] {
        var map: [String: String] = [:]
        for row in rows {
            let key = row.key.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !key.isEmpty else { continue }
            map[key] = row.value
        }
        return map
    }
}

/// What a skill's name may be, in the words the host uses when it refuses one.
///
/// The route is the authority (`duned/src/bot_skills.rs`, `valid_skill_name`); this is the same rule
/// stated once for a form that checks **as you type**, so a sheet can grey out its Add button and say
/// why before a round trip. A disagreement is still impossible to act on: whatever the host answers
/// is printed verbatim, so the file on disk is always the one that decides.
public struct SkillNameRule {
    private init() {}

    public static let maxChars = 64

    public static func isValid(_ name: String) -> Bool {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count <= maxChars else { return false }
        guard !trimmed.hasPrefix("-"), !trimmed.hasSuffix("-"), !trimmed.contains("--") else {
            return false
        }
        return trimmed.allSatisfy { $0.isASCII && ($0.isLowercase || $0.isNumber || $0 == "-") }
    }

    /// The sentence a form prints while the name is still wrong — the host's own words, so the hint
    /// and the refusal cannot read as two different rules.
    public static func refusal(_ name: String) -> String? {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return "a skill needs a name" }
        if trimmed.count > maxChars { return "a skill's name is at most \(maxChars) characters" }
        if isValid(trimmed) { return nil }
        return "`\(trimmed)` is not a skill name: use lowercase letters, digits and hyphens, "
            + "starting and ending with a letter or digit (for example `release-notes`)"
    }
}

extension BotEventsClient {

    // MARK: Health

    /// `GET /v1/health` — the one route that takes **no credential at all**.
    ///
    /// This is what "connected" means: the host answered.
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
                          answering: (row["answering"] as? Bool) ?? false,
                          lastText: (last?["text"] as? String).flatMap(Self.nonEmpty),
                          lastRole: last?["role"] as? String,
                          lastAt: Self.date(last?["at"]),
                          unread: (row["unread"] as? NSNumber)?.intValue ?? 0,
                          problem: (row["problem"] as? String).flatMap(Self.nonEmpty),
                          conversationID: (row["session_id"] as? String).flatMap(Self.nonEmpty),
                          conversationTitle: (row["title"] as? String).flatMap(Self.nonEmpty),
                          hidden: (row["hidden"] as? Bool)
                              ?? (row["hidden"] as? NSNumber)?.boolValue ?? false,
                          category: (row["category"] as? String).flatMap(Self.nonEmpty))
    }

    // MARK: Deleting a bot on the host

    /// `/v1/bots/{bot}` — one bot's settings (the same shape the roster's rows and the create answer
    /// use: `{bot, harness, model, persona, …}`, `duned/src/bot_admin.rs`).
    public static func botURL(bot: String, base: URL) -> URL {
        botsURL(base: base)
            .appendingPathComponent(bot.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    /// `DELETE /v1/bots/{bot}` — remove the bot, its home and its history from the host.
    ///
    /// The route answers `200 {bot, deleted, home, messages_removed}` and `409` while the bot is
    /// answering a turn. The route is deliberately not reached for an engine profile: that has its own
    /// purge, with the archive.
    ///
    /// Create and edit are **not** here: they are the routing table's `botCreate`/`botEdit`, and the
    /// client that owns them is `HostHTTPClient.createBot`/`editBot`. This
    /// file used to spell them a second time, with its own `Authorization` header, which is how a
    /// spent ticket became an API bearer (`Tests/test_device_credential_lifecycle.py`). One
    /// route, one writer.
    public func deleteHostBot(_ bot: String) async throws {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        let endpoint = try await endpoint()
        let (data, response) = try await send(.delete, url: Self.botURL(bot: name, base: endpoint.baseURL))
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            return
        default:
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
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
                                            sessionID: row["session_id"] as? String,
                                            kind: (row["kind"] as? String) ?? "chat",
                                            botMessage: Self.botMessage(row["bot_message"]),
                                            queued: (row["queued"] as? NSNumber)?.intValue)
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

    /// `/v1/bots/{bot}/stop` — the bot-addressed Stop. No turn id: the host stops whatever this bot
    /// is running, so a stale `message.start` (or none at all) can never make the button a no-op.
    public static func stopURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["stop"])
    }

    /// `/v1/bots/{bot}/messages/{turn_id}/cancel` — the pre-Stop route, still valid for a client
    /// that has a turn id. Stop itself does **not** use it: it goes through ``stop(bot:)``.
    public static func cancelURL(bot: String, turnID: String, base: URL) throws -> URL {
        let turn = turnID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !turn.isEmpty else { throw BotEventsError.noTurn }
        return try url(bot: bot, base: base, tail: ["messages", turn, "cancel"])
    }

    /// `POST /v1/bots/{bot}/stop` — end whatever this bot is running.
    ///
    /// The host answers `200 {stopped, reason, message}` in every normal case: `stopped: false`
    /// means the turn had already ended (or the bot does not run on this host's harness), which is
    /// **not** a failure of the press and must not be shown as one. Only a real transport failure
    /// or a rejected credential throws. The return value is `stopped` — `true` only when the host
    /// confirms it ended a process.
    @discardableResult
    public func stop(bot: String) async throws -> Bool {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        let endpoint = try await endpoint()
        var request = URLRequest(url: try Self.stopURL(bot: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.httpBody = Data("{}".utf8)
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            // The body names what happened; a decode failure is still a successful press.
            if let object = try? JSONSerialization.jsonObject(with: data),
               let body = object as? [String: Any],
               let stopped = body["stopped"] as? Bool {
                return stopped
            }
            return true
        case 404, 409:
            // An older host or a turn that moved under us: the press did what it could.
            return false
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `POST …/messages/{turn_id}/cancel` — kept for a caller that has a turn id.
    ///
    /// It delegates to the bot-addressed route: the id is no longer the address, so a stale one
    /// cannot 404 the press. `false` — not an error — is the honest answer for a turn that had
    /// already stopped; only a real transport failure throws.
    @discardableResult
    public func cancel(bot: String, turnID: String) async throws -> Bool {
        _ = turnID // accepted for source compatibility; Stop is addressed to the bot
        return try await stop(bot: bot)
    }

    // MARK: The conversation's own verbs
    //
    // What the apps used to take from an engine (`session.create`, `session.title`,
    // `session.archive`, `session.set_hidden`, `session.compress`, `session.steer`,
    // `skills.manage`). Dunebot keeps one endless conversation per bot, so these are that
    // conversation's own verbs, served by the daemon from its own store
    // (`duned/src/conversation.rs`, `duned/src/instructions.rs`, docs/CONVERSATIONS.md).
    //
    // Two properties every call here keeps:
    //
    // * it goes through the credential layer — `perform(_:via:)` hands the request to
    //   `HostCredential`, which attaches the bearer and refreshes it once on a 401/403. Nothing in
    //   this file writes an `Authorization` header;
    // * a refusal is the **host's sentence**. `answer(_:_:)` turns any non-2xx into
    //   `BotEventsError.hostRefused`, whose `message` is the route's own `detail` — which is what
    //   makes a `501 steer_unsupported` show the driver's reason instead of "something failed".

    /// `/v1/bots/{bot}/conversation` — the resource a title and a hidden flag are fields of.
    public static func conversationURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["conversation"])
    }

    /// `POST /v1/bots/{bot}/conversation/reset` — archive this conversation, start an empty one.
    public static func conversationResetURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["conversation", "reset"])
    }

    /// `POST /v1/bots/{bot}/conversation/archive` — the same, refusing an empty conversation.
    public static func conversationArchiveURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["conversation", "archive"])
    }

    /// `GET /v1/bots/{bot}/conversation/archived` — what resets and archives kept.
    public static func conversationArchivedURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["conversation", "archived"])
    }

    /// `POST /v1/bots/{bot}/conversation/compress` — fold older rows into the base context.
    public static func conversationCompressURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["conversation", "compress"])
    }

    /// `POST /v1/bots/{bot}/messages/{turn}/steer` — a correction to the turn that is running.
    ///
    /// Addressed by **turn**, not by session: the route exists to reach one in-flight turn, and an
    /// id from a previous turn is the `409 turn_mismatch` the app shows rather than a correction
    /// that lands in the wrong place.
    public static func steerURL(bot: String, turnID: String, base: URL) throws -> URL {
        let turn = turnID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !turn.isEmpty else { throw BotEventsError.noTurn }
        return try url(bot: bot, base: base, tail: ["messages", turn, "steer"])
    }

    /// `GET|PUT /v1/bots/{bot}/instructions` — the persona and the documents.
    public static func instructionsURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["instructions"])
    }

    /// `GET|PUT /v1/bots/{bot}/instructions/{name}` — one document, or `persona`.
    public static func instructionURL(bot: String, name: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["instructions", name])
    }

    /// `GET /v1/bots/{bot}/skills` — the skills this bot's own harness home holds.
    public static func skillsURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["skills"])
    }

    /// `PATCH /v1/bots/{bot}/skills/{name}` — one skill, switched on or off.
    public static func skillURL(bot: String, name: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["skills", name])
    }

    /// `GET /v1/bots/{bot}/mcp-servers` — what this bot's next session is given.
    public static func mcpServersURL(bot: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["mcp-servers"])
    }

    /// `PATCH /v1/bots/{bot}/mcp-servers/{name}` — one server, switched on or off.
    public static func mcpServerURL(bot: String, name: String, base: URL) throws -> URL {
        try url(bot: bot, base: base, tail: ["mcp-servers", name])
    }

    /// `POST /v1/bots/{bot}/conversation/reset` — start a fresh conversation.
    ///
    /// The old conversation is *archived*, not deleted: its rows stay on the host under its own id,
    /// and the answer names both it and the new one. The pane is empty afterwards because the
    /// transcript route pages only the current conversation — which is why a caller re-reads the
    /// transcript rather than clearing a local array and hoping.
    public func resetConversation(bot: String) async throws -> HostConversationReset {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.post, url: try Self.conversationResetURL(bot: name,
                                                                              base: endpoint.baseURL),
                                      via: endpoint)
        return try Self.conversationReset(object)
    }

    /// `POST /v1/bots/{bot}/conversation/archive` — put the conversation away.
    ///
    /// `409 empty_conversation` when there is nothing to keep; that refusal reaches the caller as
    /// the host's sentence, because an archive of nothing is not a fault to hide.
    public func archiveConversation(bot: String) async throws -> HostConversationReset {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.post, url: try Self.conversationArchiveURL(bot: name,
                                                                                 base: endpoint.baseURL),
                                      via: endpoint)
        return try Self.conversationReset(object)
    }

    /// `GET /v1/bots/{bot}/conversation/archived` — newest first.
    public func listArchived(bot: String) async throws -> [HostArchivedConversation] {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.get, url: try Self.conversationArchivedURL(bot: name,
                                                                                 base: endpoint.baseURL),
                                      via: endpoint)
        let rows = object["archived"] as? [[String: Any]] ?? []
        return rows.compactMap(Self.archivedRow)
    }

    /// `PATCH /v1/bots/{bot}/conversation` with a title.
    ///
    /// `nil` clears the name, which the route reads as an explicit null rather than as "leave it".
    /// A rename is never a message: the transcript does not grow a row for it.
    @discardableResult
    public func setConversationTitle(bot: String, title: String?) async throws -> HostConversation {
        let name = try Self.botName(bot)
        // Three states, and the route distinguishes them: absent leaves the title alone, `null`
        // clears it, a string sets it. A clear is the one this API can express as `nil`.
        var body: [String: Any] = [:]
        if let title { body["title"] = title } else { body["title"] = NSNull() }
        return try await patchConversation(bot: name, body: body)
    }

    /// `PATCH /v1/bots/{bot}/conversation` with the hidden flag — the roster's own field.
    @discardableResult
    public func setHidden(bot: String, hidden: Bool) async throws -> HostConversation {
        let name = try Self.botName(bot)
        return try await patchConversation(bot: name, body: ["hidden": hidden])
    }

    /// `POST /v1/bots/{bot}/conversation/compress` — compact a long conversation.
    ///
    /// A real turn on the host (the driver writes the summary), so this call is bounded by the
    /// client's `timeout` like every other request here; the caller sets a generous one. Every
    /// original row stays — what changes is the context the next session is injected with.
    public func compressConversation(bot: String) async throws -> HostCompression {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.post,
                                      url: try Self.conversationCompressURL(bot: name,
                                                                            base: endpoint.baseURL),
                                      via: endpoint)
        return HostCompression(sessionID: (object["session_id"] as? String) ?? "",
                               summary: (object["summary"] as? String) ?? "",
                               summaryChars: Self.integer(object["summary_chars"]),
                               folded: Self.integer(object["folded"]),
                               kept: Self.integer(object["kept"]),
                               total: Self.integer(object["total"]))
    }

    /// `POST /v1/bots/{bot}/messages/{turn}/steer` — correct the turn that is running.
    ///
    /// The two answers that matter, and neither is guessed at here:
    ///
    /// * `202` → the turn queued a second `session/prompt`, wrote the correction as the owner's own
    ///   row **at the point it was sent**, and only then answered. `steered: true` therefore means
    ///   "said and recorded".
    /// * `501 steer_unsupported` → this driver has not been observed queueing one (ACP has no
    ///   steering notification). Thrown as `BotEventsError.hostRefused` carrying the host's
    ///   sentence, which says the correction was **not** dropped into the conversation and what to
    ///   do instead. The caller keeps the text in the composer.
    ///
    /// Both are the *host's* answers: a driver that gains steering needs no app change, because the
    /// app calls this route and shows whatever it says.
    public func steer(bot: String, turnID: String, text: String) async throws -> HostSteerAck {
        let botName = try Self.botName(bot)
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !body.isEmpty else {
            throw BotEventsError.hostRefused(status: 422, detail: "a correction cannot be empty")
        }
        let endpoint = try await endpoint()
        let object = try await answer(.post,
                                      url: try Self.steerURL(bot: botName, turnID: turnID,
                                                             base: endpoint.baseURL),
                                      body: ["text": body],
                                      via: endpoint)
        return HostSteerAck(bot: (object["bot"] as? String) ?? botName,
                            turnID: (object["turn_id"] as? String) ?? turnID,
                            text: (object["text"] as? String) ?? body,
                            at: Self.date(object["at"]),
                            queued: (object["queued"] as? Bool) ?? false,
                            position: object["position"] as? Int)
    }

    /// A card action chosen while a turn is running: the same steer route with `card: true`, so the
    /// host writes the prompt row hidden instead of drawing "APPROVE c-…" in the chat.
    public func steerCard(bot: String, turnID: String, text: String) async throws -> HostSteerAck {
        let botName = try Self.botName(bot)
        let body = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !body.isEmpty else {
            throw BotEventsError.hostRefused(status: 422, detail: "a correction cannot be empty")
        }
        let endpoint = try await endpoint()
        let object = try await answer(.post,
                                      url: try Self.steerURL(bot: botName, turnID: turnID,
                                                             base: endpoint.baseURL),
                                      body: ["text": body, "card": true],
                                      via: endpoint)
        return HostSteerAck(bot: (object["bot"] as? String) ?? botName,
                            turnID: (object["turn_id"] as? String) ?? turnID,
                            text: (object["text"] as? String) ?? body,
                            at: Self.date(object["at"]),
                            queued: (object["queued"] as? Bool) ?? false,
                            position: object["position"] as? Int)
    }

    /// `GET /v1/bots/{bot}/instructions` — the persona and every named document.
    public func getInstructions(bot: String) async throws -> HostInstructions {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.get, url: try Self.instructionsURL(bot: name,
                                                                         base: endpoint.baseURL),
                                      via: endpoint)
        guard let persona = (object["persona"] as? [String: Any]).flatMap(Self.instructionRow) else {
            throw BotEventsError.malformedResponse
        }
        let documents = (object["documents"] as? [[String: Any]] ?? []).compactMap(Self.instructionRow)
        return HostInstructions(persona: persona, documents: documents)
    }

    /// `GET /v1/bots/{bot}/skills` — the skills this bot's harness loads, each with the one line its
    /// `SKILL.md` says about itself.
    ///
    /// A projection, not an index: nothing here is toggled, and a skill that is absent is simply not
    /// in the answer. `description` is empty when the file says nothing, and the pane prints the name
    /// alone rather than a sentence this client made up.
    public func getSkills(bot: String) async throws -> [HostSkill] {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.get, url: try Self.skillsURL(bot: name, base: endpoint.baseURL),
                                      via: endpoint)
        let rows = object["skills"] as? [Any] ?? []
        return rows.compactMap { row -> HostSkill? in
            if let fields = row as? [String: Any] { return Self.skillRow(fields) }
            if let name = row as? String { return Self.skillRow(name) }
            return nil
        }
    }

    /// `PATCH /v1/bots/{bot}/skills/{name}` — switch one off, or back on, without deleting it.
    ///
    /// The host renames the skill's marker file (`SKILL.md` ⇄ `SKILL.md.disabled`), which is the
    /// harness's own rule for what it loads — so "off" is off for the next turn, not a greyed row.
    /// The answer is the row read back from disk, which is what the switch should show: the state the
    /// host accepted, not the one the finger asked for.
    @discardableResult
    public func setSkillEnabled(bot: String, name: String, enabled: Bool) async throws -> HostSkill {
        let botName = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.patch,
                                      url: try Self.skillURL(bot: botName, name: name,
                                                             base: endpoint.baseURL),
                                      body: ["enabled": enabled],
                                      via: endpoint)
        guard let skill = (object["skill"] as? [String: Any]).flatMap(Self.skillRow) else {
            throw BotEventsError.malformedResponse
        }
        return skill
    }

    /// `POST /v1/bots/{bot}/skills` — write a new `SKILL.md` into this bot's own folder.
    ///
    /// The name is validated by the route (lowercase, hyphens, unique) and a refusal is the host's own
    /// sentence, so the form prints it verbatim rather than paraphrasing a rule it also enforces.
    @discardableResult
    public func createSkill(bot: String, name: String, description: String,
                            body: String) async throws -> HostSkill {
        let botName = try Self.botName(bot)
        let endpoint = try await endpoint()
        var payload: [String: Any] = ["name": name.trimmingCharacters(in: .whitespacesAndNewlines)]
        let line = description.trimmingCharacters(in: .whitespacesAndNewlines)
        if !line.isEmpty { payload["description"] = line }
        let prose = body.trimmingCharacters(in: .whitespacesAndNewlines)
        if !prose.isEmpty { payload["body"] = prose }
        let object = try await answer(.post,
                                      url: try Self.skillsURL(bot: botName, base: endpoint.baseURL),
                                      body: payload,
                                      via: endpoint)
        guard let skill = (object["skill"] as? [String: Any]).flatMap(Self.skillRow) else {
            throw BotEventsError.malformedResponse
        }
        return skill
    }

    /// `GET /v1/bots/{bot}/mcp-servers` — the servers this bot's next session is given.
    public func getMCPServers(bot: String) async throws -> [HostMCPServer] {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.get,
                                      url: try Self.mcpServersURL(bot: name, base: endpoint.baseURL),
                                      via: endpoint)
        let rows = object["servers"] as? [Any] ?? []
        return rows.compactMap { row in
            (row as? [String: Any]).flatMap(Self.mcpServerRow)
        }
    }

    /// `PATCH /v1/bots/{bot}/mcp-servers/{name}` — take one server out of this bot's sessions.
    ///
    /// ACP gives a session its servers once, on `session/new`, so this reaches the bot's **next**
    /// session: immediately when nothing is warm, and on the next fresh one otherwise.
    @discardableResult
    public func setMCPServerEnabled(bot: String, name: String,
                                    enabled: Bool) async throws -> HostMCPServer {
        let botName = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.patch,
                                      url: try Self.mcpServerURL(bot: botName, name: name,
                                                                 base: endpoint.baseURL),
                                      body: ["enabled": enabled],
                                      via: endpoint)
        guard let server = (object["server"] as? [String: Any]).flatMap(Self.mcpServerRow) else {
            throw BotEventsError.malformedResponse
        }
        return server
    }

    /// `POST /v1/bots/{bot}/mcp-servers` — add a server to what this bot's next session is given.
    ///
    /// The body is `draft.payload`, built once in the shared layer so both apps send the same entry.
    /// `env`/`headers` values go in and never come back: the answer is the row the list draws, which
    /// carries the key names only. A refusal — a duplicate, a name the host will not take, a shape
    /// that is not one transport — is the host's own sentence, printed verbatim by the form.
    @discardableResult
    public func createMCPServer(bot: String, draft: MCPServerDraft) async throws -> HostMCPServer {
        let name = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.post,
                                      url: try Self.mcpServersURL(bot: name, base: endpoint.baseURL),
                                      body: draft.payload,
                                      via: endpoint)
        guard let server = (object["server"] as? [String: Any]).flatMap(Self.mcpServerRow) else {
            throw BotEventsError.malformedResponse
        }
        return server
    }

    /// `DELETE /v1/bots/{bot}/mcp-servers/{name}` — remove a server from this bot's record.
    ///
    /// The switch is what "off" means; this is for an entry that should not be there at all. There is
    /// nothing to decode: the host answers `{bot, deleted, count}`, and a `404` for a name it does not
    /// hold arrives as the route's sentence.
    public func deleteMCPServer(bot: String, name: String) async throws {
        let botName = try Self.botName(bot)
        let endpoint = try await endpoint()
        _ = try await answer(.delete,
                             url: try Self.mcpServerURL(bot: botName, name: name,
                                                        base: endpoint.baseURL),
                             via: endpoint)
    }

    /// `GET /v1/bots/{bot}/instructions/{name}` — one document, or the persona (`name: "persona"`).
    public func getInstructions(bot: String, name: String) async throws -> HostInstructionDocument {
        let botName = try Self.botName(bot)
        let endpoint = try await endpoint()
        let object = try await answer(.get,
                                      url: try Self.instructionURL(bot: botName, name: name,
                                                                   base: endpoint.baseURL),
                                      via: endpoint)
        guard let document = (object["document"] as? [String: Any]).flatMap(Self.instructionRow) else {
            throw BotEventsError.malformedResponse
        }
        return document
    }

    /// `PUT /v1/bots/{bot}/instructions[/{name}]` — replace the persona, or one document.
    ///
    /// `name: nil` writes the persona, which is `binding.json`'s own field — so this is what the
    /// bot reads on its **next** turn, not a message it will see in this one.
    @discardableResult
    public func putInstructions(bot: String, name: String?, text: String) async throws
        -> HostInstructionDocument {
        let botName = try Self.botName(bot)
        let endpoint = try await endpoint()
        let url: URL
        if let name {
            url = try Self.instructionURL(bot: botName, name: name, base: endpoint.baseURL)
        } else {
            url = try Self.instructionsURL(bot: botName, base: endpoint.baseURL)
        }
        let object = try await answer(.put, url: url, body: ["text": text], via: endpoint)
        let raw = (object["document"] as? [String: Any])
            ?? (object["persona"] as? [String: Any])
        guard let document = raw.flatMap(Self.instructionRow) else {
            throw BotEventsError.malformedResponse
        }
        return document
    }

    /// `PATCH /v1/bots/{bot}/conversation` — the one write two fields share.
    private func patchConversation(bot: String, body: [String: Any]) async throws -> HostConversation {
        let endpoint = try await endpoint()
        let object = try await answer(.patch,
                                      url: try Self.conversationURL(bot: bot, base: endpoint.baseURL),
                                      body: body,
                                      via: endpoint)
        guard let conversation = (object["conversation"] as? [String: Any])
            .flatMap(Self.conversationRow)
        else { throw BotEventsError.malformedResponse }
        return conversation
    }

    /// One conversation call: the verb, the URL, and a JSON body when there is one.
    ///
    /// Bodies are written with `JSONSerialization` rather than an encoder because a `PATCH` title has
    /// three states (absent, `null`, a string) and `null` has to reach the route as a real null.
    private func answer(_ method: HTTPVerb, url: URL, body: [String: Any]? = nil,
                        via endpoint: HostEndpoint) async throws -> [String: Any] {
        var request = URLRequest(url: url)
        request.httpMethod = method.rawValue
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            guard let data = try? JSONSerialization.data(withJSONObject: body) else {
                throw BotEventsError.malformedResponse
            }
            request.httpBody = data
        }
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            // The route's own sentence, verbatim — including `501 steer_unsupported`, whose detail
            // names the driver and says the correction was not dropped into the conversation.
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw BotEventsError.malformedResponse
        }
        return object
    }

    /// A bot name that can be put in a path, or the error that says why it cannot.
    private static func botName(_ bot: String) throws -> String {
        let name = bot.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.noBot }
        return name
    }

    private static func conversationReset(_ object: [String: Any]) throws -> HostConversationReset {
        guard let conversation = (object["conversation"] as? [String: Any])
            .flatMap(conversationRow)
        else { throw BotEventsError.malformedResponse }
        let archived = (object["archived"] as? [String: Any]).flatMap(archivedRow)
        return HostConversationReset(conversation: conversation, archived: archived)
    }

    /// One conversation row. `session_id` is the only field a caller cannot do without: everything
    /// else has an honest default, and a missing title is `nil` rather than `""`.
    static func conversationRow(_ row: [String: Any]) -> HostConversation? {
        guard let sessionID = row["session_id"] as? String, !sessionID.isEmpty else { return nil }
        return HostConversation(sessionID: sessionID,
                                title: row["title"] as? String,
                                hidden: (row["hidden"] as? NSNumber)?.boolValue ?? false,
                                archived: (row["archived"] as? NSNumber)?.boolValue ?? false,
                                compressed: (row["compressed"] as? NSNumber)?.boolValue ?? false,
                                createdAt: date(row["created_at"]),
                                updatedAt: date(row["updated_at"]),
                                archivedAt: date(row["archived_at"]))
    }

    static func archivedRow(_ row: [String: Any]) -> HostArchivedConversation? {
        guard let sessionID = row["session_id"] as? String, !sessionID.isEmpty else { return nil }
        return HostArchivedConversation(sessionID: sessionID,
                                        title: row["title"] as? String,
                                        hidden: (row["hidden"] as? NSNumber)?.boolValue ?? false,
                                        messages: integer(row["messages"]),
                                        firstAt: date(row["first_at"]),
                                        lastAt: date(row["last_at"]),
                                        createdAt: date(row["created_at"]),
                                        archivedAt: date(row["archived_at"]))
    }

    static func instructionRow(_ row: [String: Any]) -> HostInstructionDocument? {
        guard let name = row["name"] as? String, !name.isEmpty else { return nil }
        return HostInstructionDocument(name: name,
                                       label: (row["label"] as? String) ?? name,
                                       text: (row["text"] as? String) ?? "",
                                       chars: integer(row["chars"]),
                                       bytes: integer(row["bytes"]),
                                       limit: integer(row["limit"]),
                                       present: (row["present"] as? NSNumber)?.boolValue ?? true,
                                       modifiedAt: date(row["modified_at"]),
                                       error: row["error"] as? String)
    }

    static func integer(_ value: Any?) -> Int {
        (value as? NSNumber)?.intValue ?? 0
    }

    /// One row of `GET /v1/bots/{bot}/skills`: a name, and the line its file says about itself.
    ///
    /// Names-only is a shape an older host could answer with (`["arxiv", "spotify"]`), so a bare
    /// string decodes to a row with no description rather than being dropped: the name is still
    /// true, and the pane prints it alone.
    static func skillRow(_ row: [String: Any]) -> HostSkill? {
        guard let name = row["name"] as? String, !name.isEmpty else { return nil }
        return HostSkill(name: name,
                         description: ((row["description"] as? String) ?? "")
                            .trimmingCharacters(in: .whitespacesAndNewlines),
                         // Absent means an older host, whose list was only ever the loaded ones.
                         enabled: (row["enabled"] as? NSNumber)?.boolValue ?? true)
    }

    static func skillRow(_ name: String) -> HostSkill? {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : HostSkill(name: trimmed)
    }

    /// One row of `GET /v1/bots/{bot}/mcp-servers`. A name is the only field a caller cannot do
    /// without; the transport falls back to `stdio`, which is what the host assumes of an entry that
    /// does not say, and `url`/`command` stay nil rather than being invented as empty strings.
    ///
    /// `env_keys`/`header_keys` are key **names** — there is no field here a value could arrive in,
    /// which is the client-side half of the host's write-only rule.
    static func mcpServerRow(_ row: [String: Any]) -> HostMCPServer? {
        guard let name = row["name"] as? String, !name.isEmpty else { return nil }
        let url = (row["url"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let command = (row["command"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        return HostMCPServer(name: name,
                             transport: (row["transport"] as? String) ?? "stdio",
                             url: url,
                             command: command,
                             enabled: (row["enabled"] as? NSNumber)?.boolValue ?? true,
                             envKeys: (row["env_keys"] as? [String]) ?? [],
                             headerKeys: (row["header_keys"] as? [String]) ?? [])
    }

    // MARK: The host's harnesses and their logins

    /// `GET /v1/providers` — the host's harnesses, one row each (`opencode`, `omp`, `codex`).
    ///
    /// Host-scoped, with no bot in the path: a login is the harness's on this machine, and every bot
    /// that runs that harness uses the same one.
    public static func providersURL(base: URL) -> URL {
        base.appendingPathComponent("v1").appendingPathComponent("providers")
    }

    /// `POST /v1/providers/{driver}/login` and
    /// `GET /v1/providers/{driver}/login/{login_id}` — one flow, started then polled.
    ///
    /// Component by component, so a driver id is percent-encoded rather than reshaping the path.
    public static func harnessLoginURL(driver: String, loginID: String? = nil,
                                       base: URL) -> URL {
        var url = base.appendingPathComponent("v1")
            .appendingPathComponent("providers")
            .appendingPathComponent(driver)
            .appendingPathComponent("login")
        if let loginID, !loginID.isEmpty {
            url = url.appendingPathComponent(loginID)
        }
        return url
    }

    /// `POST /v1/providers/{driver}/login/cancel` — the owner closed the sheet while it waited.
    public static func harnessLoginCancelURL(driver: String, base: URL) -> URL {
        harnessLoginURL(driver: driver, loginID: nil, base: base)
            .appendingPathComponent("cancel")
    }

    /// `PUT|DELETE /v1/providers/{driver}/providers/{provider}` — one provider's key, written or
    /// cleared. The key travels in the PUT's body and nowhere else: not in a URL, not in a header,
    /// not in a log line.
    public static func harnessProviderURL(driver: String, provider: String,
                                          base: URL) -> URL {
        base.appendingPathComponent("v1")
            .appendingPathComponent("providers")
            .appendingPathComponent(driver)
            .appendingPathComponent("providers")
            .appendingPathComponent(provider)
    }

    /// `GET /v1/providers/{driver}/models` — what one harness can run, without naming a bot.
    ///
    /// The model sheet reads a bot's catalogue through `GET /v1/models?bot=` (the bot's harness is
    /// the host's fact); this is the same catalogue asked for a harness the app is about to give to a
    /// bot that does not exist yet.
    public static func harnessModelsURL(driver: String, base: URL) -> URL {
        base.appendingPathComponent("v1")
            .appendingPathComponent("providers")
            .appendingPathComponent(driver)
            .appendingPathComponent("models")
    }

    /// The host's three harnesses, with login state, account and setup. No subprocess on the host
    /// and no value anywhere.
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

    /// `POST /v1/providers/{driver}/login` — start that harness's sign-in, `202` with a handle.
    ///
    /// The answer says where the owner goes and what to type there. Nothing about a credential is in
    /// it: a `chatgpt` flow finishes on ChatGPT's own site, and the app learns the outcome by asking
    /// [`harnessLoginStatus`] for it.
    public func startHarnessLogin(driver: String) async throws -> HarnessLoginTicket {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessLoginURL(driver: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        // Starting `codex login` may launch a CLI and wait for its first frame.
        request.timeoutInterval = max(timeout, 30)
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data("{}".utf8)
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let ticket = HarnessLoginTicket.decode(object)
            else { throw BotEventsError.malformedResponse }
            return ticket
        case 404, 405:
            throw BotEventsError.providersUnavailable
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `GET /v1/providers/{driver}/login/{login_id}` — how the flow is going.
    ///
    /// Polled while the sheet is open. `state: ready` is the host saying the CLI now holds a login;
    /// `pending` is "still waiting for the owner"; `none` is a flow that ended without one, and the
    /// host's `detail` says why when it said anything.
    public func harnessLoginStatus(driver: String, loginID: String) async throws -> HarnessLoginStatus {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !loginID.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessLoginURL(driver: name, loginID: loginID,
                                                           base: endpoint.baseURL))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { throw BotEventsError.malformedResponse }
            return HarnessLoginStatus.decode(object)
        case 404, 405:
            throw BotEventsError.providersUnavailable
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `POST /v1/providers/{driver}/login/cancel` — stop waiting. A flow that is already gone is not
    /// an error: another device may have finished it first.
    public func cancelHarnessLogin(driver: String) async throws {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessLoginCancelURL(driver: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data("{}".utf8)
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            return
        case 404:
            return
        case 405:
            throw BotEventsError.providersUnavailable
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `PUT /v1/providers/{driver}/providers/{provider}` — store one provider's key, write-only.
    ///
    /// The key is an argument and nothing else. The timeout is longer than a read because the host
    /// starts the CLI to answer "accepted or not" before replying, and the reply is a mask plus the
    /// id it stored — never the value.
    public func setHarnessProviderKey(driver: String, provider: String,
                                      key: String) async throws -> HarnessProviderWrite {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        let slug = provider.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !slug.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessProviderURL(driver: name, provider: slug,
                                                              base: endpoint.baseURL))
        request.httpMethod = "PUT"
        request.timeoutInterval = max(timeout, 45)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        // The one body the value ever travels in.
        request.httpBody = try JSONSerialization.data(withJSONObject: ["key": key])
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let write = HarnessProviderWrite.decode(object)
            else { throw BotEventsError.malformedResponse }
            return write
        case 404, 405:
            throw BotEventsError.providersUnavailable
        default:
            // The host's refusal never quotes the body, so this detail is safe to show.
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `DELETE /v1/providers/{driver}/providers/{provider}` — clear one provider's key.
    ///
    /// `false` — not an error — when the host answers `404`: another device already removed it, and
    /// the row should disappear rather than an alert appear.
    @discardableResult
    public func deleteHarnessProviderKey(driver: String, provider: String) async throws -> Bool {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        let slug = provider.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !slug.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessProviderURL(driver: name, provider: slug,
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

    /// `GET /v1/providers/{driver}/models` — one harness's catalogue, for a bot that does not exist
    /// yet. The same shape `GET /v1/models?bot=` answers, decoded by the same code.
    public func harnessModels(driver: String) async throws -> ModelCatalog {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessModelsURL(driver: name, base: endpoint.baseURL))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            else { throw BotEventsError.malformedResponse }
            return ModelCatalog.decode(object)
        case 404, 405:
            throw BotEventsError.providersUnavailable
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `GET /v1/harness` — every driver's version, and whether the image's pin has moved past it.
    ///
    /// `nil` is the host saying it has no such route (`404`/`405`): an older `duned` is not a
    /// failure the person can fix in this window, so the pane says one sentence and draws no
    /// numbers rather than an empty table that reads as "no harnesses".
    public func harnessBoard() async throws -> [HostHarness]? {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessBoardURL(base: endpoint.baseURL))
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
            return rows.compactMap(HostHarness.decode)
        case 404, 405:
            return nil
        default:
            throw BotEventsError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `POST /v1/harness/{driver}/update` — start one install, `202` with its job.
    ///
    /// Every refusal here is the host's own sentence and surfaces as `.hostRefused`: a driver with
    /// no npm package (`422 not_updatable`), a host with no `npm` (`409 no_package_manager`), and
    /// one already running (`409 update_running`, naming the job). The app prints those words; it
    /// does not paraphrase a rule the host wrote for the person.
    public func startHarnessUpdate(driver: String) async throws -> HarnessUpdateJob {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessUpdateURL(driver: name, base: endpoint.baseURL))
        request.httpMethod = "POST"
        // The route answers at once with a job id; the install runs behind it.
        request.timeoutInterval = max(timeout, 30)
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = Data("{}".utf8)
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            return try Self.job(from: data)
        case 404, 405:
            throw BotEventsError.harnessesUnavailable
        default:
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
    }

    /// `GET /v1/harness/{driver}/update/{job}` — one poll of a running install.
    ///
    /// The host keeps the job after the connection that started it has gone, which is the whole
    /// reason this is a job and not a stream.
    public func harnessUpdateJob(driver: String, job: String) async throws -> HarnessUpdateJob {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        let id = job.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !id.isEmpty else { throw BotEventsError.malformedResponse }
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.harnessUpdateJobURL(driver: name, job: id,
                                                               base: endpoint.baseURL))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let (data, response) = try await perform(request, via: endpoint)
        guard let http = response as? HTTPURLResponse else { throw BotEventsError.notHTTP }
        switch http.statusCode {
        case 200..<300:
            return try Self.job(from: data)
        case 404, 405:
            // A job id this host gave us, now missing: it restarted mid-install. The host's own
            // sentence when it sent one, and never a code.
            throw BotEventsError.hostRefused(
                status: http.statusCode,
                detail: Self.detail(from: data)
                    ?? "the host no longer has that update job — it may have restarted while the install ran")
        default:
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
    }

    /// Both update routes wrap the job in `{"job": …}` (`update::start_route`, `update::job_route`).
    private static func job(from data: Data) throws -> HarnessUpdateJob {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let job = object["job"] as? [String: Any],
              let decoded = HarnessUpdateJob.decode(job)
        else { throw BotEventsError.malformedResponse }
        return decoded
    }

    /// The three harness-version routes, as URLs, so a pane or a test can check them without a host.
    ///
    /// An update is a **job**: `202` with an id that is polled, because an `npm install` outlives a
    /// connection and an app that is backgrounded must be able to pick the same id up again.
    public static func harnessBoardURL(base: URL) -> URL {
        base.appendingPathComponent("v1").appendingPathComponent("harness")
    }

    /// `POST /v1/harness/{driver}/update` — install the newest npm release into the volume.
    public static func harnessUpdateURL(driver: String, base: URL) -> URL {
        harnessBoardURL(base: base)
            .appendingPathComponent(driver)
            .appendingPathComponent("update")
    }

    /// `GET /v1/harness/{driver}/update/{job}` — how far that install has got.
    public static func harnessUpdateJobURL(driver: String, job: String, base: URL) -> URL {
        harnessUpdateURL(driver: driver, base: base).appendingPathComponent(job)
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

    /// The participants of a bot-message row, from the host's `bot_message` block.
    ///
    /// Pure and additive: an older host sends no block, an older client ignores one, and a row is
    /// still drawn as the message it is either way. A block without both ends is not a bot message —
    /// a direction with nobody on one side would draw an arrow to an empty name.
    static func botMessage(_ value: Any?) -> TranscriptEntry.BotMessage? {
        guard let object = value as? [String: Any],
              let from = object["from"] as? String, !from.isEmpty,
              let to = object["to"] as? String, !to.isEmpty
        else { return nil }
        return TranscriptEntry.BotMessage(
            from: from,
            to: to,
            direction: (object["direction"] as? String) == "out" ? "out" : "in",
            text: (object["text"] as? String) ?? "",
            reply: (object["reply"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        )
    }
}

/// Kept tiny and explicit so `send(_:url:)` has one verb type instead of a bare string.
enum HTTPVerb: String, Sendable {
    case get = "GET"
    case post = "POST"
    case put = "PUT"
    case patch = "PATCH"
    case delete = "DELETE"
}
