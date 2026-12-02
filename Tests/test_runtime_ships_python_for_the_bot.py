"""The runtime image ships an interpreter for the bot, and none for the daemon.

An agent harness is expected to reach for a script — parse a CSV, call a library, automate something
— and an image with no interpreter turns that into "install one first" on every turn. Node has been
in the image since Codex and opencode arrived; `python3` joins it for the same reason.

What must stay true is the narrower rule: **nothing `duned` needs at runtime is a script.** That is
what `Tests/test_rust_first.py` enforces over this repository's own files, and it is what this guard
pins for the image: the interpreter is a package for the bot's toolbox, not a dependency of the
daemon, and the daemon's binary is still the only thing on its own path.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCKERFILE = ROOT / "deploy" / "docker" / "Dockerfile.full"


class TheBotHasAnInterpreterAndTheDaemonDoesNot(unittest.TestCase):
    def setUp(self) -> None:
        self.text = DOCKERFILE.read_text()

    def test_python_is_installed_in_the_runtime_stage(self) -> None:
        runtime = self.text.split("FROM alpine:3.22\n", 1)[-1]
        install = runtime.split("RUN apk add", 1)[1].split("\n\n", 1)[0]
        self.assertIn("python3", install, "the bot's toolbox has no interpreter")
        self.assertIn("py3-pip", install, "pip is what makes a library reachable at all")

    def test_the_reason_is_written_down(self) -> None:
        # A package that appears without a why gets deleted by the next person tightening the image.
        self.assertIn("for the **bot**, not for `duned`", self.text)

    def test_the_daemon_still_runs_one_binary(self) -> None:
        self.assertIn("COPY --from=build /out/duned /usr/local/bin/duned", self.text)
        # Nothing in the runtime stage may run python on duned's behalf.
        runtime = self.text.split("FROM alpine:3.22\n", 1)[-1]
        self.assertNotRegex(runtime, r"python3?\s+/|python3?\s+-m",
                            "the daemon's own path still calls an interpreter")

    def test_the_image_description_stopped_claiming_no_python(self) -> None:
        label = re.search(r'org\.opencontainers\.image\.description="(.+?)"', self.text, re.S)
        self.assertIsNotNone(label)
        assert label is not None
        self.assertNotIn("no Python", label.group(1),
                         "the label still says the image has no Python, and now it does")
        self.assertIn("python3 for the bot", label.group(1))


if __name__ == "__main__":
    unittest.main()
