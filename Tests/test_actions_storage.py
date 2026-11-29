"""Actions storage is 500 MB on this plan, and caches plus artifacts share it.

The account hit 100% of that quota with 1.4 GB of DerivedData caches and 214 build artifacts going back
weeks. So the rule is not "no cache" but **no cache of a build tree**:

* the SwiftPM *cache* is allowed — tens of megabytes, and it saves the resolver a minute per run;
* DerivedData and `.build` are not: hundreds of megabytes each, per key;
* every uploaded artifact declares a short retention, because publishing happens minutes after the run.
"""
from __future__ import annotations

import re
import unittest

from _rename_gate import LAYERS_PENDING, layers_still_legacy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CI = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")


class OnlyTheSmallCache(unittest.TestCase):
    def test_every_cache_is_the_swiftpm_cache(self) -> None:
        # A build-tree cache is what filled the account once: 1.4 GB of DerivedData. The resolver's
        # own cache is the one directory here measured in tens of megabytes, so it is the only one
        # any cache step may name.
        blocks = CI.split("uses: actions/cache")[1:]
        self.assertTrue(blocks, "the workflow has no cache steps to check")
        for block in blocks:
            window = block[:400]
            self.assertIn("~/Library/Caches/org.swift.swiftpm", window,
                          "a cache step that is not the SwiftPM cache")
            self.assertNotIn("DerivedData", window)
            self.assertNotIn("build/dd", window)

    def test_the_reason_is_written_down(self) -> None:
        # So the next person does not 'helpfully' widen the cache and refill the account.
        self.assertIn("DerivedData", CI)
        self.assertIn("500 MB", CI)
        self.assertIn("tens of megabytes", CI)


class ArtifactsExpire(unittest.TestCase):
    def test_every_upload_declares_a_retention(self) -> None:
        lines = CI.splitlines()
        # Match the action by name, not by tag: the ref is a pinned commit now, and the rule being
        # protected is "every upload declares a short retention", not "the ref is literally @v4".
        starts = [index for index, line in enumerate(lines)
                  if re.search(r"uses:\s*actions/upload-artifact@", line)]
        self.assertTrue(starts, "the workflow has no artifact uploads to check")
        for start in starts:
            block = "\n".join(lines[start:start + 14])
            match = re.search(r"retention-days: (\d+)", block)
            self.assertIsNotNone(match, f"an upload without retention-days:\n{block}")
            assert match is not None
            self.assertLessEqual(int(match.group(1)), 7,
                                 "these artifacts are published within minutes, not kept for a quarter")

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_published_artifacts_are_the_only_ones(self) -> None:
        names = re.findall(r"name: (Dunebot-[\w.-]+)", CI)
        self.assertIn("Dunebot-macOS-unsigned", names)
        self.assertIn("Dunebot-unsigned-ipa", names)


class TheQuotaIsNotSpentOnLogs(unittest.TestCase):
    def test_retention_is_documented(self) -> None:
        # The repo-wide artifact+log retention is set with:
        #   gh api -X PUT repos/macblizzard/dunebot/actions/permissions/artifact-and-log-retention -F days=3
        # It cannot be asserted from the file, but the workflow must not contradict it.
        self.assertNotIn("retention-days: 90", CI)


if __name__ == "__main__":
    unittest.main()
