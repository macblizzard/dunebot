"""The Mac app's update feed must be a URL that actually answers.

Sparkle reads `SUFeedURL` out of Info.plist, and that string used to name a GitHub Pages site
(`macblizzard.github.io/dunebot-downloads/appcast.xml`) that no longer exists. Every in-app update
check therefore ended in Sparkle's "Update Error! An error occurred in retrieving update information"
dialog, and no Mac build could update itself — the release page looked complete while the one URL the
app polls was a 404.

The rule: the feed is an asset of the release, published by `Tools/release/publish_altstore.py`, so
its URL is the `releases/latest/download/…` form that follows whatever build is newest.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

FEED = "https://github.com/macblizzard/dunebot-releases/releases/latest/download/appcast.xml"


class TheMacAppCanFindItsFeed(unittest.TestCase):
    def setUp(self) -> None:
        self.project = (ROOT / "project.yml").read_text()
        self.publish = (ROOT / "Tools/release/publish_altstore.py").read_text()

    def test_the_feed_url_is_the_release_asset(self) -> None:
        self.assertIn(f"SUFeedURL: {FEED}", self.project)

    def test_the_feed_is_not_a_pages_site(self) -> None:
        # A Pages host is fine when it exists, but it must not be the only copy again.
        self.assertNotIn("SUFeedURL: https://macblizzard.github.io/", self.project)

    def test_the_publish_uploads_the_appcast(self) -> None:
        # The URL above is only true because a publish puts `appcast.xml` on the release.
        self.assertIn('"appcast.xml"', self.publish)
        self.assertIn("appcast_document(", self.publish)

    def test_the_appcast_is_built_from_the_dmg_that_shipped(self) -> None:
        # A signature made from anything but the uploaded DMG is an update Sparkle rejects.
        self.assertIn("sparkle_signature(dmg)", self.publish)

    def test_the_public_key_is_declared(self) -> None:
        # Sparkle verifies the appcast's signature against `SUPublicEDKey`; an empty one is an
        # update dialog that can never succeed.
        match = re.search(r"SUPublicEDKey: (\S+)", self.project)
        self.assertIsNotNone(match, "no SUPublicEDKey in project.yml")
        assert match is not None
        self.assertGreaterEqual(len(match.group(1)), 40)


if __name__ == "__main__":
    unittest.main()
