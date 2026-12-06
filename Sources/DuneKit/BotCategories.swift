import Foundation

/// One of the owner's own groups of bots.
///
/// A category is stored on the host, not on the device: the phone and the Mac show the same groups
/// because they read the same answer (see `Bridge/dune_bridge/bot_categories.py`). Bots with no
/// assignment are *Uncategorized* — the app draws that group and the host never invents a row for
/// it.
public struct BotCategory: Identifiable, Hashable, Codable, Sendable {
    public let id: String
    public let name: String

    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }
}

/// The whole document: the groups, and which bot sits in which.
///
/// `Codable` on purpose: this is also the shape the app caches so a launch with no host still draws
/// the groups the owner made. The cached copy is a *read* copy — every write still goes to the host
/// and comes back as the whole document (`AppModel`), which is what keeps two devices agreeing.
public struct BotCategoryState: Hashable, Sendable, Codable {
    public let categories: [BotCategory]
    /// profile id → category id
    public let assignments: [String: String]
    /// The owner's arrangement of the categories, by id.
    ///
    /// Empty means nobody has arranged them, and the list falls back to alphabetical — which is how
    /// it behaved before the Mac could move a group, so an install that never reorders looks
    /// unchanged. The host returns `categories` already arranged, so this is only needed to know
    /// *where* a group sits when moving it.
    public let order: [String]

    public static let empty = BotCategoryState(categories: [], assignments: [:])

    public init(categories: [BotCategory], assignments: [String: String], order: [String] = []) {
        self.categories = categories
        self.assignments = assignments
        self.order = order
    }

    /// Decoded by hand rather than synthesised: `order` arrived after the cache existed, and a
    /// missing key must read as "not arranged" instead of failing the whole cached document.
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        categories = try container.decode([BotCategory].self, forKey: .categories)
        assignments = try container.decode([String: String].self, forKey: .assignments)
        order = try container.decodeIfPresent([String].self, forKey: .order) ?? []
    }

    /// The document as the cache stores it. Same keys the bridge sends, so one decoder reads both.
    public func encoded() -> Data? {
        try? JSONEncoder().encode(self)
    }

    public func categoryID(for profile: String) -> String? {
        assignments[profile]
    }

    /// The name to show for a bot, or `nil` when it is uncategorized.
    public func categoryName(for profile: String) -> String? {
        guard let id = assignments[profile] else { return nil }
        return categories.first { $0.id == id }?.name
    }

    /// The document as the bridge sends it: `{"categories": [...], "assignments": {...}}`.
    ///
    /// Two shapes are accepted, on purpose:
    ///
    /// * the engine's / old bridge's `{"categories":[{"id","name"}], "assignments":{…}, "order":[ids]}`;
    /// * the host's own `{"categories":[{"name","order"}], "order":[names]}` (`duned/src/categories.rs`),
    ///   where a group's **name is its identity** and a bot's group is the bot's own `category`
    ///   field (`GET /v1/bots`), not an assignments map.
    ///
    /// One decoder reads both so the app has one model of a category and the precedence between the
    /// two sources is a routing question, and the host is the only one now.
    public static func decode(_ data: Data) throws -> BotCategoryState {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw DecodingFailure.notADocument
        }
        let categories = (root["categories"] as? [[String: Any]] ?? []).compactMap { entry -> BotCategory? in
            guard let name = entry["name"] as? String else { return nil }
            // A name-keyed category has no id of its own; the name is the id, which is what makes
            // `order` and a bot's `category` field mean the same thing on both sides.
            let id = (entry["id"] as? String) ?? name
            return BotCategory(id: id, name: name)
        }
        var assignments: [String: String] = [:]
        for (profile, value) in (root["assignments"] as? [String: Any] ?? [:]) {
            if let category = value as? String, !category.isEmpty { assignments[profile] = category }
        }
        let order = (root["order"] as? [Any] ?? []).compactMap { $0 as? String }
        return BotCategoryState(categories: categories, assignments: assignments, order: order)
    }

    public enum DecodingFailure: LocalizedError {
        case notADocument
        public var errorDescription: String? {
            "The host's answer about categories was not a document."
        }
    }
}
