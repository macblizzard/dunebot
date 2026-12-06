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

    func previews() async throws -> [String: BotConversationPreview] { previewFeed.previews }

    func previews(since marks: [String: Double]) async throws -> BotPreviewFeed { previewFeed }

    // MARK: Rooms

    /// The room list this host answers with, and each room's log after the highest `seq` asked for.
    var roomList: [RoomSummary] = []
    var roomLogs: [String: [RoomMessage]] = [:]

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
        let all = roomLogs[roomID] ?? []
        let floor = since ?? 0
        return RoomPage(messages: all.filter { $0.seq > floor },
                        latestSeq: all.map(\.seq).max() ?? 0)
    }

    func sendRoomMessage(_ roomID: String, text: String) async throws {}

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
                                         assignments: categoryState.assignments)
        return categoryState
    }

    func renameBotCategory(id: String, name: String) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("rename:\(id):\(name)")
        categoryState = BotCategoryState(
            categories: categoryState.categories.map { $0.id == id ? BotCategory(id: id, name: name) : $0 },
            assignments: categoryState.assignments)
        return categoryState
    }

    func deleteBotCategory(id: String) async throws -> BotCategoryState {
        if let categoryError { throw categoryError }
        categoryWrites.append("delete:\(id)")
        categoryState = BotCategoryState(
            categories: categoryState.categories.filter { $0.id != id },
            assignments: categoryState.assignments.filter { $0.value != id })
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
                                         assignments: assignments)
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
#endif
