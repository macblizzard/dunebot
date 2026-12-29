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

    @Published public var draft: String {
        didSet { if draft != oldValue { saveDraft() } }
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
    private let outboxKey: String
    private let loadPage: (String, Int?, Int?, Int) async throws -> RoomPage
    private let loadOlderPage: ((String, Int) async throws -> RoomPage)?
    private let loadCached: (() async -> (page: RoomPage, savedAt: Date)?)?
    private let storeCache: ((RoomPage) async -> Void)?
    private let sendMessage: (String, String, String) async throws -> Void
    private let onLatestSeq: ((Int) -> Void)?
    private let onActivity: (() -> Void)?

    private var syncInFlight = false
    private var pendingReset = false
    private var generation = 0
    private var isActive = true
    private var restoredCache = false
    private var didInitialTail = false

    public init(roomID: String,
                scope: String,
                supportsAttachments: Bool,
                readOnly: Bool,
                load: @escaping (String, Int?, Int?, Int) async throws -> RoomPage,
                loadOlder: ((String, Int) async throws -> RoomPage)? = nil,
                loadCached: (() async -> (page: RoomPage, savedAt: Date)?)? = nil,
                storeCache: ((RoomPage) async -> Void)? = nil,
                send: @escaping (String, String, String) async throws -> Void,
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
        self.onLatestSeq = onLatestSeq
        self.onActivity = onActivity
        self.defaults = defaults
        self.draftKey = "dunebot.roomDraft.\(scope).\(roomID)"
        self.outboxKey = "dunebot.roomOutbox.\(scope).\(roomID)"
        self.draft = defaults.string(forKey: "dunebot.roomDraft.\(scope).\(roomID)") ?? ""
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

    // MARK: Run loop

    public func run() async {
        await restoreCacheIfNeeded()
        await sync(reset: true)
        while !Task.isCancelled {
            let nanos: UInt64 = isActive ? 2_000_000_000 : 15_000_000_000
            try? await Task.sleep(nanoseconds: nanos)
            if Task.isCancelled { return }
            await sync(reset: false)
        }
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
        while rounds < 60, !Task.isCancelled {
            let page = try await loadPage(roomID, cursor, nil, 200)
            guard gen == generation, !Task.isCancelled else { return }
            remoteLatestSeq = max(remoteLatestSeq, page.latestSeq)
            let incoming = page.messages.filter { $0.seq > cursor }.sorted { $0.seq < $1.seq }
            if incoming.isEmpty {
                if page.latestSeq > cursor {
                    syncGap = "Messages after #\(cursor) are not loaded yet; the host reports #\(page.latestSeq)."
                }
                break
            }
            if cursor > 0, incoming.first!.seq > cursor + 1 {
                syncGap = "Messages #\(cursor + 1)…#\(incoming.first!.seq - 1) are missing; they will not be skipped."
                break
            }
            let beforeCount = messages.count
            mergeIncoming(incoming)
            let newCursor = incoming.last!.seq
            if newCursor > deliveredSeq { deliveredSeq = newCursor }
            cursor = newCursor
            if messages.count > beforeCount, incoming.contains(where: { $0.isBot }) {
                addedBot = true
            }
            cachedAt = nil
            if page.latestSeq <= deliveredSeq { break }
            rounds += 1
        }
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
        guard !text.isEmpty else { return }
        let eventID = "ios-\(UUID().uuidString.lowercased())"
        let submittedDraft = draft
        let item = RoomOutboxItem(id: eventID, text: text, status: .sending)
        outbox.append(item)
        saveOutbox()
        sending = true
        failure = nil
        do {
            try await sendMessage(roomID, text, eventID)
            if draft == submittedDraft { draft = "" }
            outbox.removeAll { $0.id == eventID }
            saveOutbox()
            sending = false
            tailSignal &+= 1
            await sync(reset: false)
        } catch {
            sending = false
            let kind = RoomDeliveryClass.classify(error)
            if kind == .rejected, Self.looksDisbanded(error) { readOnly = true }
            if let index = outbox.firstIndex(where: { $0.id == eventID }) {
                outbox[index].status = kind == .rejected ? .rejected : .ambiguous
                outbox[index].detail = kind == .rejected
                    ? error.localizedDescription
                    : "Delivery is unconfirmed (\(error.localizedDescription)). It will not be resent automatically."
            }
            saveOutbox()
            failure = kind == .rejected
                ? error.localizedDescription
                : "Delivery unconfirmed — check status before retrying; nothing was resent."
            await sync(reset: false)
        }
    }

    public func retryRejected(_ id: String) async {
        guard !sending, !readOnly,
              let index = outbox.firstIndex(where: { $0.id == id }),
              outbox[index].status == .rejected else { return }
        let text = outbox[index].text
        outbox[index].status = .sending
        outbox[index].detail = nil
        saveOutbox()
        sending = true
        failure = nil
        do {
            try await sendMessage(roomID, text, id)
            if draft.trimmingCharacters(in: .whitespacesAndNewlines) == text { draft = "" }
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
        do {
            let page = try await loadPage(roomID, nil, nil, 200)
            let sorted = Self.sortedUnique(page.messages)
            mergeIncoming(sorted)
            remoteLatestSeq = max(remoteLatestSeq, page.latestSeq)
            if sorted.contains(where: { $0.eventID == id }) || messages.contains(where: { $0.eventID == id }) {
                if draft.trimmingCharacters(in: .whitespacesAndNewlines) == item.text { draft = "" }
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
        // Never overwrite what the person has typed meanwhile.
        if draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            draft = item.text
        } else {
            draft = draft + "\n" + item.text
        }
        outbox.removeAll { $0.id == id }
        saveOutbox()
    }

    public func deleteOutbox(_ id: String) {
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
                if draft.trimmingCharacters(in: .whitespacesAndNewlines) == item.text { draft = "" }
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
