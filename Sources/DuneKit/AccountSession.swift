import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// An account session: the credential a username + password sign-in answers, and the routes that
/// mint and end one.
///
/// ## The contract (`duned/src/accounts.rs`)
///
/// ```text
/// POST /v1/account/login   {username, password, label}
///   → {token, session_id, expires_at, idle_expires_at, absolute_ttl, idle_ttl, user, protocol_version}
/// POST /v1/account/logout  bearer session          → {revoked, session_id}
/// GET  /v1/account/session bearer session          → this session, and when it dies
/// GET  /v1/account/sessions bearer session         → every session on the host
/// DELETE /v1/account/sessions/{id} bearer session  → revoked, sockets_closed
/// ```
///
/// `token` is a **bearer**, not a refreshable pair: `require_device` checks it with
/// `accounts::authenticate` on every authenticated route, exactly where it checks a device's access
/// token. It lives **30 days absolute** and **7 days idle**, and every authenticated request moves
/// the idle clock forward. There is nothing to refresh — which is why `HostCredential` presents it
/// as-is and answers a 401 with "sign in again" instead of a refresh attempt.
///
/// ## What is deliberately not here
///
/// * The password. `login` takes it as an argument and this file never stores it, never logs it and
///   never formats it into a sentence: the only place it exists is the request body, which is built
///   in `body(username:password:label:)` and dropped when the call returns.
/// * A second credential system. The session is a `HostCredential.Source.account`, so every route
///   the device credential opens is opened the same way (`HostCredential.bearer()`), and the stored
///   record is the same one a pairing writes (`PairingAddress` on the Mac, `PairedHost` + Keychain
///   on the phone).
public struct AccountSession: Sendable, Equatable, Codable {

    /// The bearer the host handed out once. Never logged.
    public let token: String
    /// The session row's public id — what the device list shows and revokes.
    public let sessionID: String
    /// The account name, as the host spells it.
    public let username: String?
    /// What this session is called in the host's device list.
    public let label: String?
    /// 30 days from sign-in. The host never extends it; past this the session is gone.
    public let expiresAt: Date
    /// The host's *current* idle deadline. Kept for display only: the host moves it forward on every
    /// request, so a client that enforced it would sign itself out while still in use.
    public let idleExpiresAt: Date
    public let protocolVersion: Int

    public init(token: String,
                sessionID: String,
                username: String?,
                label: String?,
                expiresAt: Date,
                idleExpiresAt: Date,
                protocolVersion: Int) {
        self.token = token
        self.sessionID = sessionID
        self.username = username
        self.label = label
        self.expiresAt = expiresAt
        self.idleExpiresAt = idleExpiresAt
        self.protocolVersion = protocolVersion
    }

    enum CodingKeys: String, CodingKey {
        case token
        case sessionID = "session_id"
        case username = "user"
        case label
        case expiresAt = "expires_at"
        case idleExpiresAt = "idle_expires_at"
        case protocolVersion = "protocol_version"
    }

    /// The host's timestamps are epoch **seconds**, not ISO strings, so they are read as numbers and
    /// turned into dates here rather than by a decoder configuration. `PairingAddress` is decoded by
    /// a plain `JSONDecoder`, and it holds one of these.
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        token = try container.decode(String.self, forKey: .token)
        sessionID = try container.decode(String.self, forKey: .sessionID)
        username = try container.decodeIfPresent(String.self, forKey: .username)
        label = try container.decodeIfPresent(String.self, forKey: .label)
        let absolute = try container.decode(Double.self, forKey: .expiresAt)
        expiresAt = Date(timeIntervalSince1970: absolute)
        idleExpiresAt = Date(timeIntervalSince1970:
                                try container.decodeIfPresent(Double.self, forKey: .idleExpiresAt) ?? absolute)
        protocolVersion = try container.decodeIfPresent(Int.self, forKey: .protocolVersion) ?? 1
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(token, forKey: .token)
        try container.encode(sessionID, forKey: .sessionID)
        try container.encodeIfPresent(username, forKey: .username)
        try container.encodeIfPresent(label, forKey: .label)
        try container.encode(expiresAt.timeIntervalSince1970, forKey: .expiresAt)
        try container.encode(idleExpiresAt.timeIntervalSince1970, forKey: .idleExpiresAt)
        try container.encode(protocolVersion, forKey: .protocolVersion)
    }

    /// Past the absolute deadline? Checked locally so an expired session asks for a password without
    /// a round trip; the idle deadline is the host's to enforce, not this side's.
    public func isPastAbsoluteExpiry(now: Date = Date()) -> Bool {
        now >= expiresAt
    }

    /// One line for the device row: `mo · 12 Aug 2026`.
    public var summary: String {
        let who = username?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "account"
        return "\(who) · \(Self.formatter.string(from: expiresAt))"
    }

    private static let formatter: DateFormatter = {
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .none
        return formatter
    }()
}

/// A row from `GET /v1/account/sessions` — a password sign-in **or** a paired device, because the
/// host writes one row per device either way.
public struct AccountSessionRow: Sendable, Equatable, Codable, Identifiable {
    public let sessionID: String
    public let user: String?
    public let label: String?
    public let paired: Bool
    public let createdAt: Date?
    public let lastUsedAt: Date?
    public let expiresAt: Date?
    public let revokedAt: Date?
    public let live: Bool
    public let current: Bool

    public var id: String { sessionID }

    public init(sessionID: String,
                user: String?,
                label: String?,
                paired: Bool,
                createdAt: Date?,
                lastUsedAt: Date?,
                expiresAt: Date?,
                revokedAt: Date?,
                live: Bool,
                current: Bool) {
        self.sessionID = sessionID
        self.user = user
        self.label = label
        self.paired = paired
        self.createdAt = createdAt
        self.lastUsedAt = lastUsedAt
        self.expiresAt = expiresAt
        self.revokedAt = revokedAt
        self.live = live
        self.current = current
    }

    /// What the row is called: the host's label, else the account name, else the id.
    public var name: String {
        let label = self.label?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !label.isEmpty { return label }
        return user?.trimmingCharacters(in: .whitespacesAndNewlines) ?? sessionID
    }

    enum CodingKeys: String, CodingKey {
        case sessionID = "session_id"
        case user, label, paired, live, current
        case createdAt = "created_at"
        case lastUsedAt = "last_used_at"
        case expiresAt = "expires_at"
        case revokedAt = "revoked_at"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        sessionID = try container.decode(String.self, forKey: .sessionID)
        user = try container.decodeIfPresent(String.self, forKey: .user)
        label = try container.decodeIfPresent(String.self, forKey: .label)
        paired = try container.decodeIfPresent(Bool.self, forKey: .paired) ?? false
        createdAt = try Self.date(container.decodeIfPresent(Double.self, forKey: .createdAt))
        lastUsedAt = try Self.date(container.decodeIfPresent(Double.self, forKey: .lastUsedAt))
        expiresAt = try Self.date(container.decodeIfPresent(Double.self, forKey: .expiresAt))
        revokedAt = try Self.date(container.decodeIfPresent(Double.self, forKey: .revokedAt))
        live = try container.decodeIfPresent(Bool.self, forKey: .live) ?? false
        current = try container.decodeIfPresent(Bool.self, forKey: .current) ?? false
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(sessionID, forKey: .sessionID)
        try container.encodeIfPresent(user, forKey: .user)
        try container.encodeIfPresent(label, forKey: .label)
        try container.encode(paired, forKey: .paired)
        try container.encodeIfPresent(createdAt?.timeIntervalSince1970, forKey: .createdAt)
        try container.encodeIfPresent(lastUsedAt?.timeIntervalSince1970, forKey: .lastUsedAt)
        try container.encodeIfPresent(expiresAt?.timeIntervalSince1970, forKey: .expiresAt)
        try container.encodeIfPresent(revokedAt?.timeIntervalSince1970, forKey: .revokedAt)
        try container.encode(live, forKey: .live)
        try container.encode(current, forKey: .current)
    }

    private static func date(_ epoch: Double?) -> Date? {
        epoch.map(Date.init(timeIntervalSince1970:))
    }
}

/// The two routes an account needs that are not the sign-in itself: mint a socket ticket, and end
/// (or list, or revoke) a session.
///
/// Everything else — the roster, a turn, the transcript, the settings — is an ordinary `/v1` route
/// and goes through `HostCredential` with an `.account` source. This type exists only because those
/// three calls carry credentials of their own.
public struct AccountSignInClient: Sendable {

    public let origin: URL
    public let session: URLSession
    /// What a session is called in the host's device list when `login` is not handed a label of its
    /// own. `nil` lets the host name it. A Mac sets it to the machine's name, because its
    /// local-computer channel reuses the session and that row is the one to revoke.
    public let defaultLabel: String?

    public init(origin: URL, session: URLSession = .shared, defaultLabel: String? = nil) {
        self.origin = origin
        self.session = session
        self.defaultLabel = defaultLabel
    }

    /// The same client, with the label every session it mints carries.
    public func labelled(label: String?) -> AccountSignInClient {
        AccountSignInClient(origin: origin, session: session, defaultLabel: label)
    }

    // MARK: Failures

    public enum Failure: LocalizedError, Equatable {
        /// The host refused with its own sentence (`detail`), which is shown **verbatim**: it says
        /// whether the password was wrong, the window is throttled, or the account is disabled.
        case refused(status: Int, detail: String?)
        /// The host could not be reached at all.
        case unreachable(String)
        /// A 2xx whose body was not the shape above.
        case malformed(String)

        public var errorDescription: String? {
            switch self {
            case .refused(let status, let detail):
                // The host's own words first. `accounts.rs` answers one sentence for a bad password
                // ("incorrect username or password") and one for a throttle ("too many attempts…"),
                // and neither is improved by rewording it here.
                if let detail, !detail.isEmpty { return detail }
                if status == 401 { return "The host did not accept that username and password." }
                if status == 429 { return "Too many attempts. Wait a moment and try again." }
                return "The host refused the sign-in (\(status))."
            case .unreachable(let why):
                return "Could not reach the host (\(why))."
            case .malformed(let why):
                return "The host's answer was not readable: \(why)."
            }
        }

        /// The one failure a person fixes by typing the password again.
        public var asksForPassword: Bool {
            switch self {
            case .refused(status: 401, detail: _): return true
            case .refused(status: 429, detail: _): return true
            default: return false
            }
        }
    }

    // MARK: Sign in

    /// `POST /v1/account/login`. Answers the session, or throws the host's own refusal sentence.
    ///
    /// The password is an argument and a request body and nothing else: it is not stored on this
    /// type, not put in a log line, and not part of any error. `Failure.refused` carries the host's
    /// `detail` only.
    public func login(username rawUsername: String,
                      password: String,
                      label: String? = nil,
                      timeout: TimeInterval = 20) async throws -> AccountSession {
        let username = rawUsername.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !username.isEmpty, !password.isEmpty else {
            throw Failure.refused(status: 400, detail: "Enter your username and password.")
        }
        var request = URLRequest(url: origin.appendingPathComponent("v1/account/login"))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.httpBody = try JSONEncoder().encode(LoginBody(username: username,
                                                              password: password,
                                                              label: label ?? defaultLabel))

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
            throw Failure.refused(status: http.statusCode, detail: Self.detail(from: data))
        }
        guard let decoded = try? JSONDecoder().decode(AccountSession.self, from: data),
              !decoded.token.isEmpty, !decoded.sessionID.isEmpty else {
            throw Failure.malformed("no token/session_id")
        }
        return decoded
    }

    // MARK: Sign out

    /// `POST /v1/account/logout` — **best effort**, and deliberately not throwing.
    ///
    /// Signing out must work on a host that is asleep, a session that has already expired, and a
    /// phone with no network. The credential is forgotten either way; this only asks the host to
    /// revoke the row so the device list says what happened.
    @discardableResult
    public func logout(_ account: AccountSession, timeout: TimeInterval = 8) async -> Bool {
        var request = URLRequest(url: origin.appendingPathComponent("v1/account/logout"))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("Bearer \(account.token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        // `try?` and no throw: a host that is asleep, a session already expired, or no network must
        // never stop the local sign-out.
        guard let answer = try? await session.data(for: request),
              let http = answer.1 as? HTTPURLResponse else { return false }
        return (200..<300).contains(http.statusCode)
    }

    // MARK: The device list

    /// `GET /v1/account/sessions` — every session on the host, this one marked `current`.
    public func sessions(_ account: AccountSession, timeout: TimeInterval = 15) async throws -> [AccountSessionRow] {
        let data = try await get("v1/account/sessions", account: account, timeout: timeout)
        struct Answer: Decodable { let sessions: [AccountSessionRow] }
        guard let answer = try? JSONDecoder().decode(Answer.self, from: data) else {
            throw Failure.malformed("no sessions")
        }
        return answer.sessions
    }

    /// `DELETE /v1/account/sessions/{id}` — revoke one device, paired or password.
    public func revoke(sessionID: String, account: AccountSession, timeout: TimeInterval = 15) async throws {
        var request = URLRequest(url: origin
            .appendingPathComponent("v1/account/sessions")
            .appendingPathComponent(sessionID))
        request.httpMethod = "DELETE"
        request.timeoutInterval = timeout
        request.setValue("Bearer \(account.token)", forHTTPHeaderField: "Authorization")
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw Failure.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else { throw Failure.malformed("not HTTP") }
        guard (200..<300).contains(http.statusCode) else {
            throw Failure.refused(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    /// `DELETE /v1/account/sessions/{id}/revoked` — forget a session that is already revoked.
    ///
    /// The device list is the sessions list, so this is the phone's Remove: without it a revoked
    /// sign-in stayed in the list for ever and the button could only ever answer "there is nothing
    /// to remove". The host refuses a live session and an unknown id, and its sentence is what the
    /// screen prints.
    public func purge(sessionID: String, account: AccountSession, timeout: TimeInterval = 15) async throws {
        var request = URLRequest(url: origin
            .appendingPathComponent("v1/account/sessions")
            .appendingPathComponent(sessionID)
            .appendingPathComponent("revoked"))
        request.httpMethod = "DELETE"
        request.timeoutInterval = timeout
        request.setValue("Bearer \(account.token)", forHTTPHeaderField: "Authorization")
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw Failure.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else { throw Failure.malformed("not HTTP") }
        guard (200..<300).contains(http.statusCode) else {
            throw Failure.refused(status: http.statusCode, detail: Self.detail(from: data))
        }
    }

    private func get(_ path: String, account: AccountSession, timeout: TimeInterval) async throws -> Data {
        var request = URLRequest(url: origin.appendingPathComponent(path))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("Bearer \(account.token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw Failure.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else { throw Failure.malformed("not HTTP") }
        guard (200..<300).contains(http.statusCode) else {
            throw Failure.refused(status: http.statusCode, detail: Self.detail(from: data))
        }
        return data
    }

    // MARK: The socket ticket

    /// A `ws_ticket` for one socket upgrade, minted with the **session bearer**.
    ///
    /// `POST /v1/token` is the only minter, and it takes the same bearer `require_device` takes, so
    /// an account session buys a ticket exactly as a paired device buys one — no second way in. The
    /// ticket is still 30 seconds and single-use; the session is what is durable.
    public func mintTicket(_ account: AccountSession, timeout: TimeInterval = 15) async throws -> String {
        var request = URLRequest(url: origin.appendingPathComponent("v1/token"))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(account.token)", forHTTPHeaderField: "Authorization")
        // A body of `{}`: the daemon reads the bearer when it is present and ignores the body, so an
        // absent device pair is not an error on this path.
        request.httpBody = Data("{}".utf8)

        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw Failure.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else { throw Failure.malformed("not HTTP") }
        guard (200..<300).contains(http.statusCode) else {
            throw Failure.refused(status: http.statusCode, detail: Self.detail(from: data))
        }
        struct Answer: Decodable {
            let ticket: String
            enum CodingKeys: String, CodingKey { case ticket = "ws_ticket" }
        }
        guard let answer = try? JSONDecoder().decode(Answer.self, from: data), !answer.ticket.isEmpty else {
            throw Failure.malformed("no ws_ticket")
        }
        return answer.ticket
    }

    // MARK: Bodies

    /// The one place a password becomes bytes. It is encoded here and dropped with the request; no
    /// type in this file keeps it, and no description method prints it.
    private struct LoginBody: Encodable {
        let username: String
        let password: String
        let label: String?
    }

    /// `{"detail": "…"}` is the host's error shape for every `/v1` route — but not quite every
    /// refusal: axum's own extractor failures (the `422` that made a bearer-only `/v1/token` call
    /// look like a bad sign-in) answer a bare sentence, not a JSON object. Reading that sentence too
    /// is what turns *the host refused the sign-in (422)* into the reason it refused.
    static func detail(from data: Data) -> String? {
        if let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           let detail = object["detail"] as? String,
           !detail.isEmpty {
            return detail
        }
        guard let text = String(data: data, encoding: .utf8) else { return nil }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        // A proxy's HTML error page says nothing a person can act on.
        guard !trimmed.isEmpty, !trimmed.hasPrefix("<") else { return nil }
        return String(trimmed.prefix(200))
    }
}
