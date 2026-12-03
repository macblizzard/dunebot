"""The image bakes four harnesses, and each one has to stay current.

OpenCode, OhMyPi (`omp`), Codex and DeepSeek Harness (`dsh`) are pinned in
`deploy/docker/Dockerfile.full` (version + checksum, or the npm integrity hash a version pin
resolves to), which is right — an unpinned agent is an agent that changes under the owner. What is
not right is a pin nobody looks at: the harnesses ship weekly, and a bot that cannot reach a model
its agent has learned to speak to is a bug the owner feels first.

`Tools/release/check_harness_pins.py` asks upstream and prints the drift. This guard keeps the script
able to see every pin, so a rename in the Dockerfile fails here instead of silently reporting an
empty list.
"""

from __future__ import annotations

import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "Tools" / "release"))

import check_harness_pins  # noqa: E402  (needs the path above)


class EveryBakedHarnessHasACheckedPin(unittest.TestCase):
    def test_the_four_harnesses_are_pinned(self) -> None:
        pins = check_harness_pins.pinned()
        for arg in ("OPENCODE_VERSION", "OMP_VERSION", "CODEX_VERSION",
                    "CODEX_ACP_VERSION", "DSH_VERSION"):
            self.assertIn(arg, pins, f"{arg} is no longer an ARG in Dockerfile.full")

    def test_every_pin_is_a_version_and_not_a_placeholder(self) -> None:
        for arg, version in check_harness_pins.pinned().items():
            self.assertRegex(version, r"^\d+\.\d+", f"{arg}={version!r} is not a version")

    def test_each_harness_names_where_it_comes_from(self) -> None:
        # A pin with no source is a pin the checker cannot verify against upstream.
        for arg, (kind, target) in check_harness_pins.SOURCES.items():
            self.assertIn(kind, {"github", "npm"}, arg)
            self.assertTrue(target and "/" in target, f"{arg} has no upstream `{target}`")

    def test_a_version_newer_than_upstream_is_not_called_drift(self) -> None:
        # `2.4.3` against a published `1.19.6` means the Dockerfile follows a repo whose tags are not
        # upstream's; that is a thing to look at, never a missed upgrade.
        self.assertTrue(check_harness_pins._key("2.4.3") > check_harness_pins._key("1.19.6"))
        self.assertEqual(check_harness_pins._key("19.4.0"), (19, 4, 0))

    def test_the_dockerfile_downloads_from_the_repos_the_checker_watches(self) -> None:
        text = (ROOT / "deploy" / "docker" / "Dockerfile.full").read_text()
        for arg, (kind, target) in check_harness_pins.SOURCES.items():
            if kind != "github":
                continue
            self.assertIn(f"github.com/{target}/releases/download/", text,
                          f"{arg}: Dockerfile no longer downloads from {target}")
        self.assertIn("@openai/codex", text)
        # …and the checksum beside each pin is what makes the update safe.
        self.assertGreaterEqual(len(re.findall(r"SHA256", text)), 3)


if __name__ == "__main__":
    unittest.main()
