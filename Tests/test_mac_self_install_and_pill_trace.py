"""An update on the Mac installs itself, and the pill leaves a trace.

Two complaints, one file each:

* "upgrade only downloads the dmg now, but doesnt do an actual update" — the app opened the disk
  image in the browser and stopped. `SelfInstaller` downloads it, mounts it, stages the app, writes a
  swap script that runs after this process exits, and reopens the new build.
* "the model picker still shows just Model" — with no trace of why, every fix was a guess. The pill
  now logs the bot, the label, the provider and the reason to the system log.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
INSTALLER = ROOT / "Apps" / "DuneMac" / "Workspace" / "SelfInstaller.swift"
STORE = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"


class ADiskImageIsInstalledNotJustOpened(unittest.TestCase):
    def setUp(self) -> None:
        self.installer = INSTALLER.read_text()
        self.store = STORE.read_text()

    def test_the_update_action_installs_a_dmg(self) -> None:
        action = self.store.split("func installAvailableUpdate() {", 1)[1].split("\n    }", 1)[0]
        self.assertIn('url.pathExtension.lowercased() == "dmg"', action,
                      "the dmg path still just opens the file")
        self.assertIn("installer.install(dmg: url", action,
                      "the installer is not given the download")
        self.assertIn("NSWorkspace.shared.open(url)", action,
                      "a failed install must still fall back to the download")

    def test_the_swap_runs_after_this_process_exits(self) -> None:
        self.assertIn("while kill -0 \\(pid) 2>/dev/null; do sleep 0.2; done", self.installer,
                      "the swap would replace a running bundle")
        self.assertIn("mv \"\\(current.path)\" \"\\(current.path).old\"", self.installer)

    def test_the_swap_uses_ditto_and_clears_quarantine(self) -> None:
        self.assertIn('ditto "\\(staged.path)" "\\(current.path)"', self.installer,
                      "a plain copy can drop the signature and extended attributes")
        self.assertIn("xattr -dr com.apple.quarantine", self.installer,
                      "a reopened build keeps the download's quarantine flag and is blocked")

    def test_it_stages_beside_the_app_so_the_move_is_a_rename(self) -> None:
        self.assertIn("bundle.deletingLastPathComponent()", self.installer)

    def test_it_mounts_private_and_detaches(self) -> None:
        self.assertIn("-nobrowse", self.installer)
        self.assertIn('"detach", mount.path, "-force"', self.installer)


class ThePillLeavesATrace(unittest.TestCase):
    def setUp(self) -> None:
        self.text = MODEL.read_text()

    def test_a_logger_exists_for_the_pill(self) -> None:
        self.assertIn('Logger(subsystem: "dunebot.apps", category: "model-pill")', self.text)

    def test_every_answer_is_logged(self) -> None:
        load = self.text.split("private func loadModelLabel() async {", 1)[1]
        self.assertIn("Self.pillLog.info(\"pill:", load,
                      "the pill's answer is not in the log, so a failure has no trace")

    def test_a_refused_binding_is_logged_as_an_error(self) -> None:
        load = self.text.split("private func loadModelLabel() async {", 1)[1]
        self.assertIn("Self.pillLog.error(\"pill: binding read failed", load)


if __name__ == "__main__":
    unittest.main()
