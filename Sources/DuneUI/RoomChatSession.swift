import Foundation
import Combine
import CryptoKit
import DuneKit

/// One room's sync + submission state, independent of the view so paging, draft/outbox persistence,
/// send ownership and race fencing can be tested without a simulator.
@MainActor
public final class RoomChatSession: ObservableObject {
    public let roomID: String
    public let scope: String
    public let supportsAttachments: Bool
    @Published public private(set) var readOnly: Bool
    /// Files staged for the next send, persisted under protected app storage per scope+room.
    @Published public var pendingFiles: [RoomAttachment] = []
    @Published public private(set) var uploadingNote: String?
    @Published public private(set) var attachmentData: [String: Data] = [:]
    @Published public private(set) var attachmentURLs: [String: URL] = [:]
    /// Accepted sends whose bot replies are still being followed via the status endpoint.
    @Published public private(set) var activeSends: [RoomActiveSend] = []
    private var activePollTasks: [String: Task<Void, Never>] = [:]
    private var assetChecked = Set<String>()

    @Published public var draft: String {
        didSet {
            if draft != oldValue {
                draftRevision &+= 1
                saveDraft()
            }
        }
    }
    @Published public private(set) var messages: [RoomMessage] = []
    @Published public private(set) var deliveredSeq = 0
    @Published public private(set) var remoteLatestSeq = 0
    @Published public private(set) var loading = true
    @Published public private(set) var loadingOlder = false
    @Published public private(set) var hasOlder = false
    @Published public private(set) var sending = false
    @Published public private(set) var failure: String?
    @Published public private(set) var syncGap: String?
    @Published public private(set) var cachedAt: Date?
    @Published public private(set) var outbox: [RoomOutboxItem] = []
    /// Bumped after a successful own send / initial load so the view knows when it may follow the tail.
    @Published public private(set) var tailSignal = 0

    private let defaults: UserDefaults
    private let draftKey: String
    private let draftRevisionKey: String
    private let outboxKey: String
    private let loadPage: (String, Int?, Int?, Int) async throws -> RoomPage
    private let loadOlderPage: ((String, Int) async throws -> RoomPage)?
    private let loadCached: (() async -> (page: RoomPage, savedAt: Date)?)?
    private let storeCache: ((RoomPage) async -> Void)?
    private let sendMessage: (String, String, String) async throws -> Void
    private let uploadAttachment: ((String, String, String, String, Data) async throws -> RoomUploadReceipt)?
    private let sendWithAttachmentIDs: ((String, String, String, [String]) async throws -> Void)?
    private let statusLookup: ((String, String) async throws -> RoomSendStatus)?
    private let downloadAttachment: ((String, String) async throws -> Data)?
    private let draftFilesRoot: URL?
    private let memberNames: [String]
    private let onLatestSeq: ((Int) -> Void)?
    private let onActivity: (() -> Void)?

    private var syncInFlight = false
    private var pendingReset = false
    private var generation = 0
    private var isActive = true
    private var restoredCache = false
    private var didInitialTail = false
    private var draftRevision = 0
    private var draftFilesRestored = false
    private var filesKey: String { "dunebot.roomDraftFiles.\(scope).\(roomID)" }
    private var manifestURL: URL { draftDirectory.appendingPathComponent("manifest.json") }
    private var activeKey: String { "dunebot.roomActiveSends.\(scope).\(roomID)" }
    private var assetStore: RoomAssetStore {
        RoomAssetStore(scope: scope, roomID: roomID, root: draftFilesRoot)
    }

    public init(roomID: String,
                scope: String,
                supportsAttachments: Bool,
                readOnly: Bool,
                load: @escaping (String, Int?, Int?, Int) async throws -> RoomPage,
                loadOlder: ((String, Int) async throws -> RoomPage)? = nil,
                loadCached: (() async -> (page: RoomPage, savedAt: Date)?)? = nil,
                storeCache: ((RoomPage) async -> Void)? = nil,
                send: @escaping (String, String, String) async throws -> Void,
                uploadAttachment: ((String, String, String, String, Data) async throws -> RoomUploadReceipt)? = nil,
                sendWithAttachmentIDs: ((String, String, String, [String]) async throws -> Void)? = nil,
                statusLookup: ((String, String) async throws -> RoomSendStatus)? = nil,
                downloadAttachment: ((String, String) async throws -> Data)? = nil,
                draftFilesRoot: URL? = nil,
                memberNames: [String] = [],
                onLatestSeq: ((Int) -> Void)? = nil,
                onActivity: (() -> Void)? = nil,
                defaults: UserDefaults = .standard) {
        self.roomID = roomID
        self.scope = scope
        self.supportsAttachments = supportsAttachments
        self.readOnly = readOnly
        self.loadPage = load
        self.loadOlderPage = loadOlder
        self.loadCached = loadCached
        self.storeCache = storeCache
        self.sendMessage = send
        self.uploadAttachment = uploadAttachment
        self.sendWithAttachmentIDs = sendWithAttachmentIDs
        self.statusLookup = statusLookup
        self.downloadAttachment = downloadAttachment
        self.draftFilesRoot = draftFilesRoot
        self.memberNames = memberNames
        self.onLatestSeq = onLatestSeq
        self.onActivity = onActivity
        self.defaults = defaults
        self.draftKey = "dunebot.roomDraft.\(scope).\(roomID)"
        self.draftRevisionKey = "dunebot.roomDraftRevision.\(scope).\(roomID)"
        self.outboxKey = "dunebot.roomOutbox.\(scope).\(roomID)"
        self.draft = defaults.string(forKey: "dunebot.roomDraft.\(scope).\(roomID)") ?? ""
        self.draftRevision = defaults.integer(forKey: "dunebot.roomDraftRevision.\(scope).\(roomID)")
        if let raw = defaults.data(forKey: "dunebot.roomOutbox.\(scope).\(roomID)"),
           let decoded = try? JSONDecoder().decode([RoomOutboxItem].self, from: raw) {
            // A send that was in flight when the process died is no longer sending: it is
            // ambiguous until reconciled by its exact event id.
            self.outbox = decoded.map { item in
                var copy = item
                if copy.status == .sending {
                    copy.status = .ambiguous
                    copy.detail = "The app closed before this send was confirmed."
                }
                return copy
            }
        }
        if let raw = defaults.data(forKey: "dunebot.roomActiveSends.\(scope).\(roomID)"),
           let decoded = try? JSONDecoder().decode([RoomActiveSend].self, from: raw) {
            self.activeSends = decoded
        }
    }

    // MARK: Persistence

    private func saveDraft() {
        defaults.set(draftRevision, forKey: draftRevisionKey)
        if draft.isEmpty {
            defaults.removeObject(forKey: draftKey)
        } else {
            defaults.set(draft, forKey: draftKey)
        }
    }

    private func saveOutbox() {
        if outbox.isEmpty {
            defaults.removeObject(forKey: outboxKey)
        } else if let data = try? JSONEncoder().encode(outbox) {
            defaults.set(data, forKey: outboxKey)
        }
    }

    private var draftDirectory: URL {
        let root = draftFilesRoot ?? FileManager.default.urls(for: .applicationSupportDirectory,
                                                             in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSTemporaryDirectory())
        let safe: (String) -> String = { value in
            value.map { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") ? $0 : "_" }
                .reduce(into: "") { $0.append($1) }
        }
        return root.appendingPathComponent("dunebot/room-drafts/\(safe(scope))/\(safe(roomID))", isDirectory: true)
    }

    private struct StagedFileMeta: Codable, Sendable {
        var id: String
        var name: String
        var isImage: Bool
        var fileName: String
        var sha256: String
        var draft: Bool
    }

    /// SHA-256 over prepared bytes; identifies an immutable local file independent of its name.
    nonisolated public static func digest(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    @discardableResult
    public func addPendingFile(_ file: RoomAttachment) -> Bool {
        guard file.data.count <= 8 * 1024 * 1024 else {
            failure = "That file is larger than the 8 MB group attachment limit."
            return false
        }
        guard pendingFiles.count < 4 else {
            failure = "At most 4 files can go in one group message."
            return false
        }
        let existingBytes = pendingFiles.reduce(0) { $0 + $1.data.count }
        guard existingBytes + file.data.count <= 24 * 1024 * 1024 else {
            failure = "Group attachments are capped at 24 MB total across up to 4 files."
            return false
        }
        guard !pendingFiles.contains(where: { $0.id == file.id }) else { return false }
        pendingFiles.append(file)
        persistStaging()
        return true
    }

    public func removePendingFile(at index: Int) {
        guard pendingFiles.indices.contains(index) else { return }
        pendingFiles.remove(at: index)
        persistStaging()
    }

    public func clearPendingFiles() {
        pendingFiles = []
        persistStaging()
    }

    /// Remove only the submitted file identities (never a newer draft with equal count/names).
    private func removePendingFiles(ids: Set<String>) {
        guard !ids.isEmpty else { return }
        pendingFiles.removeAll { ids.contains($0.id) }
        persistStaging()
    }

    private var referencedFileIDs: Set<String> {
        var ids = Set(pendingFiles.map(\.id))
        for item in outbox { for file in item.attachmentFiles { ids.insert(file.id) } }
        return ids
    }

    private func persistStaging() {
        let dir = draftDirectory
        let fm = FileManager.default
        do {
            try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        } catch {
            failure = "Could not prepare attachment staging: \(error.localizedDescription)"
            return
        }
        // Every draft file plus every outbox-owned snapshot file stays in the vault. Backing names
        // are the immutable file UUID, never the display name.
        var records: [StagedFileMeta] = []
        var seen = Set<String>()
        func add(_ file: RoomAttachment, draft: Bool) {
            guard seen.insert(file.id).inserted else { return }
            records.append(StagedFileMeta(id: file.id, name: file.name, isImage: file.isImage,
                                          fileName: "\(file.id).bin",
                                          sha256: Self.digest(file.data), draft: draft))
        }
        for file in pendingFiles { add(file, draft: true) }
        // Outbox files already on disk keep their metadata; bytes are re-read on retry from disk.
        let existingManifest = (try? Data(contentsOf: manifestURL)).flatMap {
            try? JSONDecoder().decode([StagedFileMeta].self, from: $0)
        } ?? []
        for item in outbox {
            for snapshot in item.attachmentFiles where !seen.contains(snapshot.id) {
                if let known = existingManifest.first(where: { $0.id == snapshot.id }) {
                    records.append(StagedFileMeta(id: known.id, name: known.name, isImage: known.isImage,
                                                  fileName: known.fileName, sha256: known.sha256, draft: false))
                } else {
                    records.append(StagedFileMeta(id: snapshot.id, name: snapshot.name,
                                                  isImage: snapshot.isImage,
                                                  fileName: "\(snapshot.id).bin",
                                                  sha256: snapshot.sha256, draft: false))
                }
                seen.insert(snapshot.id)
            }
        }
        // Write every draft file atomically under its own UUID; failure is surfaced and leaves
        // the previous manifest/files intact rather than pretending it was saved.
        for file in pendingFiles {
            let url = dir.appendingPathComponent("\(file.id).bin")
            let tmp = dir.appendingPathComponent("\(file.id).bin.part")
            do {
                try file.data.write(to: tmp, options: .atomic)
                try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tmp.path)
                if fm.fileExists(atPath: url.path) { try fm.removeItem(at: url) }
                try fm.moveItem(at: tmp, to: url)
            } catch {
                failure = "Could not stage \(file.name): \(error.localizedDescription)"
                try? fm.removeItem(at: tmp)
                return
            }
        }
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        do {
            let data = try encoder.encode(records)
            let tmpManifest = dir.appendingPathComponent("manifest.json.part")
            try data.write(to: tmpManifest, options: .atomic)
            if fm.fileExists(atPath: manifestURL.path) { try fm.removeItem(at: manifestURL) }
            try fm.moveItem(at: tmpManifest, to: manifestURL)
        } catch {
            failure = "Could not save attachment staging metadata: \(error.localizedDescription)"
            return
        }
        // Only after the manifest is committed remove unreferenced vault files.
        let keep = Set(records.map(\.fileName))
        let referenced = referencedFileIDs
        if let urls = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) {
            for url in urls where url.pathExtension == "bin" {
                let id = url.deletingPathExtension().lastPathComponent
                if !keep.contains(url.lastPathComponent) || !referenced.contains(id) {
                    try? fm.removeItem(at: url)
                }
            }
        }
        if records.isEmpty { try? fm.removeItem(at: manifestURL) }
        if records.isEmpty { defaults.removeObject(forKey: filesKey) }
    }

    /// Public entry for tests/previews; `run()` calls this before the first sync.
    public func restoreStagedDraftFiles() async { await restoreDraftFilesIfNeeded() }

    private func restoreDraftFilesIfNeeded() async {
        guard !draftFilesRestored else { return }
        draftFilesRestored = true
        guard pendingFiles.isEmpty else { return }
        let dir = draftDirectory
        var meta: [StagedFileMeta] = []
        if let data = try? Data(contentsOf: manifestURL),
           let decoded = try? JSONDecoder().decode([StagedFileMeta].self, from: data) {
            meta = decoded
        } else if let data = defaults.data(forKey: filesKey),
                  let old = try? JSONDecoder().decode([LegacyStagedFileMeta].self, from: data) {
            // Legacy name-keyed entries: recover distinct files and verify their digest; a shared
            // filename can no longer overwrite a different file.
            meta = old.map { item in
                StagedFileMeta(id: item.id, name: item.name, isImage: item.isImage,
                               fileName: item.fileName, sha256: "", draft: true)
            }
        }
        let draftMeta = meta.filter(\.draft)
        let loaded: [RoomAttachment] = await Task.detached(priority: .utility) {
            var out: [RoomAttachment] = []
            for item in draftMeta {
                guard let bytes = try? Data(contentsOf: dir.appendingPathComponent(item.fileName)),
                      bytes.count <= 8 * 1024 * 1024 else {
                    continue
                }
                let digest = RoomChatSession.digest(bytes)
                if !item.sha256.isEmpty, item.sha256 != digest { continue }
                out.append(RoomAttachment(id: item.id, name: item.name, data: bytes, isImage: item.isImage))
            }
            return out
        }.value
        if loaded.count != draftMeta.count {
            failure = "Some staged files were missing or corrupted and were not restored; re-add them."
        }
        if pendingFiles.isEmpty {
            for file in loaded {
                guard pendingFiles.count < 4,
                      pendingFiles.reduce(0, { $0 + $1.data.count }) + file.data.count <= 24 * 1024 * 1024 else {
                    failure = "Staged files exceeded the group attachment budget and were not all restored."
                    break
                }
                pendingFiles.append(file)
            }
        }
    }

    private struct LegacyStagedFileMeta: Codable {
        var id: String
        var name: String
        var isImage: Bool
        var fileName: String
    }

    /// Read immutable snapshot bytes from the vault by file id and verify the recorded SHA-256.
    private func snapshotData(for file: RoomOutboxFile) -> Data? {
        if let live = pendingFiles.first(where: { $0.id == file.id }) {
            return Self.digest(live.data) == file.sha256 ? live.data : nil
        }
        let url = draftDirectory.appendingPathComponent("\(file.id).bin")
        guard let bytes = try? Data(contentsOf: url),
              bytes.count <= 8 * 1024 * 1024,
              Self.digest(bytes) == file.sha256 else { return nil }
        return bytes
    }

    private func settle(_ item: RoomOutboxItem) {
        if draftRevision == (item.draftRevision ?? draftRevision) { draft = "" }
        removePendingFiles(ids: Set(item.attachmentFiles.map(\.id)))
        outbox.removeAll { $0.id == item.id }
        saveOutbox()
        persistStaging()
    }

    // MARK: Run loop

    public func run() async {
        await restoreDraftFilesIfNeeded()
        await restoreCacheIfNeeded()
        // Cached/live rows catch up from their delivered cursor; a bare room loads its tail.
        await sync(reset: messages.isEmpty)
        await restoreCachedAssets()
        resumeActiveSends()
        while !Task.isCancelled {
            let nanos: UInt64 = isActive ? 2_000_000_000 : 15_000_000_000
            try? await Task.sleep(nanoseconds: nanos)
            if Task.isCancelled { return }
            await sync(reset: false)
        }
    }

    /// Manual refresh / foreground catch-up preserves loaded history and drains from the delivered
    /// cursor; it only resets when there is nothing loaded to preserve.
    public func refresh() async {
        await sync(reset: messages.isEmpty)
        await restoreCachedAssets()
    }

    public func setActive(_ active: Bool) {
        isActive = active
        if active {
            Task { [weak self] in await self?.sync(reset: false) }
        }
    }

    private func restoreCacheIfNeeded() async {
        guard !restoredCache else { return }
        restoredCache = true
        guard messages.isEmpty, let loadCached, let cached = await loadCached() else { return }
        guard !Task.isCancelled else { return }
        messages = Self.sortedUnique(cached.page.messages)
        deliveredSeq = messages.last?.seq ?? 0
        remoteLatestSeq = max(cached.page.latestSeq, deliveredSeq)
        hasOlder = (messages.first?.seq ?? 1) > 1
        cachedAt = cached.savedAt
        loading = false
        didInitialTail = false
    }

    /// Serialized/coalesced sync: a reset requested while a delta is in flight runs next, and
    /// overlapping polls do nothing instead of launching a second load.
    public func sync(reset: Bool) async {
        if reset { pendingReset = true }
        if syncInFlight { return }
        syncInFlight = true
        defer { syncInFlight = false }
        while !Task.isCancelled {
            if pendingReset {
                pendingReset = false
                await performReset()
            } else {
                await performDelta()
            }
            if pendingReset { continue }
            break
        }
    }

    private func performReset() async {
        generation &+= 1
        let gen = generation
        do {
            let page = try await loadPage(roomID, nil, nil, 200)
            guard gen == generation, !Task.isCancelled else { return }
            let sorted = Self.sortedUnique(page.messages)
            messages = sorted
            deliveredSeq = sorted.last?.seq ?? 0
            remoteLatestSeq = max(page.latestSeq, deliveredSeq)
            hasOlder = (sorted.first?.seq ?? 1) > 1
            cachedAt = nil
            loading = false
            failure = nil
            syncGap = nil
            if deliveredSeq > 0 || page.latestSeq == 0 { onLatestSeq?(deliveredSeq) }
            if !didInitialTail {
                didInitialTail = true
                tailSignal &+= 1
            }
            await writeCache()
            if remoteLatestSeq > deliveredSeq { try await drainForward(gen: gen) }
            reconcileOutbox()
        } catch is CancellationError {
            return
        } catch {
            guard gen == generation else { return }
            loading = false
            if messages.isEmpty, let loadCached, let cached = await loadCached() {
                messages = Self.sortedUnique(cached.page.messages)
                deliveredSeq = messages.last?.seq ?? 0
                remoteLatestSeq = max(cached.page.latestSeq, deliveredSeq)
                hasOlder = (messages.first?.seq ?? 1) > 1
                cachedAt = cached.savedAt
            }
            if !Task.isCancelled { failure = error.localizedDescription }
        }
    }

    private func performDelta() async {
        let gen = generation
        do {
            try await drainForward(gen: gen)
            guard gen == generation else { return }
            if syncGap == nil { failure = nil }
        } catch is CancellationError {
            return
        } catch {
            guard gen == generation else { return }
            failure = error.localizedDescription
        }
        reconcileOutbox()
    }

    /// Forward paging uses the *delivered* cursor. The host's `latest_seq` is only a high-water
    /// mark: advancing to it directly skipped seq 301–450 when a delta returned 200 rows.
    private func drainForward(gen: Int) async throws {
        var cursor = deliveredSeq
        var rounds = 0
        var addedBot = false
        var encounteredGap = false
        while rounds < 60, !Task.isCancelled {
            let page = try await loadPage(roomID, cursor, nil, 200)
            guard gen == generation, !Task.isCancelled else { return }
            remoteLatestSeq = max(remoteLatestSeq, page.latestSeq)
            let incoming = page.messages.filter { $0.seq > cursor }.sorted { $0.seq < $1.seq }
            if incoming.isEmpty {
                if page.latestSeq > cursor {
                    syncGap = "Messages after #\(cursor) are not loaded yet; the host reports #\(page.latestSeq)."
                    encounteredGap = true
                }
                break
            }
            // Validate every adjacent sequence, including a first page from zero. A gap anywhere
            // merges only the verified contiguous prefix and never advances past unknown rows.
            var contiguous: [RoomMessage] = []
            var expected = cursor
            var gapAt: Int?
            for message in incoming {
                if message.seq != expected + 1 {
                    gapAt = message.seq
                    break
                }
                contiguous.append(message)
                expected = message.seq
            }
            if !contiguous.isEmpty {
                let beforeCount = messages.count
                mergeIncoming(contiguous)
                deliveredSeq = expected
                cursor = expected
                if messages.count > beforeCount, contiguous.contains(where: { $0.isBot }) {
                    addedBot = true
                }
                cachedAt = nil
            }
            if let gapAt {
                syncGap = "Messages #\(cursor + 1)…#\(gapAt - 1) are missing; they will not be skipped."
                encounteredGap = true
                break
            }
            if page.latestSeq <= deliveredSeq { break }
            if rounds == 59 {
                syncGap = "More history is available; catching up continues on the next refresh."
                encounteredGap = true
                break
            }
            rounds += 1
        }
        if !encounteredGap { syncGap = nil }
        if !Task.isCancelled, gen == generation {
            if addedBot { onActivity?() }
            if deliveredSeq > 0 || remoteLatestSeq == 0 { onLatestSeq?(deliveredSeq) }
            if syncGap == nil { await writeCache() }
        }
    }

    private func mergeIncoming(_ incoming: [RoomMessage]) {
        guard !incoming.isEmpty else { return }
        var bySeq = Dictionary(uniqueKeysWithValues: messages.map { ($0.seq, $0) })
        for message in incoming { bySeq[message.seq] = message }
        messages = bySeq.values.sorted { $0.seq < $1.seq }
    }

    private static func sortedUnique(_ input: [RoomMessage]) -> [RoomMessage] {
        var bySeq: [Int: RoomMessage] = [:]
        for message in input { bySeq[message.seq] = message }
        return bySeq.values.sorted { $0.seq < $1.seq }
    }

    private func writeCache() async {
        guard let storeCache else { return }
        let recent = Array(messages.suffix(200))
        await storeCache(RoomPage(messages: recent, latestSeq: remoteLatestSeq))
    }

    /// Load earlier history before the oldest loaded row. Does not move the forward cursor.
    public func loadOlder() async {
        guard !loadingOlder, hasOlder, let oldest = messages.first?.seq, let loadOlderPage else { return }
        loadingOlder = true
        let gen = generation
        defer { loadingOlder = false }
        do {
            let page = try await loadOlderPage(roomID, oldest)
            guard gen == generation, !Task.isCancelled else { return }
            let older = page.messages.filter { $0.seq < oldest }.sorted { $0.seq < $1.seq }
            if older.isEmpty {
                hasOlder = false
                return
            }
            messages = Self.sortedUnique(older + messages)
            hasOlder = (messages.first?.seq ?? 1) > 1
            remoteLatestSeq = max(remoteLatestSeq, page.latestSeq)
            failure = nil
        } catch is CancellationError {
            return
        } catch {
            guard gen == generation else { return }
            failure = error.localizedDescription
        }
    }

    // MARK: Sending + outbox

    private enum SnapshotError: LocalizedError {
        case missing(String)
        var errorDescription: String? {
            switch self {
            case .missing(let name):
                return "The staged copy of \(name) is missing or was changed; add it again before retrying."
            }
        }
    }

    /// Uploads an outbox snapshot in exact order, then submits text + complete receipt list.
    /// Bytes come from the immutable vault snapshot, never from mutable pendingFiles.
    private func submitSnapshot(_ item: RoomOutboxItem, eventID: String) async throws {
        guard !item.attachmentFiles.isEmpty else {
            try await sendMessage(roomID, item.text, eventID)
            return
        }
        guard let upload = uploadAttachment, let sendFiles = sendWithAttachmentIDs else {
            throw RoomFailure.unsupportedAttachments
        }
        var ids: [String] = []
        for (index, file) in item.attachmentFiles.enumerated() {
            guard let data = snapshotData(for: file) else { throw SnapshotError.missing(file.name) }
            uploadingNote = item.attachmentFiles.count > 1
                ? "Uploading \(file.name) (\(index + 1)/\(item.attachmentFiles.count))…"
                : "Uploading \(file.name)…"
            let receipt = try await upload(roomID, "\(eventID)-\(file.id)", file.name,
                                           file.mediaType, data)
            if receipt.byteCount != file.byteCount || receipt.sha256 != file.sha256 {
                throw RoomFailure.unreadable
            }
            ids.append(receipt.id)
            if let idx = outbox.firstIndex(where: { $0.id == eventID }) {
                outbox[idx].attachmentIDs = ids
                saveOutbox()
            }
        }
        uploadingNote = nil
        guard ids.count == item.attachmentFiles.count else { throw RoomFailure.unsupportedAttachments }
        try await sendFiles(roomID, item.text, eventID, ids)
    }

    /// Submit the current draft. The text stays in the draft until the host acknowledges it; a new
    /// draft typed during the request is never overwritten. Failures become persisted outbox rows,
    /// keyed by a stable client event id, never matched by message text.
    public func post() async {
        guard !sending, !readOnly else { return }
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        let files = pendingFiles
        guard !text.isEmpty || !files.isEmpty else { return }
        if !files.isEmpty, uploadAttachment == nil || sendWithAttachmentIDs == nil {
            failure = RoomFailure.unsupportedAttachments.localizedDescription
            return
        }
        // The same submission is owned by its outbox row: ordinary Send must not create a second
        // event id while the prior attempt is rejected/uncertain. Retry or Check status instead.
        let snapshotIDs = Set(files.map(\.id))
        if let prior = outbox.first(where: {
            ($0.status == .rejected || $0.status == .ambiguous)
                && $0.text == text
                && Set($0.attachmentFiles.map(\.id)) == snapshotIDs
        }) {
            failure = prior.status == .ambiguous
                ? "This message is already unconfirmed — Check status first; Retry only after confirming."
                : "This message was rejected — use Retry with the same identity or edit it before sending."
            return
        }
        let eventID = "ios-\(UUID().uuidString.lowercased())"
        let submittedRevision = draftRevision
        let manifest = files.map { file in
            RoomOutboxFile(id: file.id, name: file.name,
                           mediaType: Self.attachmentMime(for: file),
                           byteCount: file.data.count, sha256: Self.digest(file.data),
                           isImage: file.isImage)
        }
        let item = RoomOutboxItem(id: eventID, text: text, status: .sending,
                                  attachmentNames: files.map(\.name),
                                  attachmentFiles: manifest,
                                  draftRevision: submittedRevision)
        outbox.append(item)
        saveOutbox()
        persistStaging()
        sending = true
        failure = nil
        do {
            try await submitSnapshot(item, eventID: eventID)
            uploadingNote = nil
            if let current = outbox.first(where: { $0.id == eventID }) {
                settle(current)
            } else {
                settle(item)
            }
            startTracking(eventID, text: text)
            sending = false
            tailSignal &+= 1
            await sync(reset: false)
        } catch {
            uploadingNote = nil
            sending = false
            let kind = RoomDeliveryClass.classify(error)
            if let index = outbox.firstIndex(where: { $0.id == eventID }) {
                let uploadIncomplete = outbox[index].attachmentIDs.count < manifest.count
                let rejected = kind == .rejected || uploadIncomplete
                outbox[index].status = rejected ? .rejected : .ambiguous
                outbox[index].detail = rejected
                    ? error.localizedDescription
                    : "Delivery is unconfirmed (\(error.localizedDescription)). It will not be resent automatically."
            }
            saveOutbox()
            failure = kind == .rejected || !manifest.isEmpty
                ? error.localizedDescription
                : "Delivery unconfirmed — check status before retrying; nothing was resent."
            await sync(reset: false)
        }
    }

    private static func attachmentMime(for file: RoomAttachment) -> String {
        guard file.isImage else { return "application/octet-stream" }
        let ext = (file.name as NSString).pathExtension.lowercased()
        switch ext {
        case "png": return "image/png"
        case "gif": return "image/gif"
        case "heic", "heif": return "image/heic"
        case "webp": return "image/webp"
        default: return "image/jpeg"
        }
    }

    private func descriptor(for id: String) -> RoomAttachmentDescriptor? {
        for message in messages.reversed() {
            if let hit = message.attachments.first(where: { $0.id == id }) { return hit }
        }
        return nil
    }

    /// Check the scope-keyed disk cache only (no network). Used on appear/restore for offline
    /// previews; corrupt/missing bytes stay explicitly unavailable.
    public func loadCachedAttachment(_ id: String, descriptor: RoomAttachmentDescriptor? = nil) async {
        guard let target = descriptor ?? self.descriptor(for: id) else { return }
        if attachmentURLs[id] != nil || attachmentData[id] != nil { return }
        let store = assetStore
        let loaded: (URL, Data?)? = await Task.detached(priority: .utility) {
            guard let url = store.cachedURL(target) else { return nil }
            if target.kind == "image", let data = store.load(target) { return (url, data) }
            return (url, nil)
        }.value
        guard let loaded else { return }
        attachmentURLs[id] = loaded.0
        if let data = loaded.1 { attachmentData[id] = data }
    }

    /// Fetch, verify against the manifest SHA-256, cache on disk and memoize image bytes. Bytes
    /// are never accepted from the host without integrity verification.
    public func loadAttachment(_ id: String, descriptor: RoomAttachmentDescriptor? = nil) async {
        let target = descriptor ?? self.descriptor(for: id)
        if let target, attachmentURLs[id] != nil { return }
        if target == nil, attachmentData[id] != nil { return }
        let store = assetStore
        if let target {
            let cached: (URL, Data?)? = await Task.detached(priority: .utility) {
                guard let url = store.cachedURL(target) else { return nil }
                return (url, target.kind == "image" ? store.load(target) : nil)
            }.value
            if let cached {
                attachmentURLs[id] = cached.0
                if let data = cached.1 { attachmentData[id] = data }
                return
            }
        }
        guard let downloadAttachment else { return }
        do {
            let data = try await downloadAttachment(roomID, id)
            if let target {
                let url = try store.save(data, for: target)
                attachmentURLs[id] = url
                if target.kind == "image" { attachmentData[id] = data }
            } else {
                attachmentData[id] = data
            }
        } catch {
            failure = "Could not load \(target?.name ?? id): \(error.localizedDescription)"
        }
    }

    /// Preload disk-cache references for attachments in the current transcript (images bounded to
    /// 24 MB memory) without any network request.
    public func restoreCachedAssets() async {
        let pending = messages.flatMap(\.attachments).filter { !assetChecked.contains($0.id) }
        guard !pending.isEmpty else { return }
        for descriptor in pending { assetChecked.insert(descriptor.id) }
        let store = assetStore
        let loaded: [(RoomAttachmentDescriptor, URL, Data?)] = await Task.detached(priority: .utility) {
            var out: [(RoomAttachmentDescriptor, URL, Data?)] = []
            var imageBytes = 0
            for descriptor in pending {
                guard let url = store.cachedURL(descriptor) else { continue }
                if descriptor.kind == "image", imageBytes + descriptor.byteCount <= 24 * 1024 * 1024,
                   let data = store.load(descriptor) {
                    imageBytes += data.count
                    out.append((descriptor, url, data))
                } else {
                    out.append((descriptor, url, nil))
                }
            }
            return out
        }.value
        for (descriptor, url, data) in loaded {
            if attachmentURLs[descriptor.id] == nil { attachmentURLs[descriptor.id] = url }
            if let data, attachmentData[descriptor.id] == nil { attachmentData[descriptor.id] = data }
        }
    }

    // MARK: Accepted send progress

    private func saveActiveSends() {
        if activeSends.isEmpty {
            defaults.removeObject(forKey: activeKey)
        } else if let data = try? JSONEncoder().encode(activeSends) {
            defaults.set(data, forKey: activeKey)
        }
    }

    private func startTracking(_ eventID: String, text: String) {
        guard statusLookup != nil else { return }
        guard !activeSends.contains(where: { $0.eventID == eventID }) else { return }
        let placeholders = memberNames.map { RoomSendMemberStatus(bot: $0, status: "pending") }
        let send = RoomActiveSend(eventID: eventID, text: text, status: "accepted",
                                  members: placeholders, updatedAt: Date())
        activeSends.insert(send, at: 0)
        saveActiveSends()
        activePollTasks[eventID]?.cancel()
        activePollTasks[eventID] = Task { [weak self] in
            await self?.pollActiveSend(eventID)
        }
    }

    private func updateActive(_ eventID: String, status: String,
                              members: [RoomSendMemberStatus]) {
        guard let index = activeSends.firstIndex(where: { $0.eventID == eventID }) else { return }
        activeSends[index].status = status
        if !members.isEmpty { activeSends[index].members = members }
        activeSends[index].updatedAt = Date()
        saveActiveSends()
    }

    private func removeActive(_ eventID: String) {
        activePollTasks[eventID]?.cancel()
        activePollTasks[eventID] = nil
        activeSends.removeAll { $0.eventID == eventID }
        saveActiveSends()
    }

    /// Follow an accepted send through bots-working → completed/partial; never re-sends it because
    /// a member failed. Bounded coalesced polling; stale/404 ends with an explicit unknown state.
    public func pollActiveSend(_ eventID: String) async {
        guard let lookup = statusLookup else { return }
        var transportMisses = 0
        for attempt in 0..<80 {
            if Task.isCancelled { return }
            do {
                let status = try await lookup(roomID, eventID)
                transportMisses = 0
                updateActive(eventID, status: status.status, members: status.members)
                if status.isTerminal {
                    // Keep the terminal row visible briefly so partial/completed is readable.
                    try? await Task.sleep(nanoseconds: 4_000_000_000)
                    removeActive(eventID)
                    return
                }
            } catch {
                let text = (error as? LocalizedError)?.errorDescription ?? String(describing: error)
                if text.lowercased().contains("404") || text.lowercased().contains("not found") {
                    removeActive(eventID)
                    return
                }
                transportMisses += 1
                if transportMisses >= 6 {
                    updateActive(eventID, status: "unknown", members: [])
                    return
                }
            }
            if attempt == 79 { updateActive(eventID, status: "unknown", members: []) }
            try? await Task.sleep(nanoseconds: 1_500_000_000)
        }
    }

    private func resumeActiveSends() {
        for send in activeSends where !send.isTerminal {
            activePollTasks[send.eventID]?.cancel()
            activePollTasks[send.eventID] = Task { [weak self] in
                await self?.pollActiveSend(send.eventID)
            }
        }
    }

    public func retryRejected(_ id: String) async {
        guard !sending, !readOnly,
              let index = outbox.firstIndex(where: { $0.id == id }),
              outbox[index].status == .rejected else { return }
        // A rejected retry starts from its immutable snapshot; any earlier receipt list is
        // re-derived so a partial upload is never submitted as a subset.
        outbox[index].attachmentIDs = []
        let item = outbox[index]
        outbox[index].status = .sending
        outbox[index].detail = nil
        saveOutbox()
        sending = true
        failure = nil
        do {
            try await submitSnapshot(item, eventID: id)
            uploadingNote = nil
            if let current = outbox.first(where: { $0.id == id }) { settle(current) }
            startTracking(id, text: item.text)
            sending = false
            tailSignal &+= 1
            await sync(reset: false)
        } catch {
            uploadingNote = nil
            sending = false
            let kind = RoomDeliveryClass.classify(error)
            if kind == .rejected, Self.looksDisbanded(error) { readOnly = true }
            if let idx = outbox.firstIndex(where: { $0.id == id }) {
                let uploadIncomplete = outbox[idx].attachmentIDs.count < item.attachmentFiles.count
                let rejected = kind == .rejected || uploadIncomplete
                outbox[idx].status = rejected ? .rejected : .ambiguous
                outbox[idx].detail = error.localizedDescription
            }
            saveOutbox()
            failure = error.localizedDescription
            await sync(reset: false)
        }
    }

    /// Reconcile an ambiguous submission by its event id in the host log. Never re-sends it.
    public func reconcile(_ id: String) async {
        guard let item = outbox.first(where: { $0.id == id }) else { return }
        if let statusLookup {
            do {
                let status = try await statusLookup(roomID, id)
                if status.accepted || status.seq > 0 {
                    settle(item)
                    failure = nil
                    await sync(reset: false)
                    return
                }
            } catch {
                // 404/not-found falls through to the exact-id log check (useful on older hosts).
                let text = (error as? LocalizedError)?.errorDescription ?? String(describing: error)
                if !text.lowercased().contains("404") && !text.lowercased().contains("not found") {
                    if let index = outbox.firstIndex(where: { $0.id == id }) {
                        outbox[index].detail = "Could not check status: \(error.localizedDescription)"
                    }
                    saveOutbox()
                    return
                }
            }
        }
        do {
            let page = try await loadPage(roomID, nil, nil, 200)
            let sorted = Self.sortedUnique(page.messages)
            mergeIncoming(sorted)
            remoteLatestSeq = max(remoteLatestSeq, page.latestSeq)
            if sorted.contains(where: { $0.eventID == id }) || messages.contains(where: { $0.eventID == id }) {
                settle(item)
                failure = nil
            } else if let index = outbox.firstIndex(where: { $0.id == id }) {
                outbox[index].detail = "Not in the latest log yet — the host may still be processing. No retry was sent."
            }
            saveOutbox()
            reconcileOutbox()
        } catch {
            if let index = outbox.firstIndex(where: { $0.id == id }) {
                outbox[index].detail = "Could not check status: \(error.localizedDescription)"
            }
            saveOutbox()
        }
    }

    public func recoverDraft(_ id: String) {
        guard let item = outbox.first(where: { $0.id == id }) else { return }
        // Recover files first from the immutable vault; if any snapshot bytes are gone, keep the
        // outbox row visible and block instead of pretending the draft is complete.
        var recovered: [RoomAttachment] = []
        for snapshot in item.attachmentFiles {
            if let live = pendingFiles.first(where: { $0.id == snapshot.id }) {
                recovered.append(live)
                continue
            }
            guard let data = snapshotData(for: snapshot) else {
                failure = "Could not recover \(snapshot.name): its staged bytes are missing or changed. The failed send is kept so nothing is silently lost."
                return
            }
            recovered.append(RoomAttachment(id: snapshot.id, name: snapshot.name,
                                            data: data, isImage: snapshot.isImage))
        }
        let newOnes = recovered.filter { candidate in !pendingFiles.contains(where: { $0.id == candidate.id }) }
        let existing = pendingFiles.reduce(0) { $0 + $1.data.count }
        let addedBytes = newOnes.reduce(0) { $0 + $1.data.count }
        guard pendingFiles.count + newOnes.count <= 4,
              existing + addedBytes <= 24 * 1024 * 1024 else {
            failure = "Recovering this draft would exceed the 4-file / 24 MB group limit; remove some files first."
            return
        }
        // Idempotent text merge: never duplicate the same snapshot line.
        let trimmedDraft = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedItem = item.text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmedDraft.isEmpty {
            draft = item.text
        } else if trimmedItem.isEmpty || trimmedDraft == trimmedItem
                    || draft.split(separator: "\n").contains(where: {
                        $0.trimmingCharacters(in: .whitespaces) == trimmedItem
                    }) {
            // already present
        } else {
            draft = draft + "\n" + item.text
        }
        for file in newOnes { pendingFiles.append(file) }
        outbox.removeAll { $0.id == id }
        saveOutbox()
        persistStaging()
    }

    public func deleteOutbox(_ id: String) {
        guard let item = outbox.first(where: { $0.id == id }), item.status != .sending else { return }
        outbox.removeAll { $0.id == id }
        saveOutbox()
        // Vault files referenced by the draft or other outbox rows stay; only orphaned snapshots go.
        persistStaging()
    }

    public func clearFailure() { failure = nil }

    private static func looksDisbanded(_ error: Error) -> Bool {
        let text = (error as? LocalizedError)?.errorDescription ?? String(describing: error)
        let lower = text.lowercased()
        return lower.contains("no such room") || lower.contains("disband") || lower.contains("404")
            || lower.contains("410")
    }

    private func reconcileOutbox() {
        guard !outbox.isEmpty else { return }
        let ids = Set(messages.map(\.eventID))
        let settled = outbox.filter { ($0.status == .ambiguous || $0.status == .rejected) && ids.contains($0.id) }
        for item in settled { settle(item) }
        if !settled.isEmpty {
            if let pending = outbox.first(where: { $0.status == .ambiguous || $0.status == .rejected }) {
                failure = pending.detail ?? "A previous message was not sent."
            } else {
                failure = nil
            }
            saveOutbox()
        }
    }
}
