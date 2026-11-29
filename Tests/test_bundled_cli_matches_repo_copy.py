"""The CLI dunebotd installs into every bot must be the CLI this repo ships.

They drifted once already: `Tools/local_computer.py` gained local-bearer support (dunebotd's 8788 +
`<state>/local.token`) while the copy bundled inside dunebotd stayed on the old unauthenticated program. A
bot installed from that bundle would get a CLI that cannot talk to the service that installed it — a silent
401 rather than a broken build.
"""

from __future__ import annotations

import pathlib
import unittest

from _rename_gate import LAYERS_PENDING, layers_still_legacy
from _daemon import DAEMON

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPO_CLI = ROOT / "Tools" / "local_computer.py"
BUNDLED_CLI = DAEMON / "assets" / "agent-skills" / "bin" / "local_computer.py"


class BundledCliMatchesRepoCopy(unittest.TestCase):
    def test_the_bundled_cli_is_byte_identical_to_the_repo_copy(self):
        self.assertTrue(BUNDLED_CLI.exists(), "dunebotd no longer bundles the local-computer CLI")
        self.assertEqual(
            REPO_CLI.read_bytes(),
            BUNDLED_CLI.read_bytes(),
            "Tools/local_computer.py and the copy bundled in dunebotd have drifted — copy the repo "
            "version over the bundled one so installed bots get the same program",
        )

    @unittest.skipIf(layers_still_legacy(), LAYERS_PENDING)
    def test_the_bundled_cli_knows_the_local_bearer(self):
        text = BUNDLED_CLI.read_text(encoding="utf-8")
        for needle in ("DUNEBOTD_LOCAL_TOKEN", "DUNEBOTD_LOCAL_TOKEN_FILE", "8788"):
            self.assertIn(needle, text, f"the bundled CLI lost {needle} — it cannot authenticate")


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
