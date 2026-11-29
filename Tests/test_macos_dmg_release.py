"""The Mac app ships as a disk image.

A .dmg needs no notarization to be made, published or opened — notarization is a Gatekeeper
*ticket*, and an unsigned app inside a disk image argues with Gatekeeper exactly as much as the same
app inside a .zip. What a disk image buys is the install gesture: the window opens with Dunebot beside
an Applications shortcut, and installing is one drag.
"""
from __future__ import annotations

import re
import unittest

from _rename_gate import LAYERS_PENDING, layers_still_legacy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CI = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
PUBLISH = (ROOT / "Tools" / "release" / "publish_altstore.py").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


class TheJobBuildsIt(unittest.TestCase):
    def test_hdiutil_makes_a_compressed_image(self) -> None:
        self.assertIn("hdiutil create", CI)
        self.assertIn("-format UDZO", CI, "an uncompressed image is 30 MB of nothing")

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_window_holds_the_install_shortcut(self) -> None:
        self.assertIn("ln -s /Applications dist/dmg-root/Applications", CI,
                      "without the shortcut there is nothing to drag the app onto")
        self.assertIn("cp -R \"$APP\" dist/dmg-root/Dunebot.app", CI)

    def test_the_app_is_ad_hoc_signed_before_packaging(self) -> None:
        # A universal binary with no signature is not "untrusted", it is not executable on Apple
        # silicon: the kernel kills it and macOS calls the app damaged. xattr does not repair that.
        self.assertIn('codesign --force --sign - --timestamp=none "$APP"', CI)
        self.assertLess(CI.index("codesign --force --sign -"), CI.index("hdiutil create"),
                        "signing after packaging would sign nothing")

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_shipped_image_is_mounted_and_checked(self) -> None:
        self.assertIn('hdiutil attach dist/Dunebot-macOS-unsigned.dmg', CI,
                      "verify the artifact, not the build tree")
        self.assertIn('codesign --verify --strict --verbose=2 "$MNT/Dunebot.app"', CI)
        self.assertIn('test -L "$MNT/Applications"', CI,
                      "the drag target is the whole point of the image")

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_image_is_verified_before_it_is_published(self) -> None:
        self.assertIn("hdiutil verify dist/Dunebot-macOS-unsigned.dmg", CI,
                      "a truncated image mounts as 'no mountable file systems' for the user, not for us")

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_only_the_image_is_published(self) -> None:
        block = CI.split("name: Dunebot-macOS-unsigned", 1)[1].split("if-no-files-found", 1)[0]
        self.assertIn("dist/Dunebot-macOS-unsigned.dmg", block)
        self.assertNotIn(".zip", block, "the zip was a wrapper around the same .app; one artifact is enough")
        self.assertNotIn("ditto -c -k", CI, "the zip step is gone, not merely unlisted")


class TheDownloadDoesNotStall(unittest.TestCase):
    def test_the_publisher_can_push_to_a_pages_repo(self) -> None:
        # GitHub's release CDN stalls mid-download on some networks; the image is also published to a
        # Pages repo whose URL is a plain 200 with a Content-Length and no redirect.
        self.assertIn('parser.add_argument("--downloads-repo"', PUBLISH)
        self.assertIn("def push_to_downloads_repo(", PUBLISH)

    def test_the_pages_push_replaces_history(self) -> None:
        self.assertIn('"push", "-q", "-f"', PUBLISH,
                      "a fresh single commit each release, or the repo gains 7 MB per version")

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_docs_name_the_direct_url(self) -> None:
        # The page, not one hardcoded filename: the publish writes the versioned name beside the
        # stable alias, so the docs send people to the listing that always shows both.
        self.assertIn("macblizzard.github.io/dunebot-downloads/", DOCS)
        self.assertIn("Dunebot-macOS-<version>.dmg", DOCS,
                      "the filename tells the person which build they downloaded")
        self.assertIn("Dunebot-macOS-unsigned.dmg", DOCS,
                      "the stable alias is still explained, for links already in circulation")


class TheReleaseCarriesIt(unittest.TestCase):
    def test_the_publisher_takes_a_dmg(self) -> None:
        self.assertIn('parser.add_argument("--mac-dmg"', PUBLISH)

    def test_the_publisher_knows_one_mac_artifact(self) -> None:
        self.assertIn("--mac-dmg", PUBLISH)
        self.assertNotIn("--mac-zip", PUBLISH, "two Mac artifacts was the old contract; one is the new")
        self.assertNotIn("mac_zip", PUBLISH)

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_mirror_gets_a_versioned_name_and_a_stable_alias(self) -> None:
        # The disk image used to keep one filename forever, which is how a fresh Mac install ran a
        # build from hours earlier. The mirror is published by `publish_dist`, which writes the
        # versioned name and keeps the old stable name as a byte-identical alias for links already
        # in the wild.
        dist = (ROOT / "Tools" / "release" / "publish_dist.py").read_text()
        self.assertIn('dmg_name = f"Dunebot-macOS-{version}.dmg"', dist)
        self.assertIn('STABLE_DMG_ALIAS = "Dunebot-macOS-unsigned.dmg"', dist)
        self.assertIn("stage(dmg, directory, STABLE_DMG_ALIAS)", dist)


class TheDocsSaySo(unittest.TestCase):
    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_mac_instructions_lead_with_the_image(self) -> None:
        self.assertIn("Dunebot-macOS-unsigned.dmg", DOCS)

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_quarantine_command_is_written_out(self) -> None:
        # An unsigned app that will not open is the first thing a Mac user hits; the command that
        # fixes it is one line, and it belongs in the instructions rather than in a support thread.
        self.assertIn("xattr -dr com.apple.quarantine /Applications/Dunebot.app", DOCS)
        self.assertIn("right-click", DOCS.lower(), "the GUI route is offered too, for people who prefer it")


if __name__ == "__main__":
    unittest.main()
