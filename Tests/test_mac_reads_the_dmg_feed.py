"""The Mac must read the feed whose URL is a disk image.

Both feeds are written by one publish from one measurement, but they name different artifacts:
`altstore.json` names the `.ipa` (what a sideloading app installs) and `mac.json` names the `.dmg`
(what macOS mounts and installs from). The check read `altstore.json` first on every platform, so a
Mac offered an update and then downloaded an `.ipa` — a file macOS cannot install — while the `.dmg`
sat one URL away.

This guard keeps the Mac's order right without a Mac in CI: it reads the one function that decides
the order.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECKER = ROOT / "Sources" / "DuneAppKit" / "Updates" / "UpdateChecker.swift"


class TheMacReadsItsOwnFeedFirst(unittest.TestCase):
    def setUp(self) -> None:
        self.text = CHECKER.read_text()

    def test_the_order_is_platform_ordered(self) -> None:
        # The macOS branch must name the Mac document before the phone one.
        mac = re.search(r"#if os\(macOS\)\s*\n\s*let ordered = \[(.*?)\]", self.text, re.S)
        self.assertIsNotNone(mac, "no macOS branch in feedURLs")
        assert mac is not None
        order = mac.group(1)
        self.assertLess(order.index("fallbackSourceURL"), order.index("sourceURL"),
                        "the Mac reads the phone's document first")
        self.assertIn("fallbackSourceURL", order)

    def test_the_phone_still_reads_its_own_first(self) -> None:
        other = re.search(r"#else\s*\n\s*let ordered = \[(.*?)\]", self.text, re.S)
        self.assertIsNotNone(other, "no non-macOS branch in feedURLs")
        assert other is not None
        order = other.group(1)
        self.assertLess(order.index("sourceURL"), order.index("fallbackSourceURL"),
                        "the phone no longer reads its own document first")

    def test_the_documents_still_name_their_own_artifacts(self) -> None:
        # The reason the order matters: one URL is a `.ipa`, the other a `.dmg`.
        self.assertRegex(self.text, r"mac\.json")
        self.assertRegex(self.text, r"altstore\.json")

    def test_the_publish_still_writes_both(self) -> None:
        publish = (ROOT / "Tools" / "release" / "publish_altstore.py").read_text()
        self.assertIn('"mac.json"', publish)
        self.assertIn("altstore.json", publish)


if __name__ == "__main__":
    unittest.main()
