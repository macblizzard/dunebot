import Foundation

/// One writer at a time, with at most the latest pending operation per destination. A replacement
/// moves to the back so the store's last-used order matches the newest enqueue, not an older write.
/// In-flight operations still finish before their replacements; this prevents stale overwrites.
@MainActor
final class LatestCacheWriteQueue<Key: Hashable> {
    private typealias Work = @MainActor () async -> Void
    private var pending: [Key: Work] = [:]
    private var order: [Key] = []
    private var task: Task<Void, Never>?

    func enqueue(_ key: Key, work: @escaping @MainActor () async -> Void) {
        if pending[key] != nil { order.removeAll { $0 == key } }
        pending[key] = work
        order.append(key)
        guard task == nil else { return }
        task = Task { [self] in
            defer { task = nil }
            while let key = order.first {
                order.removeFirst()
                if let next = pending.removeValue(forKey: key) { await next() }
            }
        }
    }

    func flush() async {
        await task?.value
    }
}
