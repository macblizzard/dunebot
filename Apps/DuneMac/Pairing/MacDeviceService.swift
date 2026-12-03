import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct MacPairedDevice: Decodable, Identifiable {
    let deviceID: String
    let name: String
    let platform: String
    let createdAt: Double?
    let lastSeenAt: Double?
    let revoked: Bool
    var id: String { deviceID }

    enum CodingKeys: String, CodingKey {
        case deviceID = "device_id", name, platform, revoked
        case createdAt = "created_at", lastSeenAt = "last_seen_at"
    }
}

/// Every management request authenticates with the device's **access token**, minted from the
/// refresh token and valid for 300 s (`HostCredential`).
///
/// It used to authenticate with a freshly minted `ws_ticket`: a 30-second, single-use value that the
/// host redeems for one socket upgrade. A ticket sent as a bearer works exactly once, so a screen
/// that read the list twice failed the second time — and a ticket-only pairing, which has no refresh
/// token at all, was told the thing this type now says itself.
struct MacDeviceService {
    let address: PairingAddress
    let session: URLSession

    init(address: PairingAddress, session: URLSession = .shared) {
        self.address = address
        self.session = session
    }

    enum Failure: LocalizedError {
        case devicePairingRequired, malformedResponse
        case rejected(Int, String?)

        var errorDescription: String? {
            switch self {
            case .devicePairingRequired: return "Device management needs a live sign-in. Sign in again with your username and password."
            case .malformedResponse: return "The host returned an unexpected response."
            case .rejected(let status, let detail):
                if status == 401 { return "Authentication failed. Sign in again with your username and password." }
                return "The host refused the request (\(status))" + (detail.map { ": \($0)" } ?? ".")
            }
        }
    }

    /// `GET /v1/devices` for a pairing, `GET /v1/account/sessions` for an account.
    ///
    /// Two routes, one list: a paired device's row lives in `devices`, and a session — password or
    /// paired — lives in `sessions` (`docs/ACCOUNTS.md` §2). A signed-in Mac has no `devices` row to
    /// read, so asking the wrong one would show an empty list and no way to revoke the session it is
    /// using.
    func devices() async throws -> [MacPairedDevice] {
        if address.isAccount {
            return try await accountDevices()
        }
        let data = try await request(components: ["v1", "devices"], method: "GET")
        guard let rows = try? JSONDecoder().decode([MacPairedDevice].self, from: data) else { throw Failure.malformedResponse }
        return rows
    }

    func revoke(_ id: String) async throws {
        if address.isAccount {
            _ = try await request(components: ["v1", "account", "sessions", id], method: "DELETE")
            return
        }
        _ = try await request(components: ["v1", "devices", id], method: "DELETE")
    }

    /// Forget a revoked row. The list a signed-in Mac draws is the **sessions** list, so its rows
    /// have no `devices` record behind them: asking the device route for one answered 404 and the
    /// row stayed. Each kind of row has its own second step, and both answer alike.
    func removeRevoked(_ id: String) async throws {
        if address.isAccount {
            _ = try await request(components: ["v1", "account", "sessions", id, "revoked"], method: "DELETE")
            return
        }
        _ = try await request(components: ["v1", "devices", id, "revoked"], method: "DELETE")
    }

    private func accountDevices() async throws -> [MacPairedDevice] {
        let data = try await request(components: ["v1", "account", "sessions"], method: "GET")
        guard let answer = try? JSONDecoder().decode(AccountSessionsAnswer.self, from: data) else {
            throw Failure.malformedResponse
        }
        return answer.sessions.map { row in
            MacPairedDevice(deviceID: row.sessionID,
                            name: row.name,
                            platform: row.paired ? "paired device" : "account sign-in",
                            createdAt: row.createdAt,
                            lastSeenAt: row.lastUsedAt,
                            revoked: row.revokedAt != nil || !row.live)
        }
    }

    /// The wire shape, read narrowly: the view needs the six fields it draws, and `current` is not
    /// one of them (the record's own `deviceID` is the session id, which is how it is marked).
    private struct AccountSessionsAnswer: Decodable {
        let sessions: [Row]

        struct Row: Decodable {
            let sessionID: String
            let user: String?
            let label: String?
            let paired: Bool
            let createdAt: Double?
            let lastUsedAt: Double?
            let revokedAt: Double?
            let live: Bool

            var name: String {
                let label = self.label?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if !label.isEmpty { return label }
                return user?.trimmingCharacters(in: .whitespacesAndNewlines) ?? sessionID
            }

            enum CodingKeys: String, CodingKey {
                case sessionID = "session_id"
                case user, label, paired, live
                case createdAt = "created_at"
                case lastUsedAt = "last_used_at"
                case revokedAt = "revoked_at"
            }
        }
    }

    private func request(components: [String], method: String) async throws -> Data {
        guard !address.isTicketOnly else { throw Failure.devicePairingRequired }
        let origin = try address.apiOrigin()
        // One access token for the whole call, minted from the durable pair and refreshed by the
        // credential when it is close to its 300-second end. A `ws_ticket` would be good for exactly
        // this one request and dead for the next one.
        let credential = try address.credential(session: session)
        let bearer = try await credential.bearer()
        let url = components.reduce(origin) { $0.appendingPathComponent($1) }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        return try await send(request)
    }

    private func send(_ request: URLRequest) async throws -> Data {
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.malformedResponse }
        guard (200..<300).contains(http.statusCode) else {
            let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            throw Failure.rejected(http.statusCode, object?["detail"] as? String)
        }
        return data
    }
}
