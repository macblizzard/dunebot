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


/// Pair a row's exact content with its exact local render dependencies. Identity still locates
/// the cache candidate, but equality checks both; a same-ID edit, reaction or expansion cannot
/// reuse stale measurements. The outer projection memo keeps width/environment/generation global.
public struct TranscriptRowProjectionInput<Row: Identifiable & Equatable, Dependencies: Equatable>: Identifiable, Equatable {
    public let row: Row
    public let dependencies: Dependencies
    public var id: Row.ID { row.id }

    public init(row: Row, dependencies: Dependencies) {
        self.row = row
        self.dependencies = dependencies
    }
}

/// Index card-state keys (`card::<entry id>::<index>::<ref id>`) by their potential owning
/// transcript entry. Entry and reference IDs are opaque; either may itself contain "::".
/// Keep the conservative set of matching prefixes rather than splitting at the first separator.
/// A row's actual card key is therefore always represented, without rescanning all card states
/// for every transcript row.
public struct TranscriptCardStateIndex<State> {
    private let byEntryID: [String: [String: State]]

    public init(_ states: [String: State]) {
        var byEntryID: [String: [String: State]] = [:]
        let prefix = Array("card::".utf8)
        for (key, state) in states {
            // Separators are ASCII, so a byte scan also handles IDs starting/ending with
            // combining Unicode characters or an extra colon.
            let bytes = Array(key.utf8)
            guard bytes.count >= prefix.count + 2, bytes.starts(with: prefix) else { continue }
            for index in prefix.count..<(bytes.count - 1)
                where bytes[index] == 58 && bytes[index + 1] == 58 {
                let owner = String(decoding: bytes[prefix.count..<index], as: UTF8.self)
                byEntryID[owner, default: [:]][key] = state
            }
        }
        self.byEntryID = byEntryID
    }

    public func states(for entryID: String) -> [String: State] {
        byEntryID[entryID] ?? [:]
    }
}
