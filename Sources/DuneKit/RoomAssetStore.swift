import Foundation
import CryptoKit

/// Bounded, scope-keyed on-disk cache for downloaded room attachments. Files are addressed by
/// attachment id + content hash and verified before use; cache reset/logout removes the scope.
public struct RoomAssetStore: Sendable {
    public let scope: String
    public let roomID: String
    public let root: URL

    public init(scope: String, roomID: String, root: URL? = nil) {
        self.scope = scope
        self.roomID = roomID
        let base = root ?? FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        self.root = base.appendingPathComponent("dunebot/room-assets", isDirectory: true)
    }

    public static func defaultRoot() -> URL {
        (FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory()))
            .appendingPathComponent("dunebot/room-assets", isDirectory: true)
    }

    private static func safe(_ value: String) -> String {
        let mapped = value.map { ch -> Character in
            ch.isASCII && (ch.isLetter || ch.isNumber || ch == "-" || ch == "_") ? ch : "_"
        }
        let out = String(mapped)
        return out.isEmpty ? "x" : String(out.prefix(80))
    }

    public var directory: URL {
        root.appendingPathComponent(Self.safe(scope), isDirectory: true)
            .appendingPathComponent(Self.safe(roomID), isDirectory: true)
    }

    private func extensionFor(_ attachment: RoomAttachmentDescriptor) -> String {
        let fromName = (attachment.name as NSString).pathExtension.lowercased()
        if !fromName.isEmpty, fromName.count <= 8, fromName.allSatisfy({ $0.isASCII && $0.isLetter || $0.isNumber }) {
            return fromName
        }
        switch attachment.mediaType.lowercased() {
        case "image/jpeg": return "jpg"
        case "image/png": return "png"
        case "image/webp": return "webp"
        case "image/heic": return "heic"
        case "application/pdf": return "pdf"
        case "text/plain": return "txt"
        default: return "bin"
        }
    }

    public func url(for attachment: RoomAttachmentDescriptor) -> URL {
        let prefix = String(attachment.sha256.prefix(12))
        return directory.appendingPathComponent("\(Self.safe(attachment.id))-\(Self.safe(prefix)).\(extensionFor(attachment))")
    }

    public static func sha256(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    /// Load cached bytes only if size and SHA-256 match the manifest descriptor. Corrupt files
    /// are removed and reported as unavailable (never displayed/exported).
    public func load(_ attachment: RoomAttachmentDescriptor) -> Data? {
        let file = url(for: attachment)
        guard let data = try? Data(contentsOf: file) else { return nil }
        guard data.count == attachment.byteCount || attachment.byteCount == 0,
              attachment.sha256.isEmpty || Self.sha256(data) == attachment.sha256 else {
            try? FileManager.default.removeItem(at: file)
            return nil
        }
        return data
    }

    public func cachedURL(_ attachment: RoomAttachmentDescriptor) -> URL? {
        let file = url(for: attachment)
        guard FileManager.default.fileExists(atPath: file.path) else { return nil }
        return load(attachment) == nil ? nil : file
    }

    /// Verify downloaded bytes against the manifest before writing; never cache a wrong/corrupt
    /// payload under a trusted name. Evicts oldest files beyond the 100 MB cache budget.
    public func save(_ data: Data, for attachment: RoomAttachmentDescriptor) throws -> URL {
        guard !data.isEmpty else { throw RoomFailure.unreadable }
        if attachment.byteCount > 0, data.count != attachment.byteCount { throw RoomFailure.unreadable }
        if !attachment.sha256.isEmpty, Self.sha256(data) != attachment.sha256 { throw RoomFailure.unreadable }
        let dir = directory
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let file = url(for: attachment)
        try data.write(to: file, options: .atomic)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        evictIfNeeded(keeping: file)
        return file
    }

    private func evictIfNeeded(keeping current: URL) {
        let dir = directory
        guard let urls = try? FileManager.default.contentsOfDirectory(
            at: dir, includingPropertiesForKeys: [.fileSizeKey, .contentModificationDateKey]) else { return }
        let limit = 100 * 1024 * 1024
        var total = urls.reduce(0) { $0 + (((try? $1.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)) }
        guard total > limit else { return }
        let ordered = urls.sorted {
            let a = (try? $0.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            let b = (try? $1.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast
            return a < b
        }
        for url in ordered where total > limit {
            if url == current { continue }
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
            if (try? FileManager.default.removeItem(at: url)) != nil { total -= size }
        }
    }

    public func clear() {
        try? FileManager.default.removeItem(at: directory)
    }

    public static func clearScope(_ scope: String, root: URL? = nil) {
        let base = root ?? defaultRoot()
        try? FileManager.default.removeItem(at: base.appendingPathComponent(safe(scope), isDirectory: true))
    }
}

/// One accepted group send being followed through member response states (never cleared merely
/// because HTTP acceptance returned; no fake Stop/cancel).
public struct RoomActiveSend: Identifiable, Hashable, Codable, Sendable {
    public var eventID: String
    public var text: String
    public var status: String
    public var members: [RoomSendMemberStatus]
    public var updatedAt: Date

    public var id: String { eventID }

    public init(eventID: String, text: String, status: String,
                members: [RoomSendMemberStatus], updatedAt: Date = Date()) {
        self.eventID = eventID
        self.text = text
        self.status = status
        self.members = members
        self.updatedAt = updatedAt
    }

    public var isTerminal: Bool {
        ["completed", "partial", "failed", "interrupted", "rejected"].contains(status)
    }
}
