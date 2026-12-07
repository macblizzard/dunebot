import AppIntents
import Foundation

/// One bot, as a Shortcuts value: what `List Bots` hands out, what `Open`, `Send` and `Talk` take.
///
/// The id is the host's own bot key (`GET /v1/bots`), never the display name — a rename on the host
/// must not break a shortcut the owner saved.
struct BotEntity: AppEntity, Identifiable, Hashable, Codable, Sendable {
    static var typeDisplayRepresentation = TypeDisplayRepresentation(name: "Bot")
    static var defaultQuery = BotEntityQuery()

    let id: String
    let name: String

    var displayRepresentation: DisplayRepresentation {
        DisplayRepresentation(title: "\(name)", subtitle: "\(id)")
    }

    /// The SwiftUI row Shortcuts draws when this entity is a parameter.
    var localizedName: String { name }
}

/// Resolves the bot parameter, and the roster Siri offers when a phrase names none.
///
/// The cache comes first and the host second: a picker that waits on an unreachable host is a
/// disabled action, while the last roster is still the right list of names. Only an identifier the
/// cache has never seen costs a request.
struct BotEntityQuery: EntityStringQuery {
    func entities(for identifiers: [BotEntity.ID]) async throws -> [BotEntity] {
        let cached = BotEntityCache.load()
        let byID = Dictionary(cached.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        guard identifiers.contains(where: { byID[$0] == nil }) else {
            return identifiers.map { byID[$0] ?? BotEntity(id: $0, name: $0) }
        }
        // A saved shortcut may name a bot this phone has not listed yet (a fresh install, or a
        // second host). One read settles it; a host that cannot answer leaves the id as its name.
        let roster = await ShortcutHost.rosterOrCached()
        let resolved = Dictionary(roster.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        return identifiers.map { resolved[$0] ?? byID[$0] ?? BotEntity(id: $0, name: $0) }
    }

    /// Typing in Shortcuts' parameter field: match either the id or the name the person reads.
    ///
    /// The cached rows are tried first and answer on their own when they match; the host is asked
    /// only when the field names something the cache has never seen, so an unreachable host costs
    /// one request for a *new* name rather than a full timeout on every keystroke.
    func entities(matching string: String) async throws -> [BotEntity] {
        let query = string.trimmingCharacters(in: .whitespacesAndNewlines)
        let cached = BotEntityCache.load()
        if !cached.isEmpty {
            let matches = Self.match(cached, query)
            if !matches.isEmpty { return matches }
        }
        return Self.match(await ShortcutHost.rosterOrCached(), query)
    }

    private static func match(_ bots: [BotEntity], _ query: String) -> [BotEntity] {
        guard !query.isEmpty else { return bots }
        return bots.filter {
            $0.id.localizedCaseInsensitiveContains(query)
                || $0.name.localizedCaseInsensitiveContains(query)
        }
    }

    /// What Siri offers before it has a word from the person.
    func suggestedEntities() async throws -> [BotEntity] {
        let cached = BotEntityCache.load()
        if !cached.isEmpty { return cached }
        return try await ShortcutHost.roster()
    }
}
