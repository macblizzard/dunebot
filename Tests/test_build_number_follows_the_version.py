"""The build number follows the version.

`CURRENT_PROJECT_VERSION` must be strictly greater than every build already shipped, and this project
ships one release per version — so the smallest legal number is the patch plus one. Typing it by hand
let it drift until the owner asked why 0.1.725 reported itself as build 726: nothing in the tree said
what the relationship was meant to be.

Now it is derived: `build_on_mac.sh 0.1.726` builds as 727 without anyone choosing a number, and an
explicit second argument still wins for a rebuild of the same version.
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
        self.assertIn('BUILD="${2:-$((PATCH + 1))}"', self.text,
                      "the build number is not derived from the version")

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


if __name__ == "__main__":
    unittest.main()
