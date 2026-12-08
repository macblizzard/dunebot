"""The host's update feed has to be readable by a host with no credentials.

`duned` checks for a new build by reading a release feed anonymously. This repository is private, so
that read is a 404 and every host reports "there is no public release feed" — true, and useless. The
assets therefore live in the public releases repo, which is where the apps' feed already lives, and
three files have to agree on that: the daemon's two constants, the shell installer, and the tool that
puts the assets there.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
UPDATE = ROOT / "duned" / "src" / "update.rs"
INSTALL = ROOT / "setup" / "install.sh"
PUBLISH = ROOT / "Tools" / "release" / "publish_duned_assets.sh"


class TheFeedIsPublic(unittest.TestCase):
    def test_the_daemon_reads_the_public_repo(self) -> None:
        text = UPDATE.read_text()
        self.assertIn('api.github.com/repos/macblizzard/dunebot-releases/releases', text)
        self.assertIn('github.com/macblizzard/dunebot-releases/releases/download', text)

    def test_the_daemon_no_longer_points_at_the_private_repo(self) -> None:
        text = UPDATE.read_text()
        for line in text.splitlines():
            if "RELEASES_API" in line or "DOWNLOAD_BASE" in line:
                if line.startswith(("pub const", "///")) and "http" in line:
                    self.assertNotIn("macblizzard/dunebot/releases", line,
                                     f"a private feed would 404 an anonymous check: {line.strip()}")

    def test_the_installer_defaults_to_the_same_place(self) -> None:
        self.assertIn("REPO=${DUNE_REPO:-macblizzard/dunebot-releases}", INSTALL.read_text())

    def test_the_mirror_tool_verifies_before_it_claims_success(self) -> None:
        text = PUBLISH.read_text()
        self.assertIn("api.github.com/repos/$TARGET_REPO/releases", text,
                      "an upload is not a published asset; the public feed must be read back")
        self.assertIn("--clobber", text, "a re-run must be safe")

    def test_creating_a_host_release_preserves_the_latest_app_release(self) -> None:
        create = next(line for line in PUBLISH.read_text().splitlines()
                      if line.lstrip().startswith("gh release create "))
        self.assertIn("--latest=false", create)

    def test_the_mirror_uploads_every_asset_the_installer_asks_for(self) -> None:
        text = PUBLISH.read_text()
        for asset in ("duned-linux-x86_64", "duned-linux-aarch64", "duned-darwin-arm64",
                      "duned-darwin-x86_64", "dune-genui-plugin.tar.gz", "SHA256SUMS", "install.sh"):
            self.assertIn(asset, text, f"{asset} would be missing from the public release")


class TheFeedIsCheckedAgainstWhatShipped(unittest.TestCase):
    """A per-repository sync check compares a repository with itself and cannot see this drift.

    0.1.747 was released into `macblizzard/dunebot` while the feed devices read still offered
    0.1.746: both repositories were "in sync", every job was green, and the only wrong thing was the
    one nobody compared.
    """

    def test_the_nightly_run_compares_the_public_feed_with_the_release(self) -> None:
        workflow = (ROOT / ".github" / "workflows" / "store-sync.yml").read_text()
        self.assertIn("--feed-repo macblizzard/dunebot-releases", workflow)
        self.assertIn("--check", workflow)

    def test_the_check_reads_both_documents_a_device_reads(self) -> None:
        store = (ROOT / "Tools" / "release" / "sync_store.py").read_text()
        self.assertIn('parser.add_argument("--feed-repo"', store)
        feed = store.split("def verify_feed(", 1)[1]
        self.assertIn('"mac.json"', feed)
        self.assertIn('"altstore.json"', feed)
        self.assertIn("releases/latest/download/", feed)


if __name__ == "__main__":
    unittest.main()
