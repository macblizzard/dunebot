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

/// What a shared file can be drawn as, so the row icon and the viewer agree.
///
/// Decided by the name's extension first — the host's `content_type` is often absent, and a name is
/// always present — then by the content type when the extension says nothing. `other` is not a
/// failure: it is a file this app will name, size and download, but cannot lay out.
public enum HostFilePreview: String, Sendable, Equatable {
    case image
    case pdf
    /// A Markdown document, drawn as formatted prose rather than a monospaced dump.
    case markdown
    case text
    case other
}

public extension HostFile {
    /// The lowercased extension, or an empty string when the name has none.
    var kind: String { (name as NSString).pathExtension.lowercased() }

    var preview: HostFilePreview {
        switch kind {
        case "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff":
            return .image
        case "pdf":
            return .pdf
        case "md", "markdown":
            return .markdown
        case "txt", "json", "csv", "tsv", "log", "yml", "yaml", "xml",
             "html", "htm", "swift", "py", "js", "ts", "sh", "css", "toml", "ini", "rs", "sql":
            return .text
        default:
            break
        }
        // The extension was not one this file model knows; the host's own answer still is.
        let type = (contentType ?? "").lowercased()
        if type.hasPrefix("image/") { return .image }
        if type.contains("pdf") { return .pdf }
        if type.contains("markdown") { return .markdown }
        if type.hasPrefix("text/") || type.contains("json") || type.contains("csv")
            || type.contains("xml") || type.contains("yaml") {
            return .text
        }
        return .other
    }

    /// The SF Symbol a row wears: the file's kind, never its name's whimsy.
    var symbolName: String {
        switch preview {
        case .image: return "photo"
        case .pdf: return "doc.richtext"
        case .markdown: return "text.alignleft"
        case .text: return kind == "csv" || kind == "tsv" ? "tablecells" : "doc.text"
        case .other: return "doc"
        }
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
