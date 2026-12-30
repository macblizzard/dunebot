from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CTRL = (ROOT / "Apps/DuneMobile/Chat/ChatTranscriptController.swift").read_text(encoding="utf-8")
CHANGELOG = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")


class RowCrop865(unittest.TestCase):
    def test_row_host_does_not_inherit_safe_area_insets(self) -> None:
        block = CTRL[CTRL.index("final class ChatTranscriptCell"):CTRL.index("/// The row content is upright")]
        self.assertIn("controller.safeAreaRegions = []", block)
        self.assertIn("controller.view.insetsLayoutMarginsFromSafeArea = false", block)
        self.assertIn("controller.view.preservesSuperviewLayoutMargins = false", block)
        self.assertIn("controller.view.directionalLayoutMargins = .zero", block)
        self.assertIn("contentView.insetsLayoutMarginsFromSafeArea = false", block)
        self.assertIn("clipsToBounds = true", block)
        self.assertIn("headerHost.safeAreaRegions = []", CTRL)

    def test_changelog_marks_865(self) -> None:
        self.assertTrue(CHANGELOG.startswith("# Changelog\n\n## 0.1.865"))


if __name__ == "__main__":
    unittest.main()
