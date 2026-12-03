"""Version and build are one number.

They used to differ by one — 0.1.731 shipped as build 732 — and the owner asked twice why a build
was numbered above its own version. Nothing in the tree said what the relationship was meant to be,
so the derivation drifted from the story.

Now they are the same number: `build_on_mac.sh 0.1.732` builds as 732, and the patch is the only
counter anyone bumps. An explicit second argument still wins, for a rebuild of the same version.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "Tools" / "release" / "build_on_mac.sh"


class TheBuildNumberFollowsTheVersion(unittest.TestCase):
    def setUp(self) -> None:
        self.text = SCRIPT.read_text()

    def test_the_second_argument_is_optional(self) -> None:
        self.assertNotIn('BUILD="${2:?', self.text,
                         "the build number is required again, so it can drift from the version")
        self.assertIn('BUILD="${2:-$PATCH}"', self.text,
                      "the build number is not the version's own patch")

    def test_the_build_is_never_above_the_version(self) -> None:
        # The old rule was patch + 1, which is exactly the confusion this pins shut.
        self.assertNotIn("PATCH + 1", self.text,
                         "the build is numbered above its version again")

    def test_the_patch_is_read_from_the_version(self) -> None:
        self.assertRegex(self.text, r'PATCH="\$\(printf .*awk -F\. ')
        # A version that does not end in a number must stop the build rather than produce a wrong one.
        self.assertIn('echo "version must end in a number', self.text)

    def test_both_platforms_get_the_same_pair(self) -> None:
        # One number for the Mac and the IPA, from the same variable: two sources would let the pair
        # disagree inside a single release.
        pairs = re.findall(r'MARKETING_VERSION="\$VERSION" CURRENT_PROJECT_VERSION="\$BUILD"', self.text)
        self.assertEqual(len(pairs), 2, "the Mac and iOS builds must both take the same version/build")

    def test_the_usage_line_matches(self) -> None:
        self.assertIn("build_on_mac.sh <version> [build]", self.text)

    def test_the_apps_do_not_print_a_second_number(self) -> None:
        """A header that says "0.1.732 (build 732)" answers a question nobody asked, twice."""
        for path in ("Apps/DuneMobile/Views/SettingsScreen.swift",
                     "Apps/DuneMobile/Views/UpdatePrompt.swift",
                     "Apps/DuneMac/Views/AboutSettingsTab.swift",
                     "Apps/DuneMac/Workspace/WorkspaceRoot.swift",
                     "Sources/DuneUI/ClientLogView.swift"):
            source = (ROOT / path).read_text(encoding="utf-8")
            self.assertNotIn("(build \\(", source, f"{path} prints the build beside the version")


if __name__ == "__main__":
    unittest.main()
