"""A share extension may exist only without an App Group: it hands off through dunebot://.

The first share sheet was removed because a third-party signing certificate cannot provision an
arbitrary App Group — the container was nil at runtime. This version keeps no group and no
credential: the extension opens Dunebot with the words staged as a draft, and the app does the
rest. The old bookkeeping names must stay gone, and no entitlement may creep back in.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = [
    *(ROOT / "Apps").rglob("*.swift"),
    *(ROOT / "Sources").rglob("*.swift"),
    *(ROOT / "Apps").rglob("Info.plist"),
]
GONE = ("ShareWiring", "ShareInboxReceiver", "ShareBotSnapshot", "ShareInboxStorage")


class ShareExtensionIsURLHandoffOnly(unittest.TestCase):
    def test_no_source_mentions_the_removed_share_bookkeeping(self) -> None:
        offenders = []
        for path in SOURCES:
            text = path.read_text(encoding="utf-8", errors="replace")
            for name in GONE:
                if name in text:
                    offenders.append(f"{path.relative_to(ROOT)}: {name}")
        self.assertEqual(offenders, [], "half-removed share code: " + ", ".join(offenders))

    def test_the_extension_exists_and_uses_no_app_group(self) -> None:
        self.assertTrue((ROOT / "Apps" / "DuneShareExtension" / "ShareViewController.swift").is_file())
        project = (ROOT / "project.yml").read_text(encoding="utf-8")
        self.assertIn("DuneShareExtension:", project)
        self.assertIn("com.apple.share-services", project)
        self.assertNotIn("application-groups", project)
        self.assertEqual(list((ROOT / "Apps").glob("*.entitlements")), [])
        self.assertEqual(list((ROOT / "Apps").rglob("DuneMobile.entitlements")), [])

    def test_the_extension_only_hands_off_a_deep_link(self) -> None:
        ext = (ROOT / "Apps" / "DuneShareExtension" / "ShareViewController.swift").read_text(encoding="utf-8")
        self.assertIn('comps.host = "share"', ext)
        self.assertNotIn("Keychain", ext)

    def test_the_live_activity_extension_is_still_declared(self) -> None:
        project = (ROOT / "project.yml").read_text(encoding="utf-8")
        self.assertIn("DuneLiveActivity:", project)
        self.assertIn("com.apple.widgetkit-extension", project)


if __name__ == "__main__":
    unittest.main()
