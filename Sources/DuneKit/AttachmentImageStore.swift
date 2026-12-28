import Foundation

/// The pictures this device has sent, kept under the host's own file name.
///
/// Matching a sent photo to its bubble by the message's text was a guess: the host stores the
/// upload as an `@image:/…/upload_ab12.png` reference inside the user row, so a picture could only
/// come back if the sentence still matched exactly — and after a relaunch it often did not. The
/// attach reply already tells us the path the host gave the file, and that same path is what the
/// transcript quotes back. Keying the bytes by that name turns the guess into a join.
public enum AttachmentImageStore {

    private static let folder = "attachment-images"
    /// Enough for a long conversation's worth of pictures, small enough to stay a cache.
    private static let keep = 240
    private static let scopeLock = NSLock()
    private static var scope = ""

    /// Namespace the image cache by the current host/account scope. Called on every host switch/
    /// sign-in; clears the memory tier so another account's bytes are never served by key.
    public static func setScope(_ value: String) {
        scopeLock.lock()
        scope = value
        scopeLock.unlock()
        AttachmentByteCache.removeAll()
    }

    private static var currentScope: String {
        scopeLock.lock()
        defer { scopeLock.unlock() }
        return scope
    }

    /// Records the bytes under the name the host will quote in the transcript.
    public static func save(_ data: Data, as name: String) {
        guard let directory = directory(), let file = file(named: name, in: directory) else { return }
        try? data.write(to: file, options: .atomic)
        prune(in: directory)
    }

    public static func data(named name: String) -> Data? {
        guard let directory = directory(), let file = file(named: name, in: directory) else { return nil }
        return try? Data(contentsOf: file)
    }

    /// The cached bytes as a file a viewer can open — Quick Look and the share sheet take a URL,
    /// not a `Data`, and they pick the viewer from the suffix the host's name already carries.
    public static func url(named name: String) -> URL? {
        guard let directory = directory(), let file = file(named: name, in: directory) else { return nil }
        return FileManager.default.fileExists(atPath: file.path) ? file : nil
    }

    public static func size(named name: String) -> Int? {
        guard let file = url(named: name),
              let values = try? file.resourceValues(forKeys: [.fileSizeKey]) else { return nil }
        return values.fileSize
    }

    // MARK: Plumbing

    /// Only the last path component is used: the host's path is meaningless on the phone, and a
    /// name is never allowed to walk out of the cache directory.
    private static func file(named name: String, in directory: URL) -> URL? {
        let last = (name as NSString).lastPathComponent
        let safe = last.replacingOccurrences(of: "/", with: "_")
        guard !safe.isEmpty, safe != ".", safe != ".." else { return nil }
        return directory.appendingPathComponent(safe)
    }

    private static func directory() -> URL? {
        guard let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
        else { return nil }
        var directory = caches.appendingPathComponent(folder, isDirectory: true)
        let activeScope = currentScope
        if !activeScope.isEmpty {
            directory = directory.appendingPathComponent(CacheKey.fileName(for: activeScope), isDirectory: true)
        }
        if !FileManager.default.fileExists(atPath: directory.path) {
            try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        }
        return directory
    }

    /// Oldest first. A cache that grows without bound is a bug the user pays for in storage.
    private static func prune(in directory: URL) {
        let keys: [URLResourceKey] = [.contentModificationDateKey]
        guard let files = try? FileManager.default.contentsOfDirectory(at: directory,
                                                                      includingPropertiesForKeys: keys)
        else { return }
        guard files.count > keep else { return }
        let ordered = files.sorted { lhs, rhs in
            let left = (try? lhs.resourceValues(forKeys: Set(keys)).contentModificationDate) ?? .distantPast
            let right = (try? rhs.resourceValues(forKeys: Set(keys)).contentModificationDate) ?? .distantPast
            return left < right
        }
        for file in ordered.prefix(files.count - keep) {
            try? FileManager.default.removeItem(at: file)
        }
    }
}
