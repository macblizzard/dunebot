"""The product is Dunebot: the name every target shows, and the artwork both apps launch with.

This is the rename's contract, checked statically because there is no Swift toolchain on the machine
that writes it and no reason to spend two ten-minute builds to read a plist:

* the three app targets declare the product's display name, and it is `Dunebot` — the old name is gone
  from every display-name key, in `project.yml` and in any generated `Info.plist`;
* the bundle identifiers are byte-identical to the ones recorded below. A rename that moves an
  identifier is a different app: it loses its pairing records, its Keychain items, its sideload
  identity and its update feed;
* the surfaces that show the product's own name to a person — the About panel and its credits, the
  window title, the app menu's About item, the log headers, the reply banner and the Live Activity —
  say Dunebot, and no user-facing string in them still calls it Dunebot;
* the launch artwork both apps draw is the brand's own picture and is present in the catalog they
  compile.
"""

from __future__ import annotations

import json
import plistlib
import re
import unittest
from pathlib import Path

import yaml
from _daemon import DAEMON

ROOT = Path(__file__).resolve().parents[1]
PROJECT_YML = ROOT / "project.yml"
PROJECT_TEXT = PROJECT_YML.read_text(encoding="utf-8")
PROJECT = yaml.safe_load(PROJECT_TEXT)

SHARED = ROOT / "Apps" / "Shared" / "BrandAssets.xcassets"

# The three targets that produce something a user installs and sees.
APP_TARGETS = ("DuneMac", "DuneMobile", "DuneLiveActivity")

# Recorded from the tree at the moment of the rename (`brand/name`, off `main` at a9b57f4). These are
# the app's identity to iOS, macOS, sideloading sources, the Sparkle feed and every pairing record on
# every Mac; `dunebotd`, the target names and the module names are part of the same identity and stay.
BUNDLE_IDS = {
    "DuneMac": ".mac",
    "DuneMacUITests": ".mac.uitests",
    "DuneMobile": ".mobile",
    "DuneLiveActivity": ".mobile.liveActivity",
}

# Every file that shows the product's own name to a person. Kept as a list rather than a tree scan:
# the rest of the tree legitimately says "Dunebot" — module names, type names, the `dunebot://` scheme,
# the `Dunebot` application-support directory and the `dunebotd` binary — and none of that is a label.
DISPLAY_COPY = (
    "Apps/DuneMac/Views/AboutSettingsTab.swift",
    "Apps/DuneMac/DuneMacApp.swift",
    "Apps/DuneMac/Workspace/WorkspaceRoot.swift",
    "Apps/DuneMac/Conversation/ConversationHeader.swift",
    "Apps/DuneMac/Conversation/ConversationPane.swift",
    "Apps/DuneMac/Views/LocalComputerSettingsView.swift",
    "Apps/DuneMac/LocalComputer/ComputerPermissions.swift",
    "Apps/DuneMobile/Views/SettingsScreen.swift",
    "Apps/DuneMobile/App/ReplyNotifications.swift",
    "Apps/DuneLiveActivity/DuneTurnLiveActivity.swift",
    "Apps/DuneLiveActivity/DuneTurnAttributes.swift",
    "Sources/DuneUI/BootScreen.swift",
    "Sources/DuneUI/LaunchAtLoginStatus.swift",
    "Sources/DuneUI/WorkingStatus.swift",
    "Sources/DuneVoice/VoiceAudio.swift",
)

BOOT = (ROOT / "Sources/DuneUI/BootScreen.swift").read_text(encoding="utf-8")
CONVERSATION = (ROOT / "Apps/DuneMac/Conversation/ConversationPane.swift").read_text(encoding="utf-8")


def read(relative: str) -> str:
    return (ROOT / relative).read_text(encoding="utf-8")


def properties(target: str) -> dict:
    """The keys XcodeGen writes into the target's Info.plist."""
    return (PROJECT["targets"][target].get("info") or {}).get("properties") or {}


def settings(target: str) -> dict:
    return (PROJECT["targets"][target].get("settings") or {}).get("base") or {}


def string_literals(source: str) -> list[str]:
    """The double-quoted literals in real code — comment lines dropped first, so prose that names the
    old product in a doc comment is not mistaken for a label."""
    code = "\n".join(line for line in source.splitlines() if not line.lstrip().startswith("//"))
    return re.findall(r'"([^"\\]*(?:\\.[^"\\]*)*)"', code)


def imageset_names(source: str) -> set[str]:
    """The asset-catalog names a file draws — `Image("…")` without `systemName:`."""
    return set(re.findall(r'Image\("([A-Za-z0-9_-]+)"\)', source))


class EveryTargetIsCalledDunebot(unittest.TestCase):
    def test_the_three_app_targets_still_exist(self) -> None:
        for target in APP_TARGETS:
            self.assertIn(target, PROJECT["targets"], f"{target} is a target the rename must keep")

    def test_every_app_target_declares_the_display_name(self) -> None:
        for target in APP_TARGETS:
            self.assertIn("CFBundleDisplayName", properties(target),
                          f"{target} has no CFBundleDisplayName: the Finder, the Dock and iOS all "
                          f"fall back to a bundle identifier without one")

    def test_every_display_name_in_the_project_is_dunebot(self) -> None:
        for name, target in PROJECT["targets"].items():
            for key in ("CFBundleDisplayName", "CFBundleName"):
                value = properties(name).get(key)
                if value is None:
                    continue
                self.assertEqual(value, "Dunebot", f"{name}.{key} is {value!r}")

    def test_the_menu_bar_name_is_dunebot_too(self) -> None:
        # macOS reads CFBundleName for the app menu, so a target that sets only the display name keeps
        # the old word in the menu bar — which is exactly the mismatch this key was added for.
        for target in ("DuneMac", "DuneMobile"):
            self.assertEqual(properties(target).get("CFBundleName"), "Dunebot")

    def test_every_display_name_key_in_the_file_says_dunebot(self) -> None:
        values = [match.strip() for match in
                  re.findall(r"^\s*CFBundle(?:Display)?Name:\s*(.+)$", PROJECT_TEXT, re.M)]
        self.assertEqual(5, len(values), "both apps name the product twice; the widget extension once")
        self.assertEqual(["Dunebot"] * len(values), values,
                         "a display-name key that says anything else renames the app on screen")

    def test_no_info_plist_on_disk_contradicts_it(self) -> None:
        # `info.path` means XcodeGen generates these, so they are gitignored and usually absent; a
        # generated copy left behind by a local `xcodegen generate` is still the file the build reads.
        for path in sorted((ROOT / "Apps").glob("*/Info.plist")):
            with path.open("rb") as handle:
                plist = plistlib.load(handle)
            for key in ("CFBundleDisplayName", "CFBundleName"):
                if key in plist:
                    self.assertEqual(plist[key], "Dunebot", f"{path.relative_to(ROOT)} {key}")


class BundleIdentifiersKeepTheirShape(unittest.TestCase):
    def test_every_identifier_is_the_project_prefix_plus_the_recorded_suffix(self) -> None:
        """The identifier's *shape* is the contract; the prefix moves with the project's own setting.

        A target's id is `<bundleIdPrefix><suffix>`, so the suffix is what this pins: it is what the
        pairing records, the Keychain items, the sideload identity and the update feed were issued
        under, and it must not drift when anything else is renamed.
        """
        prefix = PROJECT["options"]["bundleIdPrefix"]
        found = {}
        for name in PROJECT["targets"]:
            identifier = settings(name).get("PRODUCT_BUNDLE_IDENTIFIER")
            if identifier is not None:
                found[name] = identifier
        self.assertEqual(sorted(found), sorted(BUNDLE_IDS))
        for name, suffix in BUNDLE_IDS.items():
            self.assertEqual(found[name], prefix + suffix,
                             f"{name}: the identifier must stay <bundleIdPrefix>+{suffix}")

    def test_the_targets_and_the_binary_keep_their_names(self) -> None:
        self.assertEqual(sorted(PROJECT["targets"]), sorted(BUNDLE_IDS))
        self.assertTrue((DAEMON).is_dir(), "the host binary is not part of the rename")
        self.assertTrue((ROOT / "Package.swift").is_file())
        self.assertIn("name: DuneApps", PROJECT_TEXT)


class TheProductNamesItselfDunebot(unittest.TestCase):
    def test_the_about_panel_is_the_new_name(self) -> None:
        about = read("Apps/DuneMac/Views/AboutSettingsTab.swift")
        self.assertIn('.applicationName: "Dunebot",', about)
        self.assertIn('"Dunebot — the Dunebot native client for macOS and iPhone."', about)
        self.assertIn('Text("Dunebot")', about)

    def test_the_window_title_and_the_menu_item_are_the_new_name(self) -> None:
        app = read("Apps/DuneMac/DuneMacApp.swift")
        self.assertIn('WindowGroup("Dunebot") {', app)
        self.assertIn('Button("About Dunebot") {', app)

    def test_the_log_headers_name_the_app_and_the_host_separately(self) -> None:
        # "Dunebot" is the app; "Dunebot" is the host it talks to. Both headers keep that split.
        mac = read("Apps/DuneMac/Views/AboutSettingsTab.swift")
        mac_root = read("Apps/DuneMac/Workspace/WorkspaceRoot.swift")
        phone = read("Apps/DuneMobile/Views/SettingsScreen.swift")
        for source in (mac, mac_root, phone):
            self.assertRegex(source, r'return "Dunebot \\\(AppVersion|return "Dunebot \\\(version')

    def test_the_reply_banner_is_the_new_name(self) -> None:
        self.assertIn('summary.title = "Dunebot"', read("Apps/DuneMobile/App/ReplyNotifications.swift"))

    def test_the_live_activity_is_the_new_name(self) -> None:
        card = read("Apps/DuneLiveActivity/DuneTurnLiveActivity.swift")
        attributes = read("Apps/DuneLiveActivity/DuneTurnAttributes.swift")
        self.assertIn('Text("Dunebot")', card)
        self.assertIn('return "Dunebot. \\(word). \\(botName)', card)
        self.assertIn('public static let fallbackName = "Dunebot"', attributes)

    def test_no_user_facing_string_in_those_files_still_says_dune(self) -> None:
        offenders = []
        for relative in DISPLAY_COPY:
            for literal in string_literals(read(relative)):
                # `\b` after the word: `DuneUI`, `DuneTurnAttributes` and `dunebot://` are names of
                # things, not the product's name. This only matches the product used as a word.
                if re.search(r"\bDune\b", literal):
                    offenders.append(f"{relative}: {literal!r}")
        self.assertEqual(offenders, [], "these user-facing strings still name the old product")


class TheLaunchArtworkExists(unittest.TestCase):
    """`Image(_:)` resolves through the app's catalog at run time; a missing name draws nothing."""

    def setUp(self) -> None:
        self.drawn = imageset_names(BOOT) | imageset_names(CONVERSATION)

    def test_the_launch_code_draws_the_splash_and_the_lockup(self) -> None:
        self.assertIn("DunebotSplash", imageset_names(BOOT))
        self.assertIn("DunebotLockup", imageset_names(BOOT))
        self.assertIn("DunebotLockup", imageset_names(CONVERSATION),
                      "the Mac's first-run state draws the lockup")

    def test_every_launch_image_is_in_the_catalog_the_apps_compile(self) -> None:
        self.assertGreaterEqual(len(self.drawn), 2)
        for name in sorted(self.drawn):
            directory = SHARED / f"{name}.imageset"
            self.assertTrue(directory.is_dir(), f"{name}.imageset is not in {SHARED.name}")
            contents = json.loads((directory / "Contents.json").read_text(encoding="utf-8"))
            listed = [image.get("filename") for image in contents["images"] if image.get("filename")]
            self.assertTrue(listed, f"{name}.imageset lists no image file")
            for filename in listed:
                self.assertTrue((directory / filename).is_file(), f"{name}.imageset is missing {filename}")

    def test_both_apps_compile_that_catalog(self) -> None:
        self.assertEqual(PROJECT_TEXT.count("Apps/Shared/BrandAssets.xcassets"), 2)


if __name__ == "__main__":
    unittest.main()
