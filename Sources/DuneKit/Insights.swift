import Foundation

/// The numbers the More hub's Usage page draws. Read from the host's own `turn_usage` table.
public struct UsageAmounts: Equatable, Sendable {
    public let turns: Int
    public let inputTokens: Int
    public let outputTokens: Int
    public let totalTokens: Int
    public let costUSD: Double?

    public init(turns: Int, inputTokens: Int, outputTokens: Int, totalTokens: Int, costUSD: Double?) {
        self.turns = turns
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.totalTokens = totalTokens
        self.costUSD = costUSD
    }

    static func parse(_ any: Any?) -> UsageAmounts {
        let d = any as? [String: Any] ?? [:]
        return UsageAmounts(turns: d["turns"] as? Int ?? 0,
                           inputTokens: d["input_tokens"] as? Int ?? 0,
                           outputTokens: d["output_tokens"] as? Int ?? 0,
                           totalTokens: d["total_tokens"] as? Int ?? 0,
                           costUSD: (d["cost_usd"] as? NSNumber)?.doubleValue)
    }
}

public struct UsageBotRow: Identifiable, Equatable, Sendable {
    public let bot: String
    public let total: UsageAmounts
    public var id: String { bot }
    public init(bot: String, total: UsageAmounts) { self.bot = bot; self.total = total }
}

public struct UsageDayRow: Identifiable, Equatable, Sendable {
    public let day: String
    public let turns: Int
    public let totalTokens: Int
    public let costUSD: Double?
    public var id: String { day }
    public init(day: String, turns: Int, totalTokens: Int, costUSD: Double?) {
        self.day = day; self.turns = turns; self.totalTokens = totalTokens; self.costUSD = costUSD
    }
}

public struct UsageModelRow: Identifiable, Equatable, Sendable {
    public let model: String
    public let turns: Int
    public let totalTokens: Int
    public let costUSD: Double?
    public var id: String { model }
    public init(model: String, turns: Int, totalTokens: Int, costUSD: Double?) {
        self.model = model; self.turns = turns; self.totalTokens = totalTokens; self.costUSD = costUSD
    }
}

public struct HostUsageSummary: Equatable, Sendable {
    public let host: UsageAmounts
    public let bots: [UsageBotRow]
    public let daily: [UsageDayRow]
    public let models: [UsageModelRow]

    public static func decode(_ data: Data) -> HostUsageSummary? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        let bots = (object["bots"] as? [[String: Any]] ?? []).map {
            UsageBotRow(bot: $0["bot"] as? String ?? "?", total: .parse($0["total"]))
        }
        let daily = (object["daily"] as? [[String: Any]] ?? []).map {
            UsageDayRow(day: $0["day"] as? String ?? "",
                        turns: $0["turns"] as? Int ?? 0,
                        totalTokens: $0["total_tokens"] as? Int ?? 0,
                        costUSD: ($0["cost_usd"] as? NSNumber)?.doubleValue)
        }
        let models = (object["models"] as? [[String: Any]] ?? []).map {
            UsageModelRow(model: $0["model"] as? String ?? "unknown",
                          turns: $0["turns"] as? Int ?? 0,
                          totalTokens: $0["total_tokens"] as? Int ?? 0,
                          costUSD: ($0["cost_usd"] as? NSNumber)?.doubleValue)
        }
        return HostUsageSummary(host: .parse(object["host"]), bots: bots, daily: daily, models: models)
    }
}

public struct HostStatusReport: Equatable, Sendable {
    public let version: String
    public let bots: Int
    public let routines: Int
    public let tasksOpen: Int
    public let logs: [String]

    public static func decode(_ data: Data) -> HostStatusReport? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        let logs = (object["logs"] as? [[String: Any]] ?? []).map { row -> String in
            if let data = try? JSONSerialization.data(withJSONObject: row, options: [.sortedKeys]),
               let text = String(data: data, encoding: .utf8) {
                return text
            }
            return "\(row)"
        }
        return HostStatusReport(version: object["version"] as? String ?? "unknown",
                                bots: object["bots"] as? Int ?? 0,
                                routines: object["routines"] as? Int ?? 0,
                                tasksOpen: object["tasks_open"] as? Int ?? 0,
                                logs: logs)
    }
}

public struct HostTask: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public var done: Bool
    public let bot: String?
    public let createdAt: Double

    public static func decodeList(_ data: Data) -> [HostTask] {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["tasks"] as? [[String: Any]] else { return [] }
        return rows.compactMap { row in
            guard let id = row["id"] as? String else { return nil }
            return HostTask(id: id, title: row["title"] as? String ?? "",
                            done: row["done"] as? Bool ?? false,
                            bot: row["bot"] as? String,
                            createdAt: (row["created_at"] as? NSNumber)?.doubleValue ?? 0)
        }
    }
}

public struct HostArtifact: Identifiable, Equatable, Sendable {
    public let bot: String
    public let name: String
    public let path: String
    public let size: Int
    public let modified: Double
    public let kind: String

    public var id: String { "\(bot)/\(path)" }

    public static func decodeList(_ data: Data) -> [HostArtifact] {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["artifacts"] as? [[String: Any]] else { return [] }
        return rows.compactMap { row in
            guard let name = row["name"] as? String, let bot = row["bot"] as? String else { return nil }
            return HostArtifact(bot: bot, name: name, path: row["path"] as? String ?? name,
                                size: row["size"] as? Int ?? 0,
                                modified: (row["modified"] as? NSNumber)?.doubleValue ?? 0,
                                kind: row["kind"] as? String ?? "file")
        }
    }
}
