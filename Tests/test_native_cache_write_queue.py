"""Native persistence and hot-path diagnostic integration guards."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text()
QUEUE = (ROOT / "Sources/DuneAppKit/LatestCacheWriteQueue.swift").read_text()
LIVE = (ROOT / "Sources/DuneAppKit/LiveTurnStore.swift").read_text()


class NativeCacheWriteQueueTests(unittest.TestCase):
    def test_same_host_and_session_coalesce_and_discard_is_ordered(self):
        self.assertIn("pending[key] = work", QUEUE)
        self.assertIn("pending.removeValue(forKey: key)", QUEUE)
        self.assertIn("await next()", QUEUE)
        self.assertIn("CacheWriteKey(store: ObjectIdentifier(cache), session: id)", MODEL)
        self.assertIn("CacheWriteKey(store: ObjectIdentifier(cache), session: stored)", MODEL)
        self.assertNotIn("cacheWriteTask", MODEL)

    def test_reset_waits_for_older_writes_and_preserves_metadata_in_memory(self):
        reset = MODEL.split("public func resetCache()", 1)[1].split("// MARK:", 1)[0]
        self.assertLess(reset.index("await cacheWrites.flush()"), reset.index("await cache.reset()"))
        self.assertIn("guard !cacheBusy, let id", MODEL)
        remember = MODEL.split("private func remember(", 1)[1].split("private func cacheTranscriptSoon(", 1)[0]
        self.assertIn("presentation: entry.presentation", remember)
        self.assertIn("botMessage: entry.botMessage", remember)

    def test_diagnostic_only_labels_events_and_counts_publications(self):
        note = MODEL.split("private func noteWireEvent(", 1)[1].split("private static func wireEventLabel(", 1)[0]
        self.assertIn("Self.wireEventLabel(event)", note)
        self.assertNotIn("String(describing: event)", note)
        self.assertIn("recordLiveTextDelta(reasoning: true)", LIVE)
        self.assertIn("recordLiveTextPublication(reasoning: true)", LIVE)


if __name__ == "__main__":
    unittest.main()
