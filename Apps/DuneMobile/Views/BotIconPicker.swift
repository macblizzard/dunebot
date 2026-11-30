import Foundation
import SwiftUI
import DuneUI
import DuneKit

/// Every icon call presents the device's **access token** — 300 seconds, refreshed by the caller —
/// and never a `ws_ticket`: a ticket is single-use and 30 seconds long, so a second icon request
/// with one is a 401. The ticket minter below is kept for the one route that consumes tickets by
/// contract (`/v1/voice/*`), and for nothing else.
struct BotIconService {
    let baseURL: URL
    /// Mints (or refreshes) the access token for the next request. Named for what it returns: this
    /// used to be `freshTicket`, and that name is how a ticket ended up as a bearer.
    let freshBearer: () async throws -> String
    var session: URLSession = .shared

    /// `faces` carries the stored `#RRGGBB::shape_N`; `shape`/`color` are what a host that has not
    /// been upgraded answers, and `icons` is the pre-pair payload. All three are read so no bot
    /// loses its face to an older bridge.
    private struct Payload: Decodable {
        struct Face: Decodable {
            let avatar: String?
            let shape: String?
            let color: String?
        }
        let faces: [String: Face]?
        let icons: [String: String]?
    }
    private struct TokenRequest: Encodable {
        let device_id: String
        let refresh_token: String
    }
    /// `access_token` only. `ws_ticket` is deliberately not decoded here: this type's job is the
    /// API bearer, and a response that could also hand back a ticket is how the two got confused.
    private struct AccessTokenResponse: Decodable {
        let accessToken: String
        enum CodingKeys: String, CodingKey { case accessToken = "access_token" }
    }
    private struct TicketResponse: Decodable { let ws_ticket: String }
    private struct HTTPFailure: LocalizedError {
        let operation: String
        let status: Int
        var errorDescription: String? { "\(operation) failed (HTTP \(status))." }
    }

    /// `POST /v1/token` → the **access token** for an API request (`expires_in` is 300 s).
    ///
    /// An account session needs no exchange: its token is what those same routes take, so it is the
    /// bearer as-is. One entry point, because a call site should not have to know which kind of
    /// credential it holds.
    static func bearer(baseURL: URL, source: HostCredential.Source) async throws -> String {
        if let account = source.account { return account.token }
        guard let pair = source.pair else { throw HTTPFailure(operation: "Token request", status: 401) }
        let data = try await exchange(baseURL: baseURL, deviceID: pair.deviceID, refreshToken: pair.refreshToken,
                                      operation: "Token request")
        return try JSONDecoder().decode(AccessTokenResponse.self, from: data).accessToken
    }

    /// `POST /v1/token` → a one-use `ws_ticket`, for the voice routes only.
    static func mintTicket(baseURL: URL, source: HostCredential.Source) async throws -> String {
        if let account = source.account {
            return try await AccountSignInClient(origin: baseURL).mintTicket(account)
        }
        guard let pair = source.pair else { throw HTTPFailure(operation: "Ticket request", status: 401) }
        let data = try await exchange(baseURL: baseURL, deviceID: pair.deviceID, refreshToken: pair.refreshToken,
                                      operation: "Ticket request")
        return try JSONDecoder().decode(TicketResponse.self, from: data).ws_ticket
    }

    private static func exchange(baseURL: URL, deviceID: String, refreshToken: String,
                                 operation: String) async throws -> Data {
        var request = URLRequest(url: baseURL.appendingPathComponent("v1/token"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(TokenRequest(device_id: deviceID, refresh_token: refreshToken))
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        guard (200..<300).contains(http.statusCode) else {
            throw HTTPFailure(operation: operation, status: http.statusCode)
        }
        return data
    }
    private struct Change: Encodable {
        /// The stored `#RRGGBB::shape_N`. `nil` clears the face on the host.
        let avatar: String?
        enum CodingKeys: String, CodingKey { case avatar }
        func encode(to encoder: Encoder) throws {
            var c = encoder.container(keyedBy: CodingKeys.self)
            try c.encode(avatar, forKey: .avatar)
        }
    }
    private func request(_ url: URL, method: String, body: Data? = nil) async throws -> Data {
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue("Bearer \(try await freshBearer())", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = body
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
        guard (200..<300).contains(http.statusCode) else { throw HTTPFailure(operation: "Bot icon request", status: http.statusCode) }
        return data
    }
    func load() async throws -> [String: BotFaceChoice] {
        let data = try await request(baseURL.appendingPathComponent("v1/bot-icons"), method: "GET")
        let payload = try JSONDecoder().decode(Payload.self, from: data)
        var faces: [String: BotFaceChoice] = [:]
        // The pre-pair ids first: a host that only knows them still gets a face, and a pair written
        // later on the same row overwrites it.
        for (botID, icon) in payload.icons ?? [:] {
            if let choice = BotFaceChoice.migrated(legacyIcon: icon) { faces[botID] = choice }
        }
        for (botID, face) in payload.faces ?? [:] {
            // The stored string wins; a pair without one is a choice made before this build, and
            // it is migrated rather than dropped.
            if let avatar = face.avatar, let choice = BotFaceChoice(rawValue: avatar) {
                faces[botID] = choice
            } else if let choice = BotFaceChoice.migrated(legacyShape: face.shape, legacyColor: face.color) {
                faces[botID] = choice
            }
        }
        return faces
    }

    func save(botID: String, face: BotFaceChoice?) async throws {
        let url = baseURL.appendingPathComponent("v1/bot-icons").appendingPathComponent(try BotIconPath.component(for: botID))
        _ = try await request(url, method: "PUT", body: JSONEncoder().encode(Change(avatar: face?.raw)))
    }

    /// The bots' own generated avatars, from the same document `load()` reads.
    ///
    /// The definition is arbitrary JSON, so it is read with `JSONSerialization` and handed to the
    /// avatar model: its shape belongs to the avatar contract, not to a struct declared here.
    func loadAvatars() async throws -> [String: BotAvatarDocument] {
        let data = try await request(baseURL.appendingPathComponent("v1/bot-icons"), method: "GET")
        return Self.avatars(in: data)
    }

    static func avatars(in data: Data) -> [String: BotAvatarDocument] {
        guard let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let faces = root["faces"] as? [String: Any] else { return [:] }
        var documents: [String: BotAvatarDocument] = [:]
        for (botID, value) in faces {
            guard let face = value as? [String: Any],
                  let definition = face["definition"],
                  JSONSerialization.isValidJSONObject(definition),
                  let encoded = try? JSONSerialization.data(withJSONObject: definition,
                                                            options: [.sortedKeys, .withoutEscapingSlashes]),
                  let text = String(data: encoded, encoding: .utf8),
                  let document = BotAvatarDocument(json: text,
                                                   color: face["color"] as? String,
                                                   material: face["material"] as? String) else { continue }
            documents[botID] = document
        }
        return documents
    }

    /// Save or clear one bot's face, sending both halves in one request.
    func saveAvatar(botID: String, document: BotAvatarDocument?, face: BotFaceChoice?) async throws {
        let url = baseURL.appendingPathComponent("v1/bot-icons").appendingPathComponent(try BotIconPath.component(for: botID))
        let definition: Any
        if let document,
           let parsed = try? JSONSerialization.jsonObject(with: Data(document.definitionJSON().utf8)) {
            definition = parsed
        } else {
            definition = NSNull()
        }
        // `material` travels with the definition and is cleared with it: the host drops the
        // material when the definition is null, so a reset leaves nothing behind. `avatar` is the
        // other family: sent every time, a null clearing it, because a bot that kept both would
        // wear its definition and never the face just chosen.
        let body: [String: Any] = ["definition": definition,
                                   "color": document?.color ?? NSNull(),
                                   "material": document?.material.rawValue ?? NSNull(),
                                   "avatar": face?.raw ?? NSNull()]
        let data = try JSONSerialization.data(withJSONObject: body, options: [])
        _ = try await request(url, method: "PUT", body: data)
    }
}

// `BotIconPicker` used to live here: a shape-and-colour chooser offered beside the Avatar tab's
// own editor, so a bot had two doors to its face and they could disagree. The Avatar tab is the
// only one now. The `BotIconService` above is what both shells' writes go through, so the file
// (and its name) stay.
