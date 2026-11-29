"""The product is Dunebot at the bundle level: the name it installs under, and nothing of the old one.

This is the rename's contract, checked statically because there is no Swift toolchain on the machine
that writes it and no reason to spend two ten-minute builds to read a plist:

* **the bundle name.** `PRODUCT_NAME` is `Dunebot` in all three targets that produce something a
  person installs, so the app is `Dunebot.app`, its executable is `Contents/MacOS/Dunebot`, and the
  Dock, Finder and Force Quit all say Dunebot. `CFBundleDisplayName`/`CFBundleName` follow, for the
  Finder label and the menu bar;
* **the identity is the new product's own.** The bundle identifiers are `dev.dunebot.app.*`, recorded
  below, unique per target, and the extension's id is still prefixed by its app's — iOS refuses to
  embed an extension whose identifier is not;
* **no plist value carries the old name.** Every string XcodeGen writes into an `Info.plist` — the
  purpose strings a person is shown, the background-task identifier, the feed URL, the URL type — is
  scanned for `hermes`/`hermey` in any casing. The one exemption is the custom URL scheme, which is a
  cross-process identity rather than a label: the Rust host composes `hermey://bot/<id>` and the
  phone parses it, so it moves only when those two move with it, and a test here holds all three in
  step;
* **the project file names nothing old outside its identifiers.** Target names, module names, source
  paths and the `hermeyd` binary keep their names (they are the wire, the stores and the build graph,
  not labels), and every remaining occurrence in `project.yml` must sit in one of those positions;
* **the surfaces that show the product's own name to a person** — the About panel and its credits,
  the window title, the app menu's About item, the log headers, the reply banner and the Live Activity
  — say Dunebot, and no user-facing string in them still calls it Hermey;
* **the launch artwork** both apps draw is the brand's own picture and is present in the catalog they
  compile.
"""

from __future__ import annotations

import json
import plistlib
import re
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]
PROJECT_YML = ROOT / "project.yml"
PROJECT_TEXT = PROJECT_YML.read_text(encoding="utf-8")
PROJECT = yaml.safe_load(PROJECT_TEXT)

SHARED = ROOT / "Apps" / "Shared" / "BrandAssets.xcassets"

# The three targets that produce something a user installs and sees.
APP_TARGETS = ("HermesMac", "HermesMobile", "HermesLiveActivity")

# The new product's own identifiers. A fresh product, not a rename in place: these are what iOS, the
# pairing records, the Keychain items, the sideloading sources and the Sparkle feed key off, so they
# are recorded here and must not drift. The target names stay — they are build-graph names.
BUNDLE_IDS = {
    "HermesMac": "dev.dunebot.app.mac",
    "HermesMacUITests": "dev.dunebot.app.mac.uitests",
    "HermesMobile": "dev.dunebot.app.mobile",
    "HermesLiveActivity": "dev.dunebot.app.mobile.liveActivity",
}

IDENTIFIER_PREFIX = "dev.dunebot.app"

# The one place the old name is still functional rather than visible: the custom URL scheme. The
# host composes these URLs (`hermeyd/src/push.rs`) and the phone routes them
# (`Apps/HermesMobile/HermesMobileApp.swift`); neither file belongs to this change, so the scheme
# moves in one commit across all three or not at all. `TheURLSchemeIsTheSameInAllThree` enforces that.
URL_SCHEME_KEY = "CFBundleURLSchemes"
URL_SCHEME = "hermey"

# "Hermes" or "Hermey", any casing. Applied to values, never to identifiers.
OLD_NAME = re.compile(r"herm(?:es|ey)", re.IGNORECASE)

# A line in project.yml may legitimately mention an old-name *identifier*: a source path, a package
# product, a target name, a scheme's target list, or the live-activity compile condition. Anything
# else that says hermes/hermey is a label that was missed.
IDENTIFIER_CONTEXT = re.compile(
    r"""^\s*(?:-\s*)?(
            path|product|package|target|name|TEST_TARGET_NAME|SWIFT_ACTIVE_COMPILATION_CONDITIONS
        )\s*:                                   # a key whose value is a path, module or target
        |^\s*-?\s*(?:Hermes|Hermey)\w*\s*:\s*(?:all|\[.*\]|$)   # a target or scheme name, as a key
        |^\s*-\s*(?:Hermes|Hermey)\w*\s*$                      # a bare entry in a target list
    """,
    re.VERBOSE,
)

# Every file that shows the product's own name to a person. Kept as a list rather than a tree scan:
# the rest of the tree legitimately says "Hermey" — module names, type names, the `hermey://` scheme,
# the `Hermey` application-support directory and the `hermeyd` binary — and none of that is a label.
DISPLAY_COPY = (
    "Apps/HermesMac/Views/AboutSettingsTab.swift",
    "Apps/HermesMac/HermesMacApp.swift",
    "Apps/HermesMac/Workspace/WorkspaceRoot.swift",
    "Apps/HermesMac/Conversation/ConversationHeader.swift",
    "Apps/HermesMac/Conversation/ConversationPane.swift",
    "Apps/HermesMac/Views/LocalComputerSettingsView.swift",
    "Apps/HermesMac/LocalComputer/ComputerPermissions.swift",
    "Apps/HermesMobile/Views/SettingsScreen.swift",
    "Apps/HermesMobile/App/ReplyNotifications.swift",
    "Apps/HermesLiveActivity/HermeyTurnLiveActivity.swift",
    "Apps/HermesLiveActivity/HermeyTurnAttributes.swift",
    "Sources/HermeyUI/BootScreen.swift",
    "Sources/HermeyUI/LaunchAtLoginStatus.swift",
    "Sources/HermeyUI/WorkingStatus.swift",
    "Sources/HermesVoice/VoiceAudio.swift",
)

BOOT = (ROOT / "Sources/HermeyUI/BootScreen.swift").read_text(encoding="utf-8")
CONVERSATION = (ROOT / "Apps/HermesMac/Conversation/ConversationPane.swift").read_text(encoding="utf-8")


def read(relative: str) -> str:
    return (ROOT / relative).read_text(encoding="utf-8")


def properties(target: str) -> dict:
    """The keys XcodeGen writes into the target's Info.plist."""
    return (PROJECT["targets"][target].get("info") or {}).get("properties") or {}


def settings(target: str) -> dict:
    return (PROJECT["targets"][target].get("settings") or {}).get("base") or {}


def walk_strings(value, path: tuple[str, ...] = ()):
    """Every string in a plist-shaped value, with the key path that reaches it."""
    if isinstance(value, dict):
        for key, item in value.items():
            yield from walk_strings(item, path + (str(key),))
    elif isinstance(value, list):
        for index, item in enumerate(value):
            yield from walk_strings(item, path + (str(index),))
    elif isinstance(value, str):
        yield path, value


def is_url_scheme(path: tuple[str, ...], value: str) -> bool:
    return URL_SCHEME_KEY in path and value == URL_SCHEME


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
        for target in ("HermesMac", "HermesMobile"):
            self.assertEqual(properties(target).get("CFBundleName"), "Dunebot")

    def test_no_display_name_key_in_the_file_still_says_hermey(self) -> None:
        offenders = [line.strip() for line in PROJECT_TEXT.splitlines()
                     if re.match(r"\s*CFBundle(Display)?Name:\s*Hermey\b", line)]
        self.assertEqual(offenders, [], "these keys still carry the old product name")

    def test_the_product_name_is_dunebot_in_every_target(self) -> None:
        # `PRODUCT_NAME` is the bundle's *file* name — and the executable's. It is what Finder, the
        # Dock, Force Quit, the packaging scripts and the login item's path lookup all see.
        for target in APP_TARGETS:
            self.assertEqual(settings(target).get("PRODUCT_NAME"), "Dunebot",
                             f"{target}.PRODUCT_NAME is not Dunebot: the app would still install "
                             f"under the old name")

    def test_any_per_platform_product_name_is_dunebot_too(self) -> None:
        # XcodeGen allows `PRODUCT_NAME_OVERRIDES[config=…]`; if one is ever added it must agree, or
        # Release and Debug build differently named bundles.
        for name, target in PROJECT["targets"].items():
            base = settings(name)
            for key, value in base.items():
                if key.startswith("PRODUCT_NAME_OVERRIDES"):
                    for variant in str(value).split():
                        self.assertTrue(variant.endswith("=Dunebot") or variant == "Dunebot",
                                        f"{name}.{key} carries {variant!r}")

    def test_no_product_name_anywhere_in_the_file_is_the_old_one(self) -> None:
        offenders = [line.strip() for line in PROJECT_TEXT.splitlines()
                     if re.match(r"\s*PRODUCT_NAME(_OVERRIDES)?\s*:", line) and OLD_NAME.search(line)]
        self.assertEqual(offenders, [], "PRODUCT_NAME still carries the old product name")


class TheBundlesAreTheNewProductsOwn(unittest.TestCase):
    def test_the_recorded_identifiers_are_the_ones_in_the_project(self) -> None:
        found = {}
        for name in PROJECT["targets"]:
            identifier = settings(name).get("PRODUCT_BUNDLE_IDENTIFIER")
            if identifier is not None:
                found[name] = identifier
        self.assertEqual(found, BUNDLE_IDS,
                         "a fresh product ships under its own identifiers: this is what iOS, the "
                         "pairing records, the Keychain and the update feed key off")

    def test_every_identifier_is_unique(self) -> None:
        self.assertEqual(len(set(BUNDLE_IDS.values())), len(BUNDLE_IDS),
                         "two targets sharing an identifier is a build failure, not a style choice")

    def test_the_prefix_is_the_new_one(self) -> None:
        self.assertEqual(PROJECT["options"]["bundleIdPrefix"], IDENTIFIER_PREFIX)
        for target, identifier in BUNDLE_IDS.items():
            self.assertTrue(identifier.startswith(IDENTIFIER_PREFIX + "."), f"{target}: {identifier}")

    def test_no_identifier_in_the_project_still_uses_the_old_prefix(self) -> None:
        offenders = [line.strip() for line in PROJECT_TEXT.splitlines() if "dev.hermey" in line]
        self.assertEqual(offenders, [], "an old-prefix identifier is the previous product")

    def test_the_extension_is_still_prefixed_by_its_app(self) -> None:
        # iOS refuses to embed an extension whose bundle identifier is not prefixed by the app's;
        # the ids are new, so the relationship has to be re-checked, not assumed.
        self.assertTrue(BUNDLE_IDS["HermesLiveActivity"].startswith(BUNDLE_IDS["HermesMobile"] + "."),
                        "the widget extension's id must be prefixed by HermesMobile's")

    def test_the_targets_and_the_binary_keep_their_names(self) -> None:
        self.assertEqual(sorted(PROJECT["targets"]), sorted(BUNDLE_IDS))
        self.assertTrue((ROOT / "hermeyd").is_dir(), "the host binary is not part of the rename")
        self.assertTrue((ROOT / "Package.swift").is_file())
        self.assertIn("name: HermesApps", PROJECT_TEXT)


class NoBundleValueCarriesTheOldName(unittest.TestCase):
    """Every string that lands in an Info.plist, across all three targets."""

    def test_no_plist_value_in_the_project_names_the_old_product(self) -> None:
        offenders, exemptions = [], []
        for target in APP_TARGETS:
            for path, value in walk_strings(properties(target)):
                if not OLD_NAME.search(value):
                    continue
                if is_url_scheme(path, value):
                    exemptions.append((target, "/".join(path)))
                    continue
                offenders.append(f"{target}.{'/'.join(path)}: {value!r}")
        self.assertEqual(offenders, [],
                         "these plist values would ship the old product name to a user")
        # Exactly one exemption per target that declares a URL type — no more may accumulate.
        declaring = [t for t in APP_TARGETS if "CFBundleURLTypes" in properties(t)]
        self.assertEqual(len(exemptions), len(declaring),
                         f"the URL-scheme exemption grew: {exemptions}")

    def test_every_purpose_string_names_the_new_product_or_nothing(self) -> None:
        # These are the sentences macOS and iOS put in the permission sheet with the app's name on
        # it; one of them is the first thing a new user reads about the app.
        for target in APP_TARGETS:
            for key, value in properties(target).items():
                if not key.endswith("UsageDescription"):
                    continue
                self.assertIsNone(OLD_NAME.search(value), f"{target}.{key}: {value!r}")

    def test_the_microphone_sentence_names_dunebot(self) -> None:
        for target in ("HermesMac", "HermesMobile"):
            value = properties(target)["NSMicrophoneUsageDescription"]
            self.assertIn("Dunebot", value, f"{target} asks for the mic in the old product's name")

    def test_the_feed_url_is_the_new_products_feed(self) -> None:
        feed = properties("HermesMac")["SUFeedURL"]
        self.assertTrue(feed.startswith("https://"), feed)
        self.assertIsNone(OLD_NAME.search(feed), f"the update feed still points at the old name: {feed}")

    def test_the_background_task_identifier_belongs_to_the_new_bundle(self) -> None:
        # iOS refuses a refresh for an identifier the plist does not list, silently; the identifier
        # is derived from the app's bundle id and must move with it.
        identifiers = properties("HermesMobile")["BGTaskSchedulerPermittedIdentifiers"]
        self.assertTrue(identifiers)
        for identifier in identifiers:
            self.assertTrue(identifier.startswith(BUNDLE_IDS["HermesMobile"] + "."),
                            f"{identifier} is not under the app's bundle id")

    def test_no_info_plist_on_disk_contradicts_it(self) -> None:
        # `info.path` means XcodeGen generates these, so they are gitignored and usually absent; a
        # generated copy left behind by a local `xcodegen generate` is still the file the build reads.
        for path in sorted((ROOT / "Apps").glob("*/Info.plist")):
            with path.open("rb") as handle:
                plist = plistlib.load(handle)
            for key in ("CFBundleDisplayName", "CFBundleName"):
                if key in plist:
                    self.assertEqual(plist[key], "Dunebot", f"{path.relative_to(ROOT)} {key}")
            offenders = [f"{path.relative_to(ROOT)}.{'/'.join(keys)}: {value!r}"
                         for keys, value in walk_strings(plist)
                         if OLD_NAME.search(value) and not is_url_scheme(keys, value)]
            self.assertEqual(offenders, [], "a generated Info.plist still names the old product")


class TheProjectNamesNothingOldOutsideItsIdentifiers(unittest.TestCase):
    def test_every_old_name_in_the_project_file_is_an_identifier(self) -> None:
        offenders = []
        for number, line in enumerate(PROJECT_TEXT.splitlines(), start=1):
            if not OLD_NAME.search(line):
                continue
            stripped = line.lstrip()
            if stripped.startswith("#"):
                continue                      # prose that names a module or a directory
            if line.strip() == f"- {URL_SCHEME}":
                continue                      # the URL scheme, exempted and checked below
            if IDENTIFIER_CONTEXT.match(line):
                continue
            offenders.append(f"project.yml:{number}: {line.strip()}")
        self.assertEqual(offenders, [], "these lines put the old name in a label, not an identifier")

    def test_the_url_scheme_is_declared_exactly_twice(self) -> None:
        # Both apps declare it; anything else means a third, unaccounted-for scope was added.
        schemes = [line.strip() for line in PROJECT_TEXT.splitlines() if line.strip() == f"- {URL_SCHEME}"]
        self.assertEqual(len(schemes), PROJECT_TEXT.count(f"{URL_SCHEME_KEY}:"))
        self.assertEqual(PROJECT_TEXT.count(f"{URL_SCHEME_KEY}:"), 2)


class TheURLSchemeIsTheSameInAllThree(unittest.TestCase):
    """The one old-name token that is still functional: three processes have to agree on it."""

    def test_the_phone_routes_what_the_plist_declares(self) -> None:
        guards = re.findall(r'guard url\.scheme == "([^"]+)"',
                            read("Apps/HermesMobile/HermesMobileApp.swift"))
        self.assertTrue(guards, "the banner handler no longer checks a scheme")
        self.assertEqual(guards[0], URL_SCHEME)

    def test_the_host_composes_what_the_plist_declares(self) -> None:
        composed = re.findall(r'format!\("([a-z]+)://bot/\{profile\}"\)', read("hermeyd/src/push.rs"))
        self.assertTrue(composed, "the host no longer composes a banner URL")
        self.assertEqual(composed[0], URL_SCHEME)

    def test_the_declared_scheme_is_that_scheme(self) -> None:
        for target in ("HermesMac", "HermesMobile"):
            url_types = properties(target)["CFBundleURLTypes"]
            self.assertEqual(url_types[0]["CFBundleURLSchemes"], [URL_SCHEME], target)


class TheProductNamesItselfDunebot(unittest.TestCase):
    def test_the_about_panel_is_the_new_name(self) -> None:
        about = read("Apps/HermesMac/Views/AboutSettingsTab.swift")
        self.assertIn('.applicationName: "Dunebot",', about)
        self.assertIn('"Dunebot — the Hermes native client for macOS and iPhone."', about)
        self.assertIn('Text("Dunebot")', about)

    def test_the_window_title_and_the_menu_item_are_the_new_name(self) -> None:
        app = read("Apps/HermesMac/HermesMacApp.swift")
        self.assertIn('WindowGroup("Dunebot") {', app)
        self.assertIn('Button("About Dunebot") {', app)

    def test_the_log_headers_name_the_app_and_the_host_separately(self) -> None:
        # "Dunebot" is the app; "Hermes" is the host it talks to. Both headers keep that split.
        mac = read("Apps/HermesMac/Views/AboutSettingsTab.swift")
        mac_root = read("Apps/HermesMac/Workspace/WorkspaceRoot.swift")
        phone = read("Apps/HermesMobile/Views/SettingsScreen.swift")
        for source in (mac, mac_root, phone):
            self.assertRegex(source, r'return "Dunebot \\\(AppVersion|return "Dunebot \\\(version')

    def test_the_reply_banner_is_the_new_name(self) -> None:
        self.assertIn('summary.title = "Dunebot"', read("Apps/HermesMobile/App/ReplyNotifications.swift"))

    def test_the_live_activity_is_the_new_name(self) -> None:
        card = read("Apps/HermesLiveActivity/HermeyTurnLiveActivity.swift")
        attributes = read("Apps/HermesLiveActivity/HermeyTurnAttributes.swift")
        self.assertIn('Text("Dunebot")', card)
        self.assertIn('return "Dunebot. \\(word). \\(botName)', card)
        self.assertIn('public static let fallbackName = "Dunebot"', attributes)

    def test_no_user_facing_string_in_those_files_still_says_hermey(self) -> None:
        offenders = []
        for relative in DISPLAY_COPY:
            for literal in string_literals(read(relative)):
                # `\b` after the word: `HermeyUI`, `HermeyTurnAttributes` and `hermey://` are names of
                # things, not the product's name. This only matches the product used as a word.
                if re.search(r"\bHermey\b", literal):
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
