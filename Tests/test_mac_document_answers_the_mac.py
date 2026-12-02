"""`mac.json` must be able to answer a Mac's update check.

`update(in:)` tries both document shapes on the same bytes. `AltStoreDocument` is all-optional, so it
decodes `mac.json` without error — `apps` is just nil — and the checker returned that document's empty
answer instead of falling through. The Mac therefore read its own feed, found nothing, and ended up
offering the phone's `.ipa`, which is the bug the owner reported three times.

This guard reads the source, because the parse runs inside Swift and cannot be executed here: it pins
that the alt-store branch answers only when it found an entry, and that the `mac.json` branch follows.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CHECKER = ROOT / "Sources" / "DuneAppKit" / "Updates" / "UpdateChecker.swift"


class AnEmptyDocumentCannotAnswerForAMac(unittest.TestCase):
    def setUp(self) -> None:
        self.text = CHECKER.read_text()
        body = self.text.split("static func update(in data: Data) -> AvailableUpdate? {", 1)[1]
        self.body = body.split("\n    }", 1)[0]

    def test_the_altstore_branch_only_answers_with_an_entry(self) -> None:
        self.assertNotIn("            return newest\n",
                         self.body,
                         "an empty altstore parse still answers, so mac.json is never reached")
        self.assertIn("if let newest { return newest }", self.body,
                      "the altstore branch must fall through when it has nothing to offer")

    def test_the_mac_document_branch_is_still_reached(self) -> None:
        alt = self.body.index("AltStoreDocument")
        mac = self.body.index("MacDocument")
        self.assertLess(alt, mac, "both shapes are still tried, mac.json second")

    def test_the_mac_document_names_a_disk_image(self) -> None:
        self.assertIn("let text = document.url, let url = secureURL(text)", self.body)

    def test_the_mac_reads_its_own_feed_first(self) -> None:
        feeds = self.text.split("static var feedURLs: [URL] {", 1)[1]
        mac_branch = feeds.split("#if os(macOS)", 1)[1].split("#else", 1)[0]
        self.assertLess(mac_branch.index("fallbackSourceURL"), mac_branch.index("sourceURL"),
                        "the Mac reads the phone's document first again")


if __name__ == "__main__":
    unittest.main()
