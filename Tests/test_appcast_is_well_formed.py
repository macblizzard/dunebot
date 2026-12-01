"""The appcast a Mac app is told to read must be XML Sparkle can parse.

Sparkle's "An error occurred while parsing the update feed" is what an owner sees when the feed is
not well-formed. 0.1.721 shipped exactly that: the document's opening `<rss …>` tag had lost its
leading `<`, so every check — automatic or "Check for updates…" from the palette — ended in a dialog
that says nothing about the real fault.

The feed is generated, so the guard is on the generator: build a document and parse it.
"""

from __future__ import annotations

import sys
import unittest
import xml.etree.ElementTree as ElementTree
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "Tools" / "release"))

import publish_dist  # noqa: E402  (needs the path above)

ENTRY = {"version": "0.1.721", "buildVersion": "722", "date": "2026-12-01T18:54:37Z"}


class TheFeedSparkleReadsIsWellFormedXml(unittest.TestCase):
    def document(self) -> str:
        return publish_dist.appcast_document(
            ENTRY, "https://example.com/Dunebot-0.1.721.dmg", 24_304_644, "c2lnbmF0dXJl",
            "one change\ntwo changes", "https://example.com/tag")

    def test_it_parses(self) -> None:
        parsed = ElementTree.fromstring(self.document())
        self.assertEqual(parsed.tag, "rss")
        self.assertEqual(len(parsed.findall("./channel/item")), 1)

    def test_it_opens_with_an_rss_element(self) -> None:
        second = self.document().splitlines()[1]
        self.assertTrue(second.startswith("<rss "), second)
        self.assertTrue(second.endswith(">"), second)

    def test_the_enclosure_carries_the_signature_and_the_size(self) -> None:
        # Sparkle refuses an item with no `sparkle:edSignature`, and an install with no length.
        item = ElementTree.fromstring(self.document()).find("./channel/item")
        assert item is not None
        enclosure = item.find("enclosure")
        assert enclosure is not None
        self.assertEqual(enclosure.get("length"), "24304644")
        signature = enclosure.get("{http://www.andymatuschak.org/xml-namespaces/sparkle}edSignature")
        self.assertEqual(signature, "c2lnbmF0dXJl")

    def test_the_version_and_the_short_version_are_both_present(self) -> None:
        item = ElementTree.fromstring(self.document()).find("./channel/item")
        assert item is not None
        sparkle = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
        self.assertEqual(item.find(f"{sparkle}version").text, "722")
        self.assertEqual(item.find(f"{sparkle}shortVersionString").text, "0.1.721")


if __name__ == "__main__":
    unittest.main()
