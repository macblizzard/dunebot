"""The optional accessibility sidecar: offered by a flag, and honest in both directions.

The bot computer — an X screen, x11vnc, Chromium on CDP — is in the main image, so `--with-agent-desktop`
buys exactly one thing: the glibc sidecar that lets a bot address **native** apps through AT-SPI. That
makes two things worth pinning: that asking for it wires one token and no published port, and that not
asking for it *takes it away* rather than leaving a stale container behind.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INSTALLER = ROOT / "setup" / "install-container.sh"


class TheFlagWiresTheSidecar(unittest.TestCase):
    def setUp(self) -> None:
        self.text = INSTALLER.read_text()

    def test_the_flag_and_its_opposite_both_exist(self) -> None:
        self.assertIn("--with-agent-desktop)", self.text)
        self.assertIn("--without-agent-desktop)", self.text)

    def test_one_token_configures_both_ends(self) -> None:
        self.assertIn('DESKTOPD_TOKEN="$TOKEN"', self.text, "the sidecar would refuse every request")
        self.assertIn("-e DESKTOPD_TOKEN=$TOKEN", self.text, "the host would send no bearer")

    def test_the_token_survives_an_upgrade(self) -> None:
        self.assertIn("docker inspect \"$DESKTOP_NAME\"", self.text,
                      "a re-run would mint a new token and orphan the running sidecar's")

    def test_the_sidecar_publishes_no_port(self) -> None:
        marker = 'docker run -d --name "$DESKTOP_NAME"'
        start = self.text.index(marker)
        block = self.text[start : self.text.index('"$DESKTOP_IMAGE:$DESKTOP_TAG"', start)]
        self.assertNotIn(" -p ", block, "the accessibility sidecar must not be reachable from the network")

    def test_it_runs_on_the_shared_network_with_enough_shm(self) -> None:
        self.assertIn('--network "$NETWORK"', self.text)
        self.assertIn("--shm-size 1g", self.text, "Chromium's renderer crashes on the default 64 MB /dev/shm")

    def test_not_asking_for_it_removes_it(self) -> None:
        self.assertIn('say "Removing the sidecar $DESKTOP_NAME', self.text,
                      "a stale sidecar would keep a second Chromium and a token nobody uses")

    def test_uninstall_removes_it_too(self) -> None:
        uninstall = self.text[self.text.index("uninstall()") : self.text.index("need_root\n")]
        self.assertIn("$DESKTOP_NAME", uninstall)

    def test_a_local_image_is_not_pulled_again(self) -> None:
        self.assertIn('docker image inspect "$DESKTOP_IMAGE:$DESKTOP_TAG"', self.text)

    def test_the_output_names_how_to_change_your_mind(self) -> None:
        self.assertIn("sh -s -- --with-agent-desktop", self.text)
        self.assertIn("sh -s -- --without-agent-desktop", self.text)


if __name__ == "__main__":
    unittest.main()
