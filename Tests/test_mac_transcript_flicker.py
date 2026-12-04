"""A reply being written must not re-scroll the Mac's transcript once per chunk.

Reported: the desktop conversation visibly jumps and flickers while a long answer streams. The
log carried the same pair of numbers over and over — the clip's origin and the document's height,
both climbing — because the growth follower answered *every* height change with a jump that
re-measured the document between four passes. One reply arriving at tens of tokens a second is tens
of scroll corrections a second, and the reader sees the text move.

Three rules, each pinned here:

* **one follow in flight, and a chunk during one is swallowed** (`TranscriptTailFollow` in DuneKit,
  which the probe now owns instead of its own `followInFlight` flag and a four-pass loop);
* **the keeper never corrects for the row being written** — a hold armed while the reader was on the
  newest row is dropped, and a re-read during a turn does not arm one at all;
* **the rows above the new one keep their identity** — held by
  `Tests/DuneKitTests/TranscriptStreamingStabilityTests.swift`, which needs a Swift toolchain; this
  file at least asserts that test still exists.

Source-shape contracts, like `test_streaming_scroll_stability.py` (the phone's): there is no Swift
toolchain on this box, and whether the gesture *feels* still can only be confirmed on a Mac.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROBE = (ROOT / "Apps" / "DuneMac" / "Support" / "ScrollViewportProbe.swift").read_text(encoding="utf-8")
KEEPER = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptAnchorKeeper.swift").read_text(encoding="utf-8")
SCROLL = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptScroll.swift").read_text(encoding="utf-8")
TAIL = (ROOT / "Sources" / "DuneKit" / "TranscriptTailFollow.swift").read_text(encoding="utf-8")


def code(source: str) -> str:
    """The file with its `//` lines removed — the doc comments name the bug, so they must not match."""
    return "\n".join(line for line in source.splitlines() if not line.strip().startswith("//"))


def block(source: str, start: str, end: str) -> str:
    return source.split(start, 1)[1].split(end, 1)[0]


class TheFollowIsCoalesced(unittest.TestCase):
    def test_the_rule_is_a_tested_value(self) -> None:
        for token in ('public struct TranscriptTailFollow', 'public mutating func grew(to height: CGFloat) -> Bool',
                      'public mutating func followed(at height: CGFloat) -> Bool'):
            self.assertIn(token, TAIL)
        # `isFollowing` is the guard: a chunk that arrives while a jump runs is swallowed, not queued.
        grown = block(TAIL, "public mutating func grew(to height: CGFloat) -> Bool {", "\n    }")
        self.assertIn("if isFollowing {", grown)
        self.assertIn("catchUp = true", grown)

    def test_the_probe_owns_the_rule_rather_than_a_flag(self) -> None:
        self.assertIn("private var tailFollow = TranscriptTailFollow()", PROBE)
        self.assertNotIn("followInFlight", PROBE, "the flag was the previous, non-coalescing guard")

    def test_a_growing_transcript_is_jumped_once_not_four_times(self) -> None:
        growth = block(PROBE, "private func followGrowth() {", "\n        // MARK: Scrolling")
        self.assertIn("tailFollow.grew(to: height)", growth)
        self.assertIn("scrollToBottom(attempts: 1)", growth)
        self.assertNotIn("attempts: 4", growth,
                         "a follow re-measured the document four times per growth — the jump the reader saw")
        # An explicit jump (open, the return-to-latest button) keeps its retries: those are a
        # navigation, once, not a per-chunk correction.
        self.assertIn("scrollToBottom(attempts: 8)", PROBE)


class TheKeeperDoesNotCorrectTheRowBeingWritten(unittest.TestCase):
    def test_an_arm_taken_at_the_live_tail_is_dropped(self) -> None:
        # `atBottom` is read at arm time: the reader was looking at the newest row, so the growth
        # that follows is the reply's own and the follow owns it.
        self.assertIn("atBottom:", KEEPER)
        body = block(KEEPER, "private func contentChanged() {", "\n            // A new page")
        self.assertIn("guard !armed.atBottom else {", body)
        self.assertIn('hold.release(because: "the reader is at the live tail")', body)

    def test_a_reread_does_not_arm_while_a_turn_is_streaming(self) -> None:
        reread = block(SCROLL, ".onChange(of: model.transcriptReloads)", ".onChange(of: search.query)")
        self.assertIn("guard !model.isStreaming else { return }", reread,
                      "a re-read during a turn re-reads the row being written")
        self.assertIn("anchorHold.hold(pinnedToBottom: followsBottom", reread)


class TheRowIdentityIsHeldByATest(unittest.TestCase):
    def test_the_cache_identity_test_exists(self) -> None:
        path = ROOT / "Tests" / "DuneKitTests" / "TranscriptStreamingStabilityTests.swift"
        self.assertTrue(path.exists(), "the rows-above-keep-their-id pin lives with the cache it holds")
        source = path.read_text(encoding="utf-8")
        self.assertIn("func testAStreamedChunkDoesNotRekeyTheRowsAboveIt()", source)
        self.assertIn("func testAChunkWhileAFollowIsInFlightDoesNotAskForAnother()", source)


if __name__ == "__main__":
    unittest.main()
