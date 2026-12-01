import Foundation

/// A refusal from the host's own category routes (`duned/src/categories.rs`).
///
/// The route answers `{"detail": "…", "code": "…"}` where `detail` is one sentence a sheet can show
/// as-is. Two of those answers are not refusals at all but *routing information*:
///
/// * `501` with `code: "engine_only"` — this host has an engine, and the categories are the
///   engine's (`bots.categories`). The app must fall back, and write nothing here.
/// * `404` — a host older than the route. Same meaning for the caller: ask the engine.
///
/// That distinction lives here, in `meansEngineOwns`, and is consulted in exactly one place
/// (`BotCategoryRoutes`, `Sources/DuneAppKit/BotCategoryRoutes.swift`).
public enum HostCategoryError: Error, Equatable, LocalizedError {
    case notHTTP
    case engineOnly(String)
    case rejected(status: Int, detail: String?)
    case malformedResponse

    /// True when the host is telling us the engine owns categories — not that it failed.
    public var meansEngineOwns: Bool {
        switch self {
        case .engineOnly: return true
        case .rejected(let status, _): return status == 404 || status == 501
        case .notHTTP, .malformedResponse: return false
        }
    }

    public var errorDescription: String? {
        switch self {
        case .notHTTP:
            return "the host's answer about categories was not HTTP"
        case .engineOnly(let sentence):
            return sentence
        case .rejected(let status, let detail):
            if let detail, !detail.isEmpty { return detail }
            return "the host refused the category change (\(status))"
        case .malformedResponse:
            return "the host's answer about categories was not readable"
        }
    }
}

/// The host's own categories, over the device's access token.
///
/// `duned` keeps them in one file (`$DUNE_HOME/categories.json`) and answers:
///
/// * `GET    /v1/categories`            → `{"categories":[{"name","order"}], "order":[name…]}`
/// * `POST   /v1/categories`            `{"name": "work"}`
/// * `PATCH  /v1/categories`            `{"order": [names…]}` — the whole arrangement
/// * `PATCH  /v1/categories`            `{"name": "work", "rename": "Werk"}`
/// * `DELETE /v1/categories/{name}`     → its bots become Uncategorized, never deleted
/// * `PATCH  /v1/bots/{bot}`            `{"category": "work"}` / `null` (the bot's own field)
///
/// Every write answers with the whole document, so one call redraws the list. A bot's assignment
/// is read from the bot itself (`GET /v1/bots` carries `category`), which is why `assign` has no
/// document to return: the caller re-reads the roster it already owns.
///
/// The credential is resolved per request, like every other HTTP client here: the paired host can
/// change and the access token is short-lived.
public struct HostCategoriesClient: Sendable {
    public typealias Endpoint = @Sendable () async throws -> (baseURL: URL, bearer: String)

    private let endpoint: Endpoint
    private let session: URLSession

    public init(endpoint: @escaping Endpoint, session: URLSession = .shared) {
        self.endpoint = endpoint
        self.session = session
    }

    // MARK: The reads and writes

    /// `GET /v1/categories`.
    public func categories() async throws -> BotCategoryState {
        try Self.decode(try await request("GET", "v1/categories"))
    }

    /// `POST /v1/categories` — a new group. A duplicate name, an empty one or one that is too long is
    /// the host's refusal, carrying the sentence to show.
    public func create(name: String) async throws -> BotCategoryState {
        try Self.decode(try await request("POST", "v1/categories", body: ["name": name]))
    }

    /// `PATCH /v1/categories` with the whole arrangement.
    public func reorder(names: [String]) async throws -> BotCategoryState {
        try Self.decode(try await request("PATCH", "v1/categories", body: ["order": names]))
    }

    /// `PATCH /v1/categories` with `{"name": …, "rename": …}`.
    public func rename(from: String, to: String) async throws -> BotCategoryState {
        try Self.decode(try await request("PATCH", "v1/categories",
                                           body: ["name": from, "rename": to]))
    }

    /// `DELETE /v1/categories/{name}` — the bots in it become Uncategorized; none is deleted.
    public func delete(name: String) async throws -> BotCategoryState {
        let path = "v1/categories/" + (try Self.pathComponent(name))
        return try Self.decode(try await request("DELETE", path))
    }

    /// `PATCH /v1/bots/{bot}` — a bot's category, or `null` to take it out of its group.
    ///
    /// No document comes back: the bot's group is a field of the bot, and the roster read that
    /// follows (`GET /v1/bots`) is where both apps get it.
    public func assign(bot: String, category: String?) async throws {
        let path = "v1/bots/" + (try Self.pathComponent(bot))
        let body: [String: Any] = ["category": category ?? NSNull()]
        _ = try await request("PATCH", path, body: body)
    }

    // MARK: The wire

    private func request(_ method: String, _ path: String,
                         body: [String: Any]? = nil) async throws -> Data {
        let prepared = try await endpoint()
        // `appendingPathComponent` percent-encodes its argument, so a name with a space or a slash
        // is one path segment — never a second segment the router would read as a different route.
        var url = prepared.baseURL
        for segment in path.split(separator: "/") {
            url = url.appendingPathComponent(String(segment))
        }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(prepared.bearer)", forHTTPHeaderField: "Authorization")
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw HostCategoryError.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            let code = Self.code(from: data)
            let detail = Self.detail(from: data)
            if code == "engine_only" {
                throw HostCategoryError.engineOnly(
                    detail ?? "Categories on this host belong to its engine.")
            }
            throw HostCategoryError.rejected(status: http.statusCode, detail: detail)
        }
        return data
    }

    /// One document, in the shape the host and the engine both answer with.
    static func decode(_ data: Data) throws -> BotCategoryState {
        do {
            return try BotCategoryState.decode(data)
        } catch {
            throw HostCategoryError.malformedResponse
        }
    }

    static func detail(from data: Data) -> String? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        return (object["detail"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func code(from data: Data) -> String? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        return object["code"] as? String
    }

    /// One path segment, whatever the owner typed into the name field.
    static func pathComponent(_ value: String) throws -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-._~"))
        guard let encoded = value.addingPercentEncoding(withAllowedCharacters: allowed),
              !encoded.isEmpty
        else { throw HostCategoryError.malformedResponse }
        return encoded
    }
}
