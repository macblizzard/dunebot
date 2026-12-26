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
