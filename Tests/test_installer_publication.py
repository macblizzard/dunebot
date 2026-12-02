"""The published installer is checked against the tree, not assumed.

`https://dunebot.app/install` is a copy of `setup/install-container.sh`, served by a small nginx on
cloudhome. Nothing pulls it, so it goes stale the moment the script changes — and a stale installer is
worse than a missing one: it advertises flags and addresses that no longer exist.

`Tools/release/publish_installer.sh` uploads it and then *fetches the public URL back* and compares it
byte for byte, so the person publishing is told, not reassured. These guards pin that behaviour and
the address the script advertises.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PUBLISH = ROOT / "Tools" / "release" / "publish_installer.sh"
INSTALLER = ROOT / "setup" / "install-container.sh"


class PublishingTheInstallerIsVerified(unittest.TestCase):
    def setUp(self) -> None:
        self.publish = PUBLISH.read_text()
        self.installer = INSTALLER.read_text()

    def test_the_publisher_fetches_the_url_back(self) -> None:
        self.assertIn('curl -fsSL -m 30 "$URL"', self.publish,
                      "the upload is not read back, so a stale copy would go unnoticed")

    def test_it_compares_bytes_not_lengths(self) -> None:
        self.assertIn('[ "$served" != "$(cat "$SOURCE")" ]', self.publish)

    def test_it_refuses_an_invalid_script(self) -> None:
        self.assertIn("sh -n \"$SOURCE\"", self.publish,
                      "a shell syntax error would be published and only seen by the user")

    def test_it_targets_the_address_the_script_advertises(self) -> None:
        self.assertIn("https://dunebot.app/install", self.publish)
        self.assertIn("curl -fsSL https://dunebot.app/install | sh", self.installer,
                      "the installer no longer advertises the address the publisher fills")

    def test_the_installer_still_prints_how_to_upgrade(self) -> None:
        self.assertIn("curl -fsSL https://dunebot.app/install | sh", self.installer)


if __name__ == "__main__":
    unittest.main()
