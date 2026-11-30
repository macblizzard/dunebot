import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// The credential a paired app holds, and the short-lived tokens it spends.
///
/// ## The contract (`duned/src/routes.rs`, `duned/src/auth.rs`)
///
/// `POST /v1/pair/claim` redeems a one-use code and answers the **durable** pair:
/// `{device_id, refresh_token, protocol_version}`. That pair is the pairing; it is the only
/// credential that has to survive a relaunch.
///
/// `POST /v1/token` exchanges the pair for `{access_token, ws_ticket, expires_in}`:
///
/// * `access_token` is what `require_device` verifies (`Tickets::verify_access`) on every
///   authenticated route. It lives **300 seconds** (`ACCESS_TTL_SECONDS`, `duned/src/main.rs`) and
///   `expires_in` says so.
/// * `ws_ticket` is a **30-second, single-use** credential for exactly one socket upgrade
///   (`Tickets::consume_ticket`). It is not an API bearer: sending it to a route spends it, and a
///   second use is a 401 by construction.
///
/// Two defects followed from the old app treating those as one thing: a `ws_ticket` minted per
/// request was spent by that request, so anything that held it longer — a re-dial after a backoff, a
/// retry, a stream opened minutes after it was minted — presented a credential that had already
/// expired; and no access token was ever asked for, so nothing could be refreshed. This type is the
/// correction: it keeps the device pair, mints an access token when it has none, refreshes it 30
/// seconds before the host says it dies, and refreshes **once** on a 401/403 before retrying the
/// same request exactly once.
///
/// A refused refresh is terminal and is not retried: the device pair is gone (revoked, rotated, or a
/// host that was re-initialised), and no number of attempts will bring it back. The state becomes
/// `.needsPairing`, which the UI shows and this type keeps saying without touching the network — so
/// a dead pairing stops hammering the host instead of printing a 401 per sweep.
public actor HostCredential {

    // MARK: The durable pair

    /// `device_id` + `refresh_token`, exactly the two strings `pair/claim` answered.
    public struct Pair: Sendable, Equatable, Codable {
        public let deviceID: String
        public let refreshToken: String

        public init(deviceID: String, refreshToken: String) {
            self.deviceID = deviceID
            self.refreshToken = refreshToken
        }
    }

    /// Whether this credential can still mint a token.
    public enum State: Sendable, Equatable {
        case paired
        /// The host refused the refresh token. Nothing here recovers without a new pairing code.
        case needsPairing(String)
    }

    public enum Failure: LocalizedError, Equatable {
        /// The durable pair is gone; a pairing code is the only way back.
        case needsPairing(String)
        /// The host answered the refresh with a status: `401`/`403` means the pair is dead,
        /// anything else (a proxy's `502`, a `503`) is the host being unreachable, not a refusal.
        case refused(status: Int, detail: String?)
        /// A 2xx whose body did not carry `access_token`.
        case malformed(String)
        case unreachable(String)

        public var errorDescription: String? {
            switch self {
            case .needsPairing(let why):
                return why
            case .refused(let status, let detail):
                let suffix = detail.map { ": \($0)" } ?? ""
                // A 5xx is not the token's fault: `/v1/token` answers 200 or 401 and nothing else
                // (`duned/src/routes.rs`), so a 502 came from the proxy in front of a host that was
                // not there. Calling it "the host refused the device token (502)" is what sent the
                // last reader hunting a credential problem that did not exist.
                if status >= 500 {
                    return "the host could not answer for a device token (\(status))\(suffix)"
                }
                return "the host refused the device token (\(status))\(suffix)"
            case .malformed(let why):
                return "the host's token response was not readable: \(why)"
            case .unreachable(let why):
                return "could not reach the host for a device token (\(why))"
            }
        }

        /// The one failure that asks the person for a code rather than a retry.
        public var asksForPairing: Bool {
            switch self {
            case .needsPairing, .refused(status: 401, detail: _), .refused(status: 403, detail: _):
                return true
            default:
                return false
            }
        }
    }

    /// Refresh this long before the host's own `expires_in` runs out.
    ///
    /// 30 s is several round trips of headroom on a tailnet and short enough that a token is never
    /// thrown away while it is still usable — the app mints roughly once every 4½ minutes.
    public static let refreshLeeway: TimeInterval = 30

    /// The sentence a person reads when the durable pair stops working. One wording, everywhere.
    public static let rePairMessage =
        "The host no longer accepts this device's refresh token. Pair this Mac again with a new code from `dunebot pair`."

    // MARK: State

    private let origin: URL
    private let pair: Pair
    private let session: URLSession
    private let now: @Sendable () -> Date
    private let leeway: TimeInterval

    /// The live access token and the instant the host said it stops working.
    private var accessToken: String?
    private var expiresAt: Date?
    /// Set once a refresh has been refused; `bearer()` then throws without a request.
    private var state: State = .paired
    /// One refresh at a time, shared by every caller waiting on it. A screen that asks for a bearer
    /// while another is refreshing waits for that answer instead of minting a second token.
    private var minting: Task<String, Error>?

    /// How many times this credential has minted an access token, and when the last one landed.
    /// Read by the log and by the tests; never by a decision.
    public private(set) var mintCount = 0

    public init(origin: URL,
                pair: Pair,
                session: URLSession = .shared,
                leeway: TimeInterval = HostCredential.refreshLeeway,
                now: @escaping @Sendable () -> Date = { Date() }) {
        self.origin = origin
        self.pair = pair
        self.session = session
        self.leeway = leeway
        self.now = now
    }

    /// A credential that already holds a token, for previews and for tests that must not mint.
    ///
    /// The pair is deliberately empty: a value built this way cannot refresh, so a test that
    /// expects a refresh has to build a real one and answer `/v1/token` itself. The token is set in
    /// the initialiser rather than after it, so there is no window in which a `bearer()` would try
    /// to mint against that empty pair.
    public static func seeded(origin: URL,
                              accessToken: String,
                              expiresIn: TimeInterval,
                              session: URLSession = .shared) -> HostCredential {
        HostCredential(origin: origin,
                       pair: Pair(deviceID: "", refreshToken: ""),
                       session: session,
                       leeway: HostCredential.refreshLeeway,
                       now: { Date() },
                       seeded: (accessToken, Date().addingTimeInterval(expiresIn)))
    }

    private init(origin: URL,
                 pair: Pair,
                 session: URLSession,
                 leeway: TimeInterval,
                 now: @escaping @Sendable () -> Date,
                 seeded: (String, Date)) {
        self.origin = origin
        self.pair = pair
        self.session = session
        self.leeway = leeway
        self.now = now
        self.accessToken = seeded.0
        self.expiresAt = seeded.1
    }

    // MARK: Reading the state

    /// `nil` while the pair is good; the sentence to show once the host has refused it.
    public var pairingRefusal: String? {
        if case .needsPairing(let why) = state { return why }
        return nil
    }

    /// The host's origin, for a caller that has to build a URL next to the token.
    public var hostOrigin: URL { origin }

    /// The device these tokens belong to — for a log line, not for a decision.
    public var deviceID: String { pair.deviceID }

    /// Whether a fresh access token is already in hand. Never triggers a request.
    public func hasFreshToken() -> Bool {
        guard let accessToken, !accessToken.isEmpty, let expiresAt else { return false }
        return expiresAt.timeIntervalSince(now()) > leeway
    }

    /// Forget the cached token. The next `bearer()` mints one. Used when a host answers 401 for a
    /// token it should have accepted (a restart with no persisted tokens, a clock skew).
    public func dropToken() {
        accessToken = nil
        expiresAt = nil
    }

    /// Mark the pairing dead. Idempotent, and the message is shown as written.
    public func markNeedsPairing(_ why: String = HostCredential.rePairMessage) {
        state = .needsPairing(why)
        accessToken = nil
        expiresAt = nil
    }

    // MARK: The token

    /// The bearer for one authenticated request, minting or refreshing first when needed.
    public func bearer() async throws -> String {
        if case .needsPairing(let why) = state { throw Failure.needsPairing(why) }
        if let accessToken, let expiresAt, expiresAt.timeIntervalSince(now()) > leeway {
            return accessToken
        }
        return try await refresh(force: false)
    }

    /// `POST /v1/token` — the only place an access token comes from.
    ///
    /// `force` is the 401/403 path: the token may still look fresh by the host's clock, so the
    /// caller that was just refused asks for a new one regardless of what this side believes.
    @discardableResult
    public func refresh(force: Bool) async throws -> String {
        if case .needsPairing(let why) = state { throw Failure.needsPairing(why) }
        if !force, let accessToken, let expiresAt, expiresAt.timeIntervalSince(now()) > leeway {
            return accessToken
        }
        if let minting { return try await minting.value }
        let task = Task { try await self.mint() }
        minting = task
        defer { minting = nil }
        return try await task.value
    }

    private func mint() async throws -> String {
        guard !pair.deviceID.isEmpty, !pair.refreshToken.isEmpty else {
            // A record with no device pair is the old shape: a one-use ticket kept as if it were a
            // credential. It cannot be exchanged, so it is a pairing request, not a retry.
            markNeedsPairing(PairingMigration.legacyMessage)
            throw Failure.needsPairing(PairingMigration.legacyMessage)
        }
        var request = URLRequest(url: origin.appendingPathComponent("v1/token"))
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.httpBody = try JSONEncoder().encode(TokenBody(deviceID: pair.deviceID,
                                                              refreshToken: pair.refreshToken))

        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw Failure.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else {
            throw Failure.malformed("the answer was not HTTP")
        }
        guard (200..<300).contains(http.statusCode) else {
            let detail = Self.detail(from: data)
            if http.statusCode == 401 || http.statusCode == 403 {
                // The pair is dead. Say so once and stop: a device that keeps presenting a revoked
                // refresh token is how a host's log fills with 401s from a window nobody is looking
                // at.
                markNeedsPairing()
                throw Failure.refused(status: http.statusCode, detail: detail)
            }
            // 429/5xx/502 through a proxy: the host could not answer, which says nothing about the
            // pair. The token stays cached and the next caller retries.
            throw Failure.refused(status: http.statusCode, detail: detail)
        }
        guard let decoded = try? JSONDecoder().decode(TokenResponse.self, from: data),
              !decoded.accessToken.isEmpty else {
            throw Failure.malformed("no access_token")
        }
        accessToken = decoded.accessToken
        // `expires_in` is the host's own statement (300 today). A response without it is treated as
        // already due for refresh, not as forever-valid: guessing longer is how a client ends up
        // holding a dead token.
        expiresAt = now().addingTimeInterval(decoded.expiresIn ?? 0)
        mintCount += 1
        return decoded.accessToken
    }

    // MARK: Requests

    /// One authenticated request: attach the bearer, and on a 401/403 refresh **once** and retry the
    /// same request exactly once.
    ///
    /// The retry is bounded on purpose. A loop here would turn a revoked device into a request
    /// storm against a host that has already said no, and every route this is used for is
    /// idempotent enough that one retry is safe (a read, a submit that the daemon de-duplicates by
    /// turn id, a revoke that answers `false` when repeated).
    public func send(_ request: URLRequest) async throws -> (data: Data, http: HTTPURLResponse) {
        let first = try await sendOnce(request)
        guard first.http.statusCode == 401 || first.http.statusCode == 403 else { return first }
        // The host refused a token it should have accepted. Ask for a new one; if that is refused
        // too, `refresh` has already marked the pairing dead and this throws `.needsPairing`.
        _ = try await refresh(force: true)
        return try await sendOnce(request)
    }

    private func sendOnce(_ request: URLRequest) async throws -> (data: Data, http: HTTPURLResponse) {
        let bearer = try await bearer()
        var authorized = request
        authorized.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        let (data, response) = try await session.data(for: authorized)
        guard let http = response as? HTTPURLResponse else {
            throw Failure.malformed("the answer was not HTTP")
        }
        return (data, http)
    }

    /// The streaming form of `send`: a `text/event-stream` is read as it lands, so the response is
    /// handed back as bytes rather than buffered into `Data`.
    ///
    /// The same one-retry rule applies at dial time: a 401/403 here is the credential expiring
    /// between heartbeats, and re-dialling once with a fresh token is what turns a stream that would
    /// otherwise sit refused for the rest of the app's life into one that opens.
    public func openStream(_ request: URLRequest) async throws -> (bytes: URLSession.AsyncBytes,
                                                                  http: HTTPURLResponse) {
        let first = try await streamOnce(request)
        guard first.http.statusCode == 401 || first.http.statusCode == 403 else { return first }
        _ = try await refresh(force: true)
        return try await streamOnce(request)
    }

    private func streamOnce(_ request: URLRequest) async throws -> (bytes: URLSession.AsyncBytes,
                                                                   http: HTTPURLResponse) {
        let bearer = try await bearer()
        var authorized = request
        authorized.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        let (bytes, response) = try await session.bytes(for: authorized)
        guard let http = response as? HTTPURLResponse else {
            throw Failure.malformed("the stream answer was not HTTP")
        }
        return (bytes, http)
    }

    // MARK: Bodies

    private struct TokenBody: Encodable {
        let deviceID: String
        let refreshToken: String

        enum CodingKeys: String, CodingKey {
            case deviceID = "device_id"
            case refreshToken = "refresh_token"
        }
    }

    /// `access_token` and `expires_in` only.
    ///
    /// `ws_ticket` is deliberately **not** decoded: a ticket belongs to one socket upgrade, and a
    /// type that carried it here would be an invitation to use it as the bearer again.
    private struct TokenResponse: Decodable {
        let accessToken: String
        let expiresIn: TimeInterval?

        enum CodingKeys: String, CodingKey {
            case accessToken = "access_token"
            case expiresIn = "expires_in"
        }
    }

    /// FastAPI and axum both answer failures as `{"detail": "…"}`; the words distinguish "bad token"
    /// from "device revoked" and are worth showing verbatim.
    private static func detail(from data: Data) -> String? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        return object["detail"] as? String
    }
}

// MARK: - The old shape

/// A pairing record written before the credential split stored a **one-use ticket** where the
/// refresh token belongs. Such a record cannot mint anything, and presenting it as a bearer is how
/// the app looked connected for exactly one request and then failed every call.
///
/// Recognising it is the migration: the app asks for a pairing code **once**, says why, and stops
/// dialling — it never silently reuses the ticket.
public enum PairingMigration {
    /// What a person reads when the stored record is the old shape.
    public static let legacyMessage =
        "This Mac's saved pairing holds a one-use ticket, not a device credential. It cannot be refreshed — pair again with a code from `dunebot pair`."

    /// A ticket is not a device: it has no `device_id`, is opaque, and is not a refresh token. The
    /// two shapes are both base64url, so the record's own field is the only honest test — which is
    /// what `PairingAddress.isTicketOnly` is.
    public static func isLegacyRecord(deviceID: String, refreshToken: String) -> Bool {
        deviceID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            || refreshToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}

// MARK: - One credential per host

/// The process-wide place to ask for a host's bearer.
///
/// One `HostCredential` per `(origin, device_id)`, so the 300-second access token is minted once and
/// refreshed in place no matter how many clients ask. Without this, a window with six HTTP clients
/// would mint six tokens per expiry, and a refused refresh would be discovered six times.
public actor HostCredentials {
    private var byHost: [String: HostCredential] = [:]

    public init() {}

    /// The credential for this host and device, created on first ask.
    ///
    /// Keyed by origin **and** device id: re-pairing the same host makes a new device row, and the
    /// old row's refusal must not follow the new pairing around.
    public func credential(origin: URL,
                           pair: HostCredential.Pair,
                           session: URLSession = .shared) -> HostCredential {
        let key = "\(origin.absoluteString)#\(pair.deviceID)"
        if let existing = byHost[key] { return existing }
        let made = HostCredential(origin: origin, pair: pair, session: session)
        byHost[key] = made
        return made
    }

    /// Unpair: the next ask for this host mints a credential from whatever the store now holds.
    public func forget(origin: URL, deviceID: String) {
        byHost.removeValue(forKey: "\(origin.absoluteString)#\(deviceID)")
    }

    /// Every host this process has a credential for, for the unpair path and the log.
    public func clear() {
        byHost.removeAll()
    }
}
