import Foundation
import Combine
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
    }

    public func addPendingFile(_ file: RoomAttachment) {
        guard file.data.count <= 8 * 1024 * 1024 else { return }
        let existingBytes = pendingFiles.reduce(0) { $0 + $1.data.count }
        guard existingBytes + file.data.count <= 24 * 1024 * 1024 else { return }
        pendingFiles.append(file)
        persistDraftFiles()
    }

    public func removePendingFile(at index: Int) {
        guard pendingFiles.indices.contains(index) else { return }
        pendingFiles.remove(at: index)
        persistDraftFiles()
    }

    public func clearPendingFiles() {
        pendingFiles = []
        persistDraftFiles()
    }

    private func persistDraftFiles() {
        let dir = draftDirectory
        let fm = FileManager.default
        let existing = (defaults.data(forKey: filesKey)).flatMap {
            try? JSONDecoder().decode([StagedFileMeta].self, from: $0)
        } ?? []
        var meta: [StagedFileMeta] = []
        let snapshot = pendingFiles
        for (index, file) in snapshot.enumerated() {
            guard let id = existing.first(where: { $0.name == file.name && $0.isImage == file.isImage })?.id
                    ?? Optional("file-\(UUID().uuidString)") else { continue }
            let fileName = "\(id).bin"
            let url = dir.appendingPathComponent(fileName)
            do {
                try fm.createDirectory(at: dir, withIntermediateDirectories: true)
                try file.data.write(to: url, options: .atomic)
                try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
                meta.append(StagedFileMeta(id: id, name: file.name, isImage: file.isImage, fileName: fileName))
            } catch {
                // A staging-disk failure leaves the in-memory copy recoverable; surface it via the
                // upload path rather than silently dropping the file.
                _ = index
            }
        }
        // Remove files no longer referenced by this revision.
        let keep = Set(meta.map(\.fileName))
        if let urls = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) {
            for url in urls where url.pathExtension == "bin" && !keep.contains(url.lastPathComponent) {
                try? fm.removeItem(at: url)
            }
        }
        if meta.isEmpty {
            defaults.removeObject(forKey: filesKey)
        } else if let data = try? JSONEncoder().encode(meta) {
            defaults.set(data, forKey: filesKey)
        }
    }

    /// Public entry for tests/previews; `run()` calls this before the first sync.
    public func restoreStagedDraftFiles() async { await restoreDraftFilesIfNeeded() }

    private func restoreDraftFilesIfNeeded() async {
        guard !draftFilesRestored else { return }
        draftFilesRestored = true
        guard pendingFiles.isEmpty, let data = defaults.data(forKey: filesKey),
              let meta = try? JSONDecoder().decode([StagedFileMeta].self, from: data) else { return }
        let dir = draftDirectory
        let loaded: [RoomAttachment] = await Task.detached(priority: .utility) {
            meta.compactMap { item in
                guard let bytes = try? Data(contentsOf: dir.appendingPathComponent(item.fileName)),
                      bytes.count <= 24 * 1024 * 1024 else { return nil }
                return RoomAttachment(name: item.name, data: bytes, isImage: item.isImage)
            }
        }.value
        if pendingFiles.isEmpty { pendingFiles = loaded }
    }

    // MARK: Run loop

    public func run() async {
        await restoreDraftFilesIfNeeded()
        await restoreCacheIfNeeded()
        // Cached/live rows catch up from their delivered cursor; a bare room loads its tail.
        await sync(reset: messages.isEmpty)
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
        let eventID = "ios-\(UUID().uuidString.lowercased())"
        let submittedDraft = draft
        let submittedRevision = draftRevision
        let item = RoomOutboxItem(id: eventID, text: text, status: .sending,
                                  attachmentNames: files.map(\.name),
                                  draftRevision: submittedRevision)
        outbox.append(item)
        saveOutbox()
        sending = true
        failure = nil
        do {
            if files.isEmpty {
                try await sendMessage(roomID, text, eventID)
            } else {
                var ids: [String] = []
                for (index, file) in files.enumerated() {
                    uploadingNote = files.count > 1 ? "Uploading \(file.name) (\(index + 1)/\(files.count))…"
                        : "Uploading \(file.name)…"
                    guard file.data.count <= 8 * 1024 * 1024 else { throw RoomFailure.uploadTooLarge }
                    let mime = Self.attachmentMime(for: file)
                    guard let upload = uploadAttachment else { throw RoomFailure.unsupportedAttachments }
                    let receipt = try await upload(roomID, "\(eventID)-\(index)", file.name, mime, file.data)
                    ids.append(receipt.id)
                    if let idx = outbox.firstIndex(where: { $0.id == eventID }) {
                        outbox[idx].attachmentIDs = ids
                        saveOutbox()
                    }
                }
                uploadingNote = nil
                guard let sendFiles = sendWithAttachmentIDs else { throw RoomFailure.unsupportedAttachments }
                try await sendFiles(roomID, text, eventID, ids)
            }
            uploadingNote = nil
            if draftRevision == submittedRevision { draft = "" }
            if pendingFiles.count == files.count,
               zip(pendingFiles, files).allSatisfy({ $0.name == $1.name && $0.data == $1.data }) {
                clearPendingFiles()
            }
            outbox.removeAll { $0.id == eventID }
            saveOutbox()
            sending = false
            tailSignal &+= 1
            await sync(reset: false)
        } catch {
            uploadingNote = nil
            sending = false
            let kind = RoomDeliveryClass.classify(error)
            if let index = outbox.firstIndex(where: { $0.id == eventID }) {
                // An upload failure happens before acceptance; a send failure may be ambiguous.
                let rejected = kind == .rejected || outbox[index].attachmentIDs.count < files.count
                outbox[index].status = rejected ? .rejected : .ambiguous
                outbox[index].detail = rejected
                    ? error.localizedDescription
                    : "Delivery is unconfirmed (\(error.localizedDescription)). It will not be resent automatically."
            }
            saveOutbox()
            failure = kind == .rejected || files.count > 0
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

    /// Fetch and memoize an attachment's bytes for bubble previews/share. Cached in memory only
    /// for the open session; offline uncached files stay explicitly unavailable.
    public func loadAttachment(_ id: String) async {
        guard attachmentData[id] == nil, let downloadAttachment else { return }
        do {
            let data = try await downloadAttachment(roomID, id)
            attachmentData[id] = data
        } catch {
            failure = "Could not load \(id): \(error.localizedDescription)"
        }
    }

    public func retryRejected(_ id: String) async {
        guard !sending, !readOnly,
              let index = outbox.firstIndex(where: { $0.id == id }),
              outbox[index].status == .rejected else { return }
        let text = outbox[index].text
        let names = outbox[index].attachmentNames
        let revision = outbox[index].draftRevision
        outbox[index].status = .sending
        outbox[index].detail = nil
        saveOutbox()
        sending = true
        failure = nil
        do {
            if !names.isEmpty || !outbox[index].attachmentIDs.isEmpty {
                var ids = outbox[index].attachmentIDs
                if pendingFiles.count == names.count {
                    ids = []
                    for (offset, file) in pendingFiles.enumerated() {
                        uploadingNote = "Uploading \(file.name)…"
                        guard let upload = uploadAttachment else { throw RoomFailure.unsupportedAttachments }
                        let receipt = try await upload(roomID, "\(id)-\(offset)", file.name,
                                                       Self.attachmentMime(for: file), file.data)
                        ids.append(receipt.id)
                    }
                    uploadingNote = nil
                }
                guard !ids.isEmpty else { throw RoomFailure.emptyText }
                guard let sendFiles = sendWithAttachmentIDs else { throw RoomFailure.unsupportedAttachments }
                try await sendFiles(roomID, text, id, ids)
            } else {
                try await sendMessage(roomID, text, id)
            }
            if draftRevision == (revision ?? draftRevision) { draft = "" }
            if pendingFiles.count == names.count { clearPendingFiles() }
            outbox.removeAll { $0.id == id }
            saveOutbox()
            sending = false
            tailSignal &+= 1
            await sync(reset: false)
        } catch {
            sending = false
            let kind = RoomDeliveryClass.classify(error)
            if kind == .rejected, Self.looksDisbanded(error) { readOnly = true }
            if let index = outbox.firstIndex(where: { $0.id == id }) {
                outbox[index].status = kind == .rejected ? .rejected : .ambiguous
                outbox[index].detail = error.localizedDescription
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
                    if draftRevision == (item.draftRevision ?? draftRevision) { draft = "" }
                    if pendingFiles.count == item.attachmentNames.count { clearPendingFiles() }
                    outbox.removeAll { $0.id == id }
                    failure = nil
                    saveOutbox()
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
                if draftRevision == (item.draftRevision ?? draftRevision) { draft = "" }
                if pendingFiles.count == item.attachmentNames.count { clearPendingFiles() }
                outbox.removeAll { $0.id == id }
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
        // Idempotent: an identical snapshot already in the composer is linked, not appended twice.
        let trimmedDraft = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedItem = item.text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmedDraft.isEmpty {
            draft = item.text
        } else if trimmedItem.isEmpty || trimmedDraft == trimmedItem
                    || draft.split(separator: "\n").contains(where: {
                        $0.trimmingCharacters(in: .whitespaces) == trimmedItem
                    }) {
            // Already present; no duplicate copy.
        } else {
            draft = draft + "\n" + item.text
        }
        outbox.removeAll { $0.id == id }
        saveOutbox()
    }

    public func deleteOutbox(_ id: String) {
        guard let item = outbox.first(where: { $0.id == id }), item.status != .sending else { return }
        outbox.removeAll { $0.id == id }
        saveOutbox()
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
        var changed = false
        for item in outbox where item.status == .ambiguous || item.status == .rejected {
            if ids.contains(item.id) {
                if draftRevision == (item.draftRevision ?? draftRevision) { draft = "" }
                if pendingFiles.count == item.attachmentNames.count { clearPendingFiles() }
                outbox.removeAll { $0.id == item.id }
                changed = true
            }
        }
        if changed {
            if let pending = outbox.first(where: { $0.status == .ambiguous || $0.status == .rejected }) {
                failure = pending.detail ?? "A previous message was not sent."
            } else {
                failure = nil
            }
            saveOutbox()
        }
    }
}
