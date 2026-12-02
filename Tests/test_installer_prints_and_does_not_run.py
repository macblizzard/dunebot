"""The installer prints commands; it must never run them.

The first version ended with an unquoted heredoc whose body said ``run `tailscale serve --bg 8788` ``.
A heredoc expands backticks and ``$(…)`` in its body, so the installer *executed* that line on the
machine that ran it — it repointed the tailnet's root proxy at a test container. Nothing in this
script's output is meant to run; the output has to be printed, not expanded.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
INSTALLER = ROOT / "setup" / "install-container.sh"


class TheInstallerOnlyPrintsCommands(unittest.TestCase):
    def setUp(self) -> None:
        self.text = INSTALLER.read_text()

    def test_no_unquoted_heredoc(self) -> None:
        # `<<EOF` expands its body; `<<'EOF'` does not. Neither is used now, and an unquoted one is
        # never acceptable here.
        self.assertNotRegex(self.text, r"<<-?[A-Z]+",
                            "an unquoted heredoc would expand commands written for the user")

    def test_backticks_only_appear_in_comments(self) -> None:
        for line in self.text.splitlines():
            stripped = line.lstrip()
            if stripped.startswith("#"):
                continue
            self.assertNotIn("`", line,
                             f"a backtick outside a comment would be executed: {line.strip()[:80]}")

    def test_the_output_is_printed_with_printf(self) -> None:
        self.assertIn("printf '\\nDunebot is running.", self.text,
                      "the summary must be printed, not expanded through a heredoc")
        self.assertIn('printf \'  On this machine      http://127.0.0.1:%s/app\\n\' "$PORT"', self.text)

    def test_it_still_tells_the_user_how_to_use_tailscale(self) -> None:
        self.assertIn("Run: tailscale serve --bg %s", self.text,
                      "the tailnet advice is still in the output, just printed")

    def test_it_still_waits_for_health_and_keeps_state(self) -> None:
        self.assertIn("/v1/health", self.text)
        self.assertIn("-v \"$VOLUME:/data\"", self.text,
                      "state must stay on a named volume, or an upgrade loses every bot")


if __name__ == "__main__":
    unittest.main()
