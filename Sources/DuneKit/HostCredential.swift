import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// The credential a signed-in app holds, and the short-lived tokens it spends.
///
/// There are two ways into a host, and this type holds either of them — one credential path, not
/// two:
///
/// * **A device credential** (`Source.device`) — the pair `POST /v1/pair/claim` answers:
///   `{device_id, refresh_token}`. It is exchanged for a 300-second access token, which is what
///   every authenticated route accepts.
/// * **An account session** (`Source.account`) — what `POST /v1/account/login` answers for a
///   username and password (`AccountSession`). Its `token` **is** the bearer: `require_device`
///   checks it through `accounts::authenticate` on the same routes, so nothing is minted and
///   nothing is refreshed. It lives 30 days absolute / 7 days idle.
///
/// ## The device contract (`duned/src/routes.rs`, `duned/src/auth.rs`)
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
///
/// ## The account case
///
/// An account session cannot be refreshed — there is no refresh token, and the host has no route
/// that extends one. So a 401/403 is not "mint again": it is the session being revoked, idled out or
/// reset, and the answer is `.needsSignIn` with one sentence, which the app shows **and** signs out
/// on (`onSignOut`). An expired session therefore asks for the password again instead of 401-ing
/// silently on every call. `send`/`openStream`/`refresh` keep exactly the same shape for both
/// sources: the difference is what `refresh` does when it is asked, not whether it is asked.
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

    /// Which of the two credentials this is. Everything else in this type is written once, over this.
    public enum Source: Sendable, Equatable {
        case device(Pair)
        case account(AccountSession)

        /// The host-side identity: the device id, or the session id. For a log line and a key — never
        /// for a decision.
        public var identity: String {
            switch self {
            case .device(let pair): return pair.deviceID
            case .account(let account): return account.sessionID
            }
        }

        public var isAccount: Bool {
            if case .account = self { return true }
            return false
        }

        public var account: AccountSession? {
            if case .account(let account) = self { return account }
            return nil
        }

        public var pair: Pair? {
            if case .device(let pair) = self { return pair }
            return nil
        }
    }

    /// Whether this credential can still act.
    public enum State: Sendable, Equatable {
        /// Usable: a pair that can mint, or a session that has not expired.
        case ready
        /// The host refused the refresh token. Nothing here recovers without a new pairing code.
        case needsPairing(String)
        /// The host refused the session (revoked, idle-expired, or reset). Only a password fixes it.
        case needsSignIn(String)
    }

    public enum Failure: LocalizedError, Equatable {
        /// The durable pair is gone; a pairing code is the only way back.
        case needsPairing(String)
        /// The account session is gone; a username and password is the only way back.
        case needsSignIn(String)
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
            case .needsSignIn(let why):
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

        /// The one failure that asks the person for a password rather than a retry.
        public var asksForSignIn: Bool {
            if case .needsSignIn = self { return true }
            return false
        }
    }

    /// Refresh this long before the host's own `expires_in` runs out.
    ///
    /// 30 s is several round trips of headroom on a tailnet and short enough that a token is never
    /// thrown away while it is still usable — the app mints roughly once every 4½ minutes.
    public static let refreshLeeway: TimeInterval = 30

    /// How long one `POST /v1/token` may take, and how many attempts share one refresh.
    ///
    /// A phone waking from sleep can hold a dead HTTP/2 connection for twenty seconds before the
    /// system gives up on it; the token endpoint is then the first request on it, and every other
    /// call on screen queues behind this one mint (the reported "Opening…" freeze). A short bound
    /// abandons a dead socket quickly and a second attempt rides the fresh one.
    public static let mintTimeout: TimeInterval = 5
    public static let mintAttempts = 2

    /// The sentence a person reads when a credential from before the removal stops working. One
    /// wording, everywhere: the cure is a password, because no new code can be issued.
    public static let rePairMessage =
        "The host no longer accepts this device's refresh token. Sign in again with your username and password."

    /// The sentence a person reads when the host refuses the account session — a revoke from the
    /// device list, the 7-day idle window, `duned user reset`, or an expiry. It names the fix, which
    /// is a password, not a pairing code.
    public static let reSignInMessage =
        "The host no longer accepts this sign-in — it expired or was revoked. Sign in again with your username and password."

    /// The same refusal, when this side can see the absolute deadline has passed without a request.
    public static let expiredMessage =
        "This sign-in has expired. Sign in again with your username and password."

    // MARK: State

    private let origin: URL
    private let source: Source
    private let session: URLSession
    private let now: @Sendable () -> Date
    private let leeway: TimeInterval
    /// Called **once** when this credential flips to `.needsSignIn`, so the app can sign out and put
    /// the sign-in screen up rather than showing a 401 on every screen. Never called for a pairing.
    private var onSignOut: (@Sendable (String) -> Void)?

    /// The live access token and the instant the host said it stops working.
    private var accessToken: String?
    private var expiresAt: Date?
    /// Set once a refresh has been refused; `bearer()` then throws without a request.
    private var state: State = .ready
    /// One refresh at a time, shared by every caller waiting on it. A screen that asks for a bearer
    /// while another is refreshing waits for that answer instead of minting a second token.
    private var minting: Task<String, Error>?

    /// How many times this credential has minted an access token, and when the last one landed.
    /// Read by the log and by the tests; never by a decision.
    public private(set) var mintCount = 0

    public init(origin: URL,
                source: Source,
                session: URLSession = .shared,
                leeway: TimeInterval = HostCredential.refreshLeeway,
                now: @escaping @Sendable () -> Date = { Date() },
                onSignOut: (@Sendable (String) -> Void)? = nil) {
        self.origin = origin
        self.source = source
        self.session = session
        self.leeway = leeway
        self.now = now
        self.onSignOut = onSignOut
    }

    /// A device credential. The account case has its own initialiser above; this one stays so every
    /// existing call site reads the same.
    public init(origin: URL,
                pair: Pair,
                session: URLSession = .shared,
                leeway: TimeInterval = HostCredential.refreshLeeway,
                now: @escaping @Sendable () -> Date = { Date() },
                onSignOut: (@Sendable (String) -> Void)? = nil) {
        self.origin = origin
        self.source = .device(pair)
        self.session = session
        self.leeway = leeway
        self.now = now
        self.onSignOut = onSignOut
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
        self.source = .device(pair)
        self.session = session
        self.leeway = leeway
        self.now = now
        self.onSignOut = nil
        self.accessToken = seeded.0
        self.expiresAt = seeded.1
    }

    // MARK: Reading the state

    /// `nil` while the pair is good; the sentence to show once the host has refused it.
    public var pairingRefusal: String? {
        if case .needsPairing(let why) = state { return why }
        return nil
    }

    /// `nil` while the session is good; the sentence to show once the host has refused it. The two
    /// accessors exist so a screen that only knows about pairing does not print "pair again" over an
    /// account's revoked sign-in.
    public var signInRefusal: String? {
        if case .needsSignIn(let why) = state { return why }
        return nil
    }

    /// The host's origin, for a caller that has to build a URL next to the token.
    public var hostOrigin: URL { origin }

    /// The device these tokens belong to — for a log line, not for a decision. For an account session
    /// this is the session id, which is the identity the host's device list knows it by.
    public var deviceID: String { source.identity }

    /// Which credential this is, for a caller that has to branch on it (the device list route).
    public var credentialSource: Source { source }

    /// Whether a fresh credential is already in hand. Never triggers a request.
    public func hasFreshToken() -> Bool {
        switch source {
        case .account(let account):
            return !account.token.isEmpty && !account.isPastAbsoluteExpiry(now: now())
        case .device:
            guard let accessToken, !accessToken.isEmpty, let expiresAt else { return false }
            return expiresAt.timeIntervalSince(now()) > leeway
        }
    }

    /// Forget the cached token. The next `bearer()` mints one. Used when a host answers 401 for a
    /// token it should have accepted (a restart with no persisted tokens, a clock skew). An account
    /// session has nothing cached to forget; this is a no-op there rather than an error.
    public func dropToken() {
        accessToken = nil
        expiresAt = nil
    }

    /// Install the sign-out handler after the fact — the app builds this credential inside `init`,
    /// before its own stored properties exist, so it wires the callback once the window is built.
    /// The handler is `@MainActor` (every caller's next move is UI) and the hop is made here.
    public func setSignOutHandler(_ handler: @escaping @MainActor (String) -> Void) {
        onSignOut = { message in
            Task { @MainActor in handler(message) }
        }
    }

    /// Mark the pairing dead. Idempotent, and the message is shown as written.
    public func markNeedsPairing(_ why: String = HostCredential.rePairMessage) {
        state = .needsPairing(why)
        accessToken = nil
        expiresAt = nil
    }

    /// Mark the account session dead. Idempotent **per message**, and it fires `onSignOut` exactly
    /// once: a screen with six calls in flight learns the session is gone from one sentence, not
    /// from six.
    public func markNeedsSignIn(_ why: String = HostCredential.reSignInMessage) {
        let already = signInRefusal != nil
        state = .needsSignIn(why)
        accessToken = nil
        expiresAt = nil
        guard !already else { return }
        onSignOut?(why)
    }

    // MARK: The token

    /// The bearer for one authenticated request, minting or refreshing first when needed.
    public func bearer() async throws -> String {
        if case .needsPairing(let why) = state { throw Failure.needsPairing(why) }
        if case .needsSignIn(let why) = state { throw Failure.needsSignIn(why) }
        switch source {
        case .account(let account):
            // The session token *is* the bearer: no exchange, no 300-second life. Only the absolute
            // deadline is checked here; the idle one is the host's, because it moves on every
            // request and a copy kept on this side would go stale and sign a working session out.
            guard !account.isPastAbsoluteExpiry(now: now()) else {
                markNeedsSignIn(HostCredential.expiredMessage)
                throw Failure.needsSignIn(HostCredential.expiredMessage)
            }
            return account.token
        case .device:
            if let accessToken, let expiresAt, expiresAt.timeIntervalSince(now()) > leeway {
                return accessToken
            }
            return try await refresh(force: false)
        }
    }

    /// The device path's `POST /v1/token`; the account path's answer to the same question.
    ///
    /// `force` is the 401/403 path: the token may still look fresh by the host's clock, so the
    /// caller that was just refused asks for a new one regardless of what this side believes. For an
    /// account session there is nothing to ask for — a refused session is over — so `force` records
    /// the refusal and throws `.needsSignIn`, once.
    @discardableResult
    public func refresh(force: Bool) async throws -> String {
        if case .needsPairing(let why) = state { throw Failure.needsPairing(why) }
        if case .needsSignIn(let why) = state { throw Failure.needsSignIn(why) }
        switch source {
        case .account(let account):
            if force {
                markNeedsSignIn()
                throw Failure.needsSignIn(HostCredential.reSignInMessage)
            }
            guard !account.isPastAbsoluteExpiry(now: now()) else {
                markNeedsSignIn(HostCredential.expiredMessage)
                throw Failure.needsSignIn(HostCredential.expiredMessage)
            }
            return account.token
        case .device:
            if !force, let accessToken, let expiresAt, expiresAt.timeIntervalSince(now()) > leeway {
                return accessToken
            }
            if let minting { return try await minting.value }
            let task = Task { try await self.mint() }
            minting = task
            defer { minting = nil }
            return try await task.value
        }
    }

    private func mint() async throws -> String {
        guard case .device(let pair) = source else {
            // Unreachable: `refresh` routes an account session before it gets here. Keeping the guard
            // means a future caller cannot accidentally mint against a session.
            markNeedsSignIn(HostCredential.reSignInMessage)
            throw Failure.needsSignIn(HostCredential.reSignInMessage)
        }
        guard !pair.deviceID.isEmpty, !pair.refreshToken.isEmpty else {
            // A record with no device pair is the old shape: a one-use ticket kept as if it were a
            // credential. It cannot be exchanged, so it is a pairing request, not a retry.
            markNeedsPairing(PairingMigration.legacyMessage)
            throw Failure.needsPairing(PairingMigration.legacyMessage)
        }
        let body = try JSONEncoder().encode(TokenBody(deviceID: pair.deviceID,
                                                      refreshToken: pair.refreshToken))
        var lastTransport: String?
        for attempt in 0..<Self.mintAttempts {
            var request = URLRequest(url: origin.appendingPathComponent("v1/token"))
            request.httpMethod = "POST"
            request.timeoutInterval = Self.mintTimeout
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.setValue("application/json", forHTTPHeaderField: "Accept")
            request.httpBody = body

            let data: Data
            let response: URLResponse
            do {
                (data, response) = try await session.data(for: request)
            } catch {
                // A transport failure says nothing about the pair: try once more on a fresh
                // socket, then let the caller hear the real reason.
                lastTransport = error.localizedDescription
                if attempt + 1 < Self.mintAttempts {
                    try? await Task.sleep(nanoseconds: 250_000_000)
                }
                continue
            }
            guard let http = response as? HTTPURLResponse else {
                throw Failure.malformed("the answer was not HTTP")
            }
            guard (200..<300).contains(http.statusCode) else {
                let detail = Self.detail(from: data)
                if http.statusCode == 401 || http.statusCode == 403 {
                    // The pair is dead. Say so once and stop: a device that keeps presenting a
                    // revoked refresh token is how a host's log fills with 401s from a window
                    // nobody is looking at.
                    markNeedsPairing()
                    throw Failure.refused(status: http.statusCode, detail: detail)
                }
                // 429/5xx/502 through a proxy: the host could not answer, which says nothing about
                // the pair. The token stays cached and the next caller retries.
                throw Failure.refused(status: http.statusCode, detail: detail)
            }
            guard let decoded = try? JSONDecoder().decode(TokenResponse.self, from: data),
                  !decoded.accessToken.isEmpty else {
                throw Failure.malformed("no access_token")
            }
            accessToken = decoded.accessToken
            // `expires_in` is the host's own statement (300 today). A response without it is
            // treated as already due for refresh, not as forever-valid: guessing longer is how a
            // client ends up holding a dead token.
            expiresAt = now().addingTimeInterval(decoded.expiresIn ?? 0)
            mintCount += 1
            return decoded.accessToken
        }
        throw Failure.unreachable(lastTransport ?? "the token request did not answer")
    }

    // MARK: Requests

    /// One authenticated request: attach the bearer, and on a 401/403 refresh **once** and retry the
    /// same request exactly once.
    ///
    /// The retry is bounded on purpose. A loop here would turn a revoked device into a request
    /// storm against a host that has already said no, and every route this is used for is
    /// idempotent enough that one retry is safe (a read, a submit that the daemon de-duplicates by
    /// turn id, a revoke that answers `false` when repeated).
    ///
    /// For an account session the "refresh" is the refusal: `refresh(force:)` throws `.needsSignIn`,
    /// the retry never happens, and `onSignOut` has already told the app. That is the same one-call
    /// budget a dead device pair gets — a revoked session cannot be used to hunt for a working one.
    public func send(_ request: URLRequest) async throws -> (data: Data, http: HTTPURLResponse) {
        let first = try await sendOnce(request)
        guard first.http.statusCode == 401 || first.http.statusCode == 403 else { return first }
        // The host refused a token it should have accepted. Ask for a new one; if that is refused
        // too, `refresh` has already marked the pairing dead and this throws `.needsPairing` — or,
        // for an account session, `.needsSignIn`.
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
    /// from "device revoked" and are worth showing verbatim. A framework extractor refusal is a bare
    /// sentence instead of that object, and reading it is what keeps a `422` from reaching the owner
    /// as a number with no reason.
    private static func detail(from data: Data) -> String? {
        if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let detail = object["detail"] as? String,
           !detail.isEmpty {
            return detail
        }
        guard let text = String(data: data, encoding: .utf8) else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.hasPrefix("<") else { return nil }
        return String(trimmed.prefix(200))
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
        "This Mac's saved pairing holds a one-use ticket, not a device credential. It cannot be refreshed — sign in again with your username and password."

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
/// One `HostCredential` per `(origin, credential identity)`, so the 300-second access token is
/// minted once and refreshed in place no matter how many clients ask. Without this, a window with
/// six HTTP clients would mint six tokens per expiry, and a refused refresh would be discovered six
/// times. An account session gets the same treatment: one instance per `(origin, session id)`, so a
/// revoke is discovered once and the sign-out callback fires once.
public actor HostCredentials {
    private var byHost: [String: HostCredential] = [:]
    /// Called when any credential held here is refused as an account session. Set by the app once,
    /// at launch; it is how a revoked session signs the app out without every call site having to
    /// inspect an error.
    private var onSignOut: (@Sendable (String) -> Void)?

    public init() {}

    /// Install the sign-out handler. Idempotent: the last one wins, and a credential created before
    /// it is installed is not retro-fitted (it is created by a call that already has the answer).
    ///
    /// The handler is `@MainActor` because every caller's next move is UI (put the sign-in screen
    /// up, clear a window's state); the hop is made here, once, rather than at every call site.
    public func setSignOutHandler(_ handler: @escaping @MainActor (String) -> Void) {
        onSignOut = { message in
            Task { @MainActor in handler(message) }
        }
    }

    /// The credential for this host and source, created on first ask.
    ///
    /// Keyed by origin **and** identity: re-pairing the same host makes a new device row (and a new
    /// session row), and the old row's refusal must not follow the new one around.
    public func credential(origin: URL,
                           source: HostCredential.Source,
                           session: URLSession = .shared) -> HostCredential {
        let key = "\(origin.absoluteString)#\(source.identity)"
        if let existing = byHost[key] { return existing }
        let made = HostCredential(origin: origin,
                                  source: source,
                                  session: session,
                                  onSignOut: { [weak self] message in
                                      guard let self else { return }
                                      Task { await self.fireSignOut(message) }
                                  })
        byHost[key] = made
        return made
    }

    /// The device form, for the call sites that build a pair directly.
    public func credential(origin: URL,
                           pair: HostCredential.Pair,
                           session: URLSession = .shared) -> HostCredential {
        credential(origin: origin, source: .device(pair), session: session)
    }

    private func fireSignOut(_ message: String) {
        onSignOut?(message)
    }

    /// Unpair (or sign out): the next ask for this host mints a credential from whatever the store
    /// now holds. Both keys are dropped because a re-pair and a sign-in reuse the same origin.
    public func forget(origin: URL, deviceID: String) {
        byHost.removeValue(forKey: "\(origin.absoluteString)#\(deviceID)")
    }

    /// Drop every credential for an origin, whatever its identity. Used by sign-out and unpair, which
    /// know the host but should not have to know which kind of credential it held.
    public func forget(origin: URL) {
        let prefix = "\(origin.absoluteString)#"
        byHost = byHost.filter { !$0.key.hasPrefix(prefix) }
    }

    /// Every host this process has a credential for, for the unpair path and the log.
    public func clear() {
        byHost.removeAll()
    }
}
