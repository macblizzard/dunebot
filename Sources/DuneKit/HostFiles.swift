import Foundation

/// One file in the host's own store (`docs/FILES.md`).
///
/// The `url` is the host's signed link, minted for the origin the listing was asked from (or the
/// host's configured public address when that request arrived over loopback). The app never builds
/// one: a missing `url` means the host answered with no link, and the row says so rather than
/// opening a guessed address.
public struct HostFile: Identifiable, Sendable, Equatable, Decodable {
    public let bot: String
    public let name: String
    public let size: Int64
    /// Unix seconds, the host's own timestamp shape.
    public let createdAt: Double
    public let contentType: String?
    public let url: URL?

    public var id: String { "\(bot)/\(name)" }

    public init(bot: String, name: String, size: Int64, createdAt: Double,
                contentType: String? = nil, url: URL? = nil) {
        self.bot = bot
        self.name = name
        self.size = size
        self.createdAt = createdAt
        self.contentType = contentType
        self.url = url
    }

    public var created: Date { Date(timeIntervalSince1970: createdAt) }

    /// `46 KB` — the same shape the `file` block draws.
    public var sizeText: String {
        let units = ["B", "KB", "MB", "GB", "TB"]
        var value = Double(max(size, 0))
        var unit = 0
        while value >= 1024, unit < units.count - 1 {
            value /= 1024
            unit += 1
        }
        if unit == 0 { return "\(Int(value)) B" }
        return String(format: value < 10 ? "%.1f" : "%.0f", value) + " " + units[unit]
    }

    private enum CodingKeys: String, CodingKey {
        case bot, name, size, url
        case createdAt = "created_at"
        case contentType = "content_type"
    }
}

/// `GET /v1/files` — newest first, each row already carrying its signed link.
public struct HostFilesPage: Sendable, Equatable, Decodable {
    public let files: [HostFile]

    public init(files: [HostFile] = []) {
        self.files = files
    }

    private enum CodingKeys: String, CodingKey { case files }

    public static func decode(_ data: Data) throws -> HostFilesPage {
        // No `.convertFromSnakeCase`: `created_at` and `content_type` are named in `HostFile`'s own
        // `CodingKeys`, and a strategy would rewrite them before the match.
        try JSONDecoder().decode(HostFilesPage.self, from: data)
    }
}
