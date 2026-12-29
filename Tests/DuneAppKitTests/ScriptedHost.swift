#if canImport(Combine)
import Foundation
import DuneKit

/// A host that answers from a script instead of the network, so `AppModel` can be driven over its
/// one HTTP transport.
///
/// It conforms to the same `HostClientProtocol` the real `HostHTTPClient` does and overrides only
/// the routes the tests script; every other route takes the protocol's defaulting extension, which
/// refuses with `BotAdminUnavailable` exactly as a host without that route does.
final class ScriptedHost: HostClientProtocol, @unchecked Sendable {

    let session: SessionID
    /// Unique hostname for the in-process HTTP transport below. Tests run in parallel, so each
    /// scripted host routes only its own requests.
    let transportID = UUID().uuidString.lowercased()

    init(session: SessionID) {
        self.session = session
    }

    // MARK: Bots

    var bots: [Bot] = [Bot(id: "assistant")]
    /// Every persona write that crossed the client boundary, so a test can prove what was sent.
    private(set) var descriptions: [(String, String)] = []

    func createBot(name: String, persona: String?, driver: String?,
                   model: String?) async throws -> String {
        bots.append(Bot(id: name, name: name, model: model, persona: persona))
        return name
    }

    /// A harness bot's description is its binding's persona, which is what
    /// `AppModel.configureDescription` writes.
    func editBot(_ profile: String, persona: String?, model: String?,
                 driver: String?) async throws {
        if let persona { descriptions.append((profile, persona)) }
        guard let index = bots.firstIndex(where: { $0.id == profile }) else { return }
        if let model { bots[index] = bots[index].withModel(model) }
        if let persona { bots[index] = bots[index].withDescription(persona) }
    }

    func deleteBot(_ profile: String) async throws {
        bots.removeAll { $0.id == profile }
    }

    func prewarm(profile: String) async throws {}

    func disabledBots() async throws -> Set<String> { [] }

    // MARK: Previews

    /// What the bridge's `POST /v1/bots/previews` answers. A test that wants a reply to arrive
    /// on a bot nobody is looking at rewrites this and calls `loadBotPreviews()`.
    var previewFeed = BotPreviewFeed()

    /// Queue endpoint script (I01): errors and a call log so tests can prove delete/promote
    /// operations are addressed to the captured row and never accidentally become a send.
    var queueDeleteError: Error?
    var queuePromoteError: Error?
    private(set) var queueDeletes: [(bot: String, row: Int64)] = []
    private(set) var queuePromotes: [(bot: String, row: Int64)] = []

    func deleteQueuedMessage(bot: String, row: Int64) async throws {
        queueDeletes.append((bot, row))
        if let queueDeleteError { throw queueDeleteError }
    }

    func sendQueuedMessageNow(bot: String, row: Int64) async throws {
        queuePromotes.append((bot, row))
        if let queuePromoteError { throw queuePromoteError }
    }

    func previews() async throws -> [String: BotConversationPreview] { previewFeed.previews }

    func previews(since marks: [String: Double]) async throws -> BotPreviewFeed { previewFeed }

    // MARK: Rooms

    /// The room list this host answers with, and each room's log after the highest `seq` asked for.
    var roomList: [RoomSummary] = []
    var roomLogs: [String: [RoomMessage]] = [:]
    /// Optional pacing gate for unread race tests.
    var roomPageWaiter: (() async -> Void)?
    /// Counts of paged log reads, to prove a 450-row delta drains in bounded pages.
    private(set) var roomPageReads = 0

    func rooms() async throws -> [RoomSummary] { roomList }

    func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        let room = RoomSummary(
            id: UUID().uuidString,
            name: name,
            members: members.map {
                RoomMemberSummary(profile: $0, handle: $0, displayName: $0)
            })
        roomList.append(room)
        return room
    }

    func roomPage(_ roomID: String, since: Int?) async throws -> RoomPage {
        try await roomPage(roomID, since: since, before: nil, limit: 200)
    }

    func roomPage(_ roomID: String, since: Int?, before: Int?, limit: Int) async throws -> RoomPage {
        roomPageReads += 1
        if let roomPageWaiter { await roomPageWaiter() }
        let all = (roomLogs[roomID] ?? []).sorted { $0.seq < $1.seq }
        let latest = all.map(\.seq).max() ?? 0
        let pageLimit = max(1, min(limit, 200))
        if let before {
            let older = all.filter { $0.seq < before }
            return RoomPage(messages: Array(older.suffix(pageLimit)), latestSeq: latest)
        }
        if let since {
            let newer = all.filter { $0.seq > since }
            return RoomPage(messages: Array(newer.prefix(pageLimit)), latestSeq: latest)
        }
        return RoomPage(messages: Array(all.suffix(pageLimit)), latestSeq: latest)
    }

    var roomSends: [(room: String, text: String, eventID: String)] = []
    var sendError: Error?

    func sendRoomMessage(_ roomID: String, text: String) async throws {
        try await sendRoomMessage(roomID, text: text, eventID: "")
    }

    func sendRoomMessage(_ roomID: String, text: String, eventID: String) async throws {
        if let sendError { throw sendError }
        roomSends.append((roomID, text, eventID))
    }

    func sendRoomMessage(_ roomID: String, text: String,
                         attachments: [RoomAttachment]) async throws {}

    func disbandRoom(_ roomID: String) async throws {
        roomList.removeAll { $0.id == roomID }
    }

    func renameRoom(_ roomID: String, name: String) async throws {
        guard let index = roomList.firstIndex(where: { $0.id == roomID }) else { return }
        let room = roomList[index]
        roomList[index] = RoomSummary(id: room.id, name: name, members: room.members,
                                      updatedAt: room.updatedAt, latestSeq: room.latestSeq,
                                      lastSpeaker: room.lastSpeaker,
                                      lastFromOwner: room.lastFromOwner,
                                      lastText: room.lastText, lastAt: room.lastAt)
    }

    // MARK: Categories

    /// The host's category document, exactly as the bridge would hold it: groups plus assignments.
    /// A test rewrites it to model what the *other* device did while this one was open.
    var categoryState = BotCategoryState.empty
    /// Every read that reached the host, so a test can prove a connect (or a write) refreshed.
    private(set) var categoryReads = 0
    /// Every write that reached the host, in order: `create:Work`, `assign:cody:work`.
    private(set) var categoryWrites: [String] = []
    /// Set to make every category call fail, the way a host that is not there does.
    var categoryError: Error?
    /// How long a read takes before its answer arrives. The document is captured first, so a slow
    /// read answers with what the host held when it was asked — which is what a late answer is.
    var categoryReadDelay: Duration?

    func botCategories() async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryReads += 1
        let answer = categoryState
        if let categoryReadDelay { try? await Task.sleep(for: categoryReadDelay) }
        return answer
    }

    func createBotCategory(name: String) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("create:\(name)")
        let category = BotCategory(id: "cat-\(categoryState.categories.count + 1)", name: name)
        categoryState = BotCategoryState(categories: categoryState.categories + [category],
                                         assignments: categoryState.assignments,
                                         order: categoryState.order)
        return categoryState
    }

    func renameBotCategory(id: String, name: String) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("rename:\(id):\(name)")
        categoryState = BotCategoryState(
            categories: categoryState.categories.map { $0.id == id ? BotCategory(id: id, name: name) : $0 },
            assignments: categoryState.assignments,
            order: categoryState.order)
        return categoryState
    }

    func deleteBotCategory(id: String) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("delete:\(id)")
        categoryState = BotCategoryState(
            categories: categoryState.categories.filter { $0.id != id },
            assignments: categoryState.assignments.filter { $0.value != id },
            order: categoryState.order.filter { $0 != id })
        return categoryState
    }

    func reorderBotCategories(ids: [String]) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("order:" + ids.joined(separator: ","))
        // The host answers with the document already arranged, the way the bridge does.
        let byID = Dictionary(uniqueKeysWithValues: categoryState.categories.map { ($0.id, $0) })
        categoryState = BotCategoryState(
            categories: ids.compactMap { byID[$0] },
            assignments: categoryState.assignments,
            order: ids)
        return categoryState
    }

    func setBotCategory(profile: String, categoryID: String?) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("assign:\(profile):\(categoryID ?? "-")")
        var assignments = categoryState.assignments
        assignments[profile] = categoryID
        categoryState = BotCategoryState(categories: categoryState.categories,
                                         assignments: assignments,
                                         order: categoryState.order)
        // On the host a bot's category is a field of the bot, read back through GET /v1/bots.
        if let index = bots.firstIndex(where: { $0.id == profile }) {
            bots[index] = bots[index].withCategory(categoryID)
        }
        return categoryState
    }

    // MARK: Discovery

    func modelCatalogue(bot: String) async throws -> ModelCatalog {
        ModelCatalog(current: nil, options: [])
    }

    func botBinding(bot: String) async throws -> HostBotBinding {
        HostBotBinding(model: nil, harness: nil)
    }

    func botUsage(bot: String) async throws -> BotUsage { throw BotAdminUnavailable() }
}

// MARK: - Host HTTP transport for AppModel.start()

extension ScriptedHost {
    private var transportHost: String { "scripted-\(transportID).invalid" }
    private var transportOrigin: URL { URL(string: "https://\(transportHost)")! }

    /// The daemon's `/v1/health` and `/v1/bots` routes, answered in process from this host's
    /// scripted state for the model's `BotEventsClient`.
    func makeBotEvents() -> BotEventsClient {
        ScriptedHostTransportRegistry.shared.register(self, id: transportID)
        let session = makeTransportSession()
        let origin = transportOrigin
        let credential = HostCredential.seeded(origin: origin,
                                               accessToken: "scripted-only",
                                               expiresIn: 3_600,
                                               session: session)
        return BotEventsClient(endpoint: {
            HostEndpoint(baseURL: origin, credential: credential)
        }, origin: { origin }, session: session)
    }

    /// The host's `/v1/categories` and `PATCH /v1/bots/{bot}` routes, answered in process from
    /// the same scripted document and write log.
    func makeHostCategories() -> HostCategoriesClient {
        ScriptedHostTransportRegistry.shared.register(self, id: transportID)
        let session = makeTransportSession()
        let origin = transportOrigin
        return HostCategoriesClient(endpoint: {
            (baseURL: origin, bearer: "scripted-only")
        }, session: session)
    }

    private func makeTransportSession() -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ScriptedHostURLProtocol.self]
        return URLSession(configuration: configuration)
    }

    /// One request from the in-process transport, in the host's own JSON shapes.
    func handleTransport(method: String, path: [String],
                         body: [String: Any]) async throws -> (Int, [String: Any]) {
        switch (method, path) {
        case ("GET", ["v1", "health"]):
            return (200, ["status": "ok"])
        case ("GET", ["v1", "bots"]):
            let rows: [[String: Any]] = bots.map { bot in
                var row: [String: Any] = [
                    "bot": bot.id,
                    "name": bot.displayName,
                    "harness": "scripted",
                    "bound": true,
                    "live": true,
                    "answering": false,
                    "unread": 0,
                ]
                if let category = bot.category { row["category"] = category }
                return row
            }
            return (200, ["harness": true, "bots": rows])
        case ("GET", ["v1", "categories"]):
            return (200, Self.categoryJSON(try await botCategories()))
        case ("POST", ["v1", "categories"]):
            guard let name = body["name"] as? String else { throw ScriptedTransportError.badRequest }
            return (200, Self.categoryJSON(try await createBotCategory(name: name)))
        case ("PATCH", ["v1", "categories"]):
            if let ids = body["order"] as? [String] {
                return (200, Self.categoryJSON(try await reorderBotCategories(ids: ids)))
            }
            guard let name = body["name"] as? String,
                  let rename = body["rename"] as? String else { throw ScriptedTransportError.badRequest }
            return (200, Self.categoryJSON(try await renameBotCategory(id: name, name: rename)))
        case ("DELETE", let p) where p.count == 3 && p[0] == "v1" && p[1] == "categories":
            return (200, Self.categoryJSON(try await deleteBotCategory(id: p[2])))
        case ("PATCH", let p) where p.count == 3 && p[0] == "v1" && p[1] == "bots":
            // `null` decodes to nil: the host takes the bot out of its group.
            let category = body["category"] as? String
            return (200, Self.categoryJSON(try await setBotCategory(profile: p[2],
                                                                    categoryID: category)))
        default:
            return (404, ["detail": "the scripted host has no route for \(method) /\(path.joined(separator: "/"))"])
        }
    }

    private static func categoryJSON(_ state: BotCategoryState) -> [String: Any] {
        [
            "categories": state.categories.map { ["id": $0.id, "name": $0.name] },
            "assignments": state.assignments,
            "order": state.order,
        ]
    }
}

private enum ScriptedTransportError: Error {
    case badRequest
}

private final class ScriptedHostTarget {
    weak var host: ScriptedHost?
    init(_ host: ScriptedHost) { self.host = host }
}

private final class ScriptedHostTransportRegistry {
    static let shared = ScriptedHostTransportRegistry()
    private let lock = NSLock()
    private var targets: [String: ScriptedHostTarget] = [:]

    func register(_ host: ScriptedHost, id: String) {
        lock.lock()
        targets[id] = ScriptedHostTarget(host)
        lock.unlock()
    }

    func host(id: String) -> ScriptedHost? {
        lock.lock()
        defer { lock.unlock() }
        return targets[id]?.host
    }
}

/// Answers the scripted host's own URLSession requests from `ScriptedHost`, with no socket.
private final class ScriptedHostURLProtocol: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool {
        guard let host = request.url?.host else { return false }
        return host.hasPrefix("scripted-") && host.hasSuffix(".invalid")
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url,
              let hostName = url.host,
              hostName.hasPrefix("scripted-"),
              hostName.hasSuffix(".invalid") else {
            fail(URLError(.badURL))
            return
        }
        let id = String(hostName.dropFirst("scripted-".count).dropLast(".invalid".count))
        guard let host = ScriptedHostTransportRegistry.shared.host(id: id) else {
            fail(URLError(.cannotFindHost))
            return
        }
        let bodyData = Self.bodyData(of: request)
        let body = (try? JSONSerialization.jsonObject(with: bodyData)) as? [String: Any] ?? [:]
        let method = request.httpMethod ?? "GET"
        let path = url.pathComponents.filter { $0 != "/" }
        Task {
            do {
                let (status, json) = try await host.handleTransport(method: method, path: path, body: body)
                self.respond(status: status, json: json)
            } catch {
                self.respond(status: 500, json: ["detail": error.localizedDescription])
            }
        }
    }

    override func stopLoading() {}

    private static func bodyData(of request: URLRequest) -> Data {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var data = Data()
        let size = 4096
        let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: size)
        defer { buffer.deallocate() }
        while stream.hasBytesAvailable {
            let read = stream.read(buffer, maxLength: size)
            if read <= 0 { break }
            data.append(buffer, count: read)
        }
        return data
    }

    private func respond(status: Int, json: [String: Any]) {
        guard let url = request.url,
              let response = HTTPURLResponse(url: url,
                                             statusCode: status,
                                             httpVersion: "HTTP/1.1",
                                             headerFields: ["Content-Type": "application/json"]),
              let body = try? JSONSerialization.data(withJSONObject: json) else {
            fail(URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
    }

    private func fail(_ error: Error) {
        client?.urlProtocol(self, didFailWithError: error)
    }
}
#endif
