import Foundation

/// A single exact-input projection memo. The caller owns this on its rendering executor; it is
/// intentionally not observable or Sendable. Keeping only the newest snapshot prevents a long
/// conversation or many streaming frames from accumulating in a render cache.
public final class TranscriptProjectionMemo<Key: Equatable, Value> {
    private var cached: (key: Key, value: Value)?

    public init() {}

    public func resolve(_ key: Key, build: () -> Value) -> (value: Value, hit: Bool) {
        if let cached, cached.key == key {
            return (cached.value, true)
        }
        let value = build()
        cached = (key, value)
        return (value, false)
    }
}

/// Exact per-row reuse across snapshots with the same render configuration. The caller recomputes
/// neighbour-dependent layout from the returned values, so insertion, deletion and reordering
/// cannot reuse an obsolete gap or corner. Only the newest visible rows are retained; no history
/// of old snapshots or removed rows accumulates. The limit bounds the extra cache, not the transcript.
public final class TranscriptRowProjectionMemo<Row: Identifiable & Equatable, Configuration: Equatable, Value> {
    private var configuration: Configuration?
    private var cached: [Row.ID: (row: Row, value: Value)] = [:]
    private let limit: Int

    public init(limit: Int = 12_000) { self.limit = max(0, limit) }

    public func resolve(_ rows: [Row], configuration: Configuration,
                        build: (Row) -> Value) -> (values: [Value], hits: Int, misses: Int) {
        let reuse = self.configuration.map { $0 == configuration } ?? false
        var next: [Row.ID: (row: Row, value: Value)] = [:]
        next.reserveCapacity(min(rows.count, limit))
        var values: [Value] = []
        values.reserveCapacity(rows.count)
        var hits = 0
        let retainedStart = max(0, rows.count - limit)
        for (index, row) in rows.enumerated() {
            let value: Value
            // Identity locates the candidate; exact equality (not a hash) decides whether it fits.
            if reuse, let previous = cached[row.id], previous.row == row {
                value = previous.value
                hits += 1
            } else {
                value = build(row)
            }
            values.append(value)
            if index >= retainedStart { next[row.id] = (row, value) }
        }
        cached = next
        self.configuration = configuration
        return (values, hits, rows.count - hits)
    }
}
