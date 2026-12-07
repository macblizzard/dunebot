import Foundation

/// What each provider has left this period — the host's answer at `GET /v1/providers/usage`.
///
/// The numbers are the providers' own, read by the host (`duned/src/provider_usage.rs`) where their
/// credentials live: codex's rolling five-hour and weekly allowances from the snapshot its newest
/// session carries, opencode's budgets from its own usage route. This type is the shape both apps
/// read, and it is deliberately forgiving: a provider that cannot answer is a row with a sentence,
/// and a host older than the route answers 404, which the pane words rather than hiding.
public struct ProviderUsage: Sendable, Equatable {
    /// One allowance inside a provider: five hours, a week, a month.
    public struct Window: Sendable, Equatable, Identifiable {
        /// `rolling5h`, `daily`, `weekly`, `monthly`, or whatever the provider called it.
        public let kind: String
        /// How the row names it: "5 hours", "Week", "Today".
        public let label: String
        /// 0–100, or nil when the provider gave a count rather than a percentage it could divide.
        public let usedPercent: Double?
        /// 0–100: what is left. The same nil as `usedPercent`, for the same reason.
        public let remainingPercent: Double?
        /// The window's length, when the provider stated one.
        public let windowMinutes: Double?
        /// When the window turns over, when the provider said.
        public let resetsAt: Date?

        public var id: String { "\(kind)-\(label)" }

        public init(kind: String,
                    label: String,
                    usedPercent: Double?,
                    remainingPercent: Double?,
                    windowMinutes: Double?,
                    resetsAt: Date?) {
            self.kind = kind
            self.label = label
            self.usedPercent = usedPercent
            self.remainingPercent = remainingPercent
            self.windowMinutes = windowMinutes
            self.resetsAt = resetsAt
        }
    }

    /// One provider: its name, whether it could answer, and its windows.
    public struct Provider: Sendable, Equatable, Identifiable {
        /// `codex`, `opencode` — the driver id.
        public let id: String
        /// What the pane calls it: "Codex", "opencode".
        public let label: String
        /// False when `note` says why there is nothing to draw.
        public let available: Bool
        /// The host's sentence about a provider it could not read, or nil.
        public let note: String?
        /// When the numbers themselves were measured (a codex snapshot can be minutes old).
        public let observedAt: Date?
        public let windows: [Window]

        public init(id: String,
                    label: String,
                    available: Bool,
                    note: String?,
                    observedAt: Date?,
                    windows: [Window]) {
            self.id = id
            self.label = label
            self.available = available
            self.note = note
            self.observedAt = observedAt
            self.windows = windows
        }
    }

    public let checkedAt: Date?
    public let providers: [Provider]

    public init(checkedAt: Date?, providers: [Provider]) {
        self.checkedAt = checkedAt
        self.providers = providers
    }

    /// True when at least one provider drew a number — the difference between "no limits to show"
    /// and "nothing could be read", which the pane words differently.
    public var hasNumbers: Bool {
        providers.contains { $0.available && !$0.windows.isEmpty }
    }
}

// MARK: - Reading the host's answer

extension ProviderUsage {
    /// Decode the host's JSON. Every field is optional at the wire level: this is a third-party
    /// report relayed by the host, and a missing number must thin a row, never fail the pane.
    public init(json data: Data) throws {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw ProviderUsageError.malformed
        }
        let providers = (root["providers"] as? [[String: Any]] ?? []).map { Provider(json: $0) }
        self.init(checkedAt: Self.date(root["checked_at"]), providers: providers)
    }

    static func date(_ value: Any?) -> Date? {
        if let number = value as? Double { return Date(timeIntervalSince1970: number) }
        if let number = value as? Int { return Date(timeIntervalSince1970: Double(number)) }
        return nil
    }

    static func number(_ value: Any?) -> Double? {
        if let number = value as? Double { return number }
        if let number = value as? Int { return Double(number) }
        if let text = value as? String { return Double(text) }
        return nil
    }
}

extension ProviderUsage.Provider {
    init(json: [String: Any]) {
        let windows = (json["windows"] as? [[String: Any]] ?? []).map { ProviderUsage.Window(json: $0) }
        let note = (json["note"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.init(
            id: json["id"] as? String ?? "provider",
            label: json["label"] as? String ?? (json["id"] as? String ?? "Provider"),
            available: (json["state"] as? String) == "available",
            note: (note?.isEmpty == false) ? note : nil,
            observedAt: ProviderUsage.date(json["observed_at"]),
            windows: windows
        )
    }
}

extension ProviderUsage.Window {
    init(json: [String: Any]) {
        self.init(
            kind: json["kind"] as? String ?? "allowance",
            label: json["label"] as? String ?? "Allowance",
            usedPercent: ProviderUsage.number(json["used_percent"]),
            remainingPercent: ProviderUsage.number(json["remaining_percent"]),
            windowMinutes: ProviderUsage.number(json["window_minutes"]),
            resetsAt: ProviderUsage.date(json["resets_at"])
        )
    }
}

/// Why an answer could not be read.
public enum ProviderUsageError: Error, Equatable, LocalizedError {
    case notHTTP
    case rejected(status: Int, detail: String?)
    case malformed

    public var errorDescription: String? {
        switch self {
        case .notHTTP:
            return "the host's answer about provider usage was not HTTP"
        case .rejected(let status, let detail):
            if let detail, !detail.isEmpty { return detail }
            if status == 404 { return "this host does not report provider usage yet" }
            return "the host refused the usage check (\(status))"
        case .malformed:
            return "the host's answer about provider usage was not readable"
        }
    }
}

/// `GET /v1/providers/usage`, over the device's access token.
///
/// The credential is resolved per request, like every other client here: the paired host can change
/// and the access token is short-lived.
public struct ProviderUsageClient: Sendable {
    public typealias Endpoint = @Sendable () async throws -> (baseURL: URL, bearer: String)

    private let endpoint: Endpoint
    private let session: URLSession

    public init(endpoint: @escaping Endpoint, session: URLSession = .shared) {
        self.endpoint = endpoint
        self.session = session
    }

    public func load() async throws -> ProviderUsage {
        let (baseURL, bearer) = try await endpoint()
        var request = URLRequest(url: baseURL.appendingPathComponent("v1/providers/usage"))
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
        request.timeoutInterval = 25
        request.cachePolicy = .reloadIgnoringLocalCacheData
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw ProviderUsageError.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            let detail = object?["detail"] as? String
            throw ProviderUsageError.rejected(status: http.statusCode, detail: detail)
        }
        return try ProviderUsage(json: data)
    }
}
