"""The scanners excuse a canary by what it spells, not by where it sits.

Inline `#[cfg(test)]` modules under `duned/src` are not test paths, so a path-based allowlist
failed the build on every canary there. Excusing the matched value fixes that — but only if a
real-looking key in the same tree is still reported, including on a line that also carries a
canary. These cases pin both directions, for both scanners.
"""

from __future__ import annotations

import importlib.util
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCANNER = ROOT / "Tools" / "ci" / "secret_scan.sh"
HISTORY = ROOT / "Tools" / "ci" / "secret_scan_history.py"

CANARY_KEY = "sk-ant-0123456789abcdef"
# Assembled here on purpose: a literal would be a key-shaped string in the tree, and both scanners
# are right to refuse one. The suffix spells no dictionary word, has no digit run and no repeated
# character, so it reads as a live key to the scanner and is a canary only to this test.
REAL_KEY = "sk-ant-" + "9fK2mQ7pLx4VzT8bN3wR6yH1jD5sC0aE"


def history_scanner():
    spec = importlib.util.spec_from_file_location("secret_scan_history", HISTORY)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class TheWorkingTreeScanner(unittest.TestCase):
    """The shell scanner, run for real against a throwaway repository."""

    def setUp(self) -> None:
        self.dir = Path(tempfile.mkdtemp(prefix="secret-scan-"))
        (self.dir / "Tools" / "ci").mkdir(parents=True)
        shutil.copy2(SCANNER, self.dir / "Tools" / "ci" / "secret_scan.sh")
        subprocess.run(["git", "init", "-q"], cwd=self.dir, check=True, capture_output=True)

    def tearDown(self) -> None:
        shutil.rmtree(self.dir, ignore_errors=True)

    def scan(self, files: dict[str, str]) -> subprocess.CompletedProcess[str]:
        for name, text in files.items():
            path = self.dir / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        subprocess.run(["git", "add", "-A"], cwd=self.dir, check=True, capture_output=True)
        return subprocess.run(
            ["bash", "Tools/ci/secret_scan.sh"], cwd=self.dir, capture_output=True, text=True
        )

    def test_a_canary_outside_a_test_path_is_excused(self) -> None:
        done = self.scan({"duned/src/harness/credentials.rs": f'let key = "{CANARY_KEY}";\n'})
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("secret scan: clean", done.stdout)

    def test_a_real_looking_key_outside_a_test_path_is_reported(self) -> None:
        done = self.scan({"duned/src/harness/credentials.rs": f'let key = "{REAL_KEY}";\n'})
        self.assertEqual(done.returncode, 1, "a key that spells nothing must fail the scan")
        self.assertIn("OpenAI/Anthropic style key", done.stdout)
        self.assertIn("credentials.rs", done.stdout)

    def test_a_canary_on_a_line_does_not_excuse_a_real_key_on_it(self) -> None:
        line = f'let keys = ["{CANARY_KEY}", "{REAL_KEY}"];\n'
        done = self.scan({"duned/src/harness/credentials.rs": line})
        self.assertEqual(done.returncode, 1, "the allowlist is per value, not per line")
        self.assertIn("credentials.rs", done.stdout)


class TheHistoryScanner(unittest.TestCase):
    """`classify` decides what a blob is, so it is asked directly — no repository needed."""

    def test_a_canary_value_is_a_fixture_wherever_it_sits(self) -> None:
        verdict, reason = history_scanner().classify(
            "duned/src/harness/credentials.rs", CANARY_KEY.encode(), b""
        )
        self.assertEqual(verdict, "fixture", reason)

    def test_a_real_key_outside_a_test_path_is_a_finding(self) -> None:
        verdict, reason = history_scanner().classify("duned/src/main.rs", REAL_KEY.encode(), b"")
        self.assertEqual(verdict, "finding", reason)

    def test_a_real_key_inside_a_test_path_with_no_marker_is_a_finding(self) -> None:
        verdict, reason = history_scanner().classify("Tests/x_test.rs", REAL_KEY.encode(), b"")
        self.assertEqual(verdict, "finding", reason)


if __name__ == "__main__":
    unittest.main()
