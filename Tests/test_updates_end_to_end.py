"""The update check, end to end: the published document in, an offer out.

Two owner reports on 0.1.715, both apps: *"search for update and auto update notification nothing
works"*. The facts that were checkable from outside the app:

* `.../releases/latest/download/altstore.json` and `.../mac.json` both answer **200** and name
  `0.1.715` / build `716`;
* the shipped IPA and the shipped DMG both carry `CFBundleVersion 716`;
* the macOS bundle's `SUFeedURL` is `https://macblizzard.github.io/dunebot-downloads/appcast.xml`,
  which answers **404** — that Pages site does not exist.

So the mobile checker is right and simply has nothing newer to offer, and the Mac's Sparkle path can
never report at all. These tests pin both halves.

## Why the document is checked in

`fixtures/updates/altstore-0.1.715.json` is the exact byte-for-byte document that was live on
2026-12-01, captured by `curl`. CI has no network, so the fixture is what the decode is proved
against; `test_the_live_document_still_decodes` re-fetches the same URL when a network is present and
proves the fixture has not drifted from the shape the app is given. A feed that moves forward is not a
failure: the live test only requires that the document still decodes and is at least as new.

The decoder below is a line-by-line mirror of `UpdateChecker.update(in:)` and `settle(_:installed:
manual:)`. `ThePythonMirrorMatchesTheSwiftStruct` is what keeps the two honest: every JSON key this
file reads has to be declared by the Swift struct it claims to mirror.
"""

from __future__ import annotations

import json
import re
import unittest
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CHECKER = ROOT / "Sources" / "DuneAppKit" / "Updates" / "UpdateChecker.swift"
MAC_APP = ROOT / "Apps" / "DuneMac" / "DuneMacApp.swift"
MAC_STORE = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift"
MAC_SIDEBAR = ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift"
IOS_APP = ROOT / "Apps" / "DuneMobile" / "DuneMobileApp.swift"
IOS_BANNER = ROOT / "Apps" / "DuneMobile" / "Views" / "UpdateBanner.swift"
IOS_SETTINGS = ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift"
FIXTURES = ROOT / "fixtures" / "updates"
ALTSTORE_FIXTURE = FIXTURES / "altstore-0.1.715.json"
MAC_FIXTURE = FIXTURES / "mac-0.1.715.json"

LIVE_ALTSTORE = "https://github.com/macblizzard/dunebot-releases/releases/latest/download/altstore.json"
LIVE_MAC = "https://github.com/macblizzard/dunebot-releases/releases/latest/download/mac.json"

CHECKER_SOURCE = CHECKER.read_text(encoding="utf-8")


# --------------------------------------------------------------------------------------------
# The mirror of `UpdateChecker.update(in:)`
# --------------------------------------------------------------------------------------------

def _build(value):
    """`BuildNumber`: a JSON string or a number, nil when neither parses. Zero is *not* a build."""
    if isinstance(value, str):
        try:
            number = int(value.strip())
        except ValueError:
            return None
    elif isinstance(value, int) and not isinstance(value, bool):
        number = value
    else:
        return None
    return number if number > 0 else None


def _https(text):
    """`secureURL`: only an absolute https URL with a host survives."""
    if not isinstance(text, str):
        return None
    trimmed = text.strip()
    return trimmed if trimmed.startswith("https://") and len(trimmed) > len("https://") else None


def decode_altstore(document: dict) -> dict | None:
    """The newest entry the AltStore document advertises, or None.

    Mirrors the `#if os(iOS)` branch: an entry this platform can install wins over a newer one it
    cannot, and only a document with no installable entry at all falls back to the newest.
    """
    entries = []
    for app in document.get("apps") or []:
        for version in app.get("versions") or []:
            build = _build(version.get("buildVersion"))
            url = _https(version.get("downloadURL"))
            name = version.get("version")
            if build is None or not name or url is None:
                continue
            entries.append({
                "version": name,
                "build": build,
                "url": url,
                "size": version.get("size") or 0,
                "sha256": version.get("sha256") or "",
                "notes": version.get("localizedDescription") or "",
            })
    if not entries:
        return None
    installable = [entry for entry in entries if entry["url"].lower().endswith(".ipa")]
    pool = installable or entries
    return max(pool, key=lambda entry: entry["build"])


def decode_mac(document: dict) -> dict | None:
    """`mac.json`: one object, `{version, build, size, sha256, url, notes}`."""
    build = _build(document.get("build"))
    url = _https(document.get("url"))
    name = document.get("version")
    if build is None or not name or url is None:
        return None
    return {
        "version": name,
        "build": build,
        "url": url,
        "size": document.get("size") or 0,
        "sha256": document.get("sha256") or "",
        "notes": document.get("notes") or "",
    }


def settle(found: dict | None, installed: int, manual: bool = False,
           skipped: int | None = None) -> tuple[str, dict | None]:
    """The decision half: `(outcome, offer)`.

    The only refusals are the document's own build against the running one, and an unsolicited
    check against a build the user explicitly said "not now" to. Nothing stored can refuse a real
    release.
    """
    if found is None:
        return "unreachable", None
    if found["build"] <= installed:
        return "upToDate", None
    if not manual and skipped is not None and found["build"] == skipped:
        # The card is suppressed; the offer is still known, which is what the banner draws.
        return "declined", found
    return "offered", found


def _fetch(url: str, timeout: float = 20.0) -> bytes:
    request = urllib.request.Request(url, headers={"User-Agent": "dunebot-tests"})
    with urllib.request.urlopen(request, timeout=timeout) as response:  # noqa: S310 - https only
        return response.read()


def _live(url: str) -> bytes | None:
    try:
        return _fetch(url)
    except (urllib.error.URLError, TimeoutError, OSError):
        return None


# --------------------------------------------------------------------------------------------


class TheLiveDocumentDecodes(unittest.TestCase):
    """The feed the app is pointed at, fed to the same logic the app runs."""

    def test_the_checked_in_document_is_the_published_one(self) -> None:
        document = json.loads(ALTSTORE_FIXTURE.read_text(encoding="utf-8"))
        self.assertIn("apps", document, "altstore.json is a document of documents")
        app = document["apps"][0]
        self.assertEqual(app["bundleIdentifier"], "dev.dunebot.app")
        versions = app["versions"]
        self.assertTrue(versions)
        self.assertEqual(versions[0]["version"], "0.1.715")
        self.assertEqual(versions[0]["buildVersion"], "716",
                         "the build the shipped IPA carries; the comparison is on this number")
        self.assertTrue(versions[0]["downloadURL"].endswith(".ipa"),
                        "a phone must be offered an IPA, never the macOS disk image")
        self.assertTrue(versions[0]["localizedDescription"].strip(),
                        "the card shows the publisher's notes; an empty string is a card with no list")

    def test_the_fixture_decodes_to_the_published_build(self) -> None:
        document = json.loads(ALTSTORE_FIXTURE.read_text(encoding="utf-8"))
        found = decode_altstore(document)
        self.assertIsNotNone(found)
        assert found is not None
        self.assertEqual((found["version"], found["build"]), ("0.1.715", 716))
        self.assertEqual(found["notes"], document["apps"][0]["versions"][0]["localizedDescription"])

    def test_the_live_document_still_decodes(self) -> None:
        raw = _live(LIVE_ALTSTORE)
        if raw is None:
            self.skipTest("no network: the checked-in document is the proof")
        live = decode_altstore(json.loads(raw))
        self.assertIsNotNone(live, "the published altstore.json no longer parses")
        assert live is not None
        fixture = decode_altstore(json.loads(ALTSTORE_FIXTURE.read_text(encoding="utf-8")))
        assert fixture is not None
        # The feed only moves forward; it must never fall behind the build this branch was written
        # against, and it must still be shaped the way the fixture proves.
        self.assertGreaterEqual(live["build"], fixture["build"])
        self.assertTrue(live["url"].lower().endswith(".ipa"))
        self.assertTrue(live["notes"].strip())

    def test_the_live_mac_document_decodes_to_a_disk_image(self) -> None:
        raw = _live(LIVE_MAC)
        document = json.loads(raw) if raw is not None else \
            json.loads(MAC_FIXTURE.read_text(encoding="utf-8"))
        found = decode_mac(document)
        self.assertIsNotNone(found)
        assert found is not None
        self.assertTrue(found["url"].lower().endswith(".dmg"),
                        "mac.json names the macOS artifact; the Mac's glyph opens exactly this")
        self.assertGreaterEqual(found["build"], 716)
        self.assertTrue(found["notes"].strip())


class TheShippedBuildIsToldTheTruth(unittest.TestCase):
    """What a 0.1.715 device must see, and why "nothing happened" was two different faults."""

    def setUp(self) -> None:
        self.found = decode_altstore(json.loads(ALTSTORE_FIXTURE.read_text(encoding="utf-8")))
        assert self.found is not None

    def test_an_older_build_is_offered_the_live_release_with_its_notes(self) -> None:
        # The 0.1.714 install that the 0.1.715 publish exists for: build 715 sees build 716.
        outcome, offer = settle(self.found, installed=715)
        self.assertEqual(outcome, "offered")
        assert offer is not None
        self.assertEqual((offer["version"], offer["build"]), ("0.1.715", 716))
        self.assertTrue(offer["notes"].strip(), "the card must carry the publisher's notes")

    def test_the_shipped_build_is_current_and_says_so(self) -> None:
        # The actual 0.1.715 bundle is build 716 and the document says 716. `>` is false, so the
        # honest answer is "up to date" — not silence, and not a fabricated offer.
        outcome, offer = settle(self.found, installed=716)
        self.assertEqual(outcome, "upToDate")
        self.assertIsNone(offer)

    def test_a_rebuild_of_the_same_version_is_still_an_update(self) -> None:
        # A new publish of 0.1.715 with build 717 must be offered to 716: version strings are shown,
        # builds are compared.
        rebuilt = dict(self.found, build=717)
        outcome, offer = settle(rebuilt, installed=716)
        self.assertEqual(outcome, "offered")
        assert offer is not None
        self.assertEqual(offer["build"], 717)

    def test_a_declined_build_still_has_a_home_for_the_banner(self) -> None:
        outcome, offer = settle(self.found, installed=715, skipped=716)
        self.assertEqual(outcome, "declined")
        self.assertIsNotNone(offer, "the card is suppressed; the offer is what the banner draws")
        manual_outcome, manual_offer = settle(self.found, installed=715, manual=True, skipped=716)
        self.assertEqual(manual_outcome, "offered", "a press is a request to be told")
        self.assertIsNotNone(manual_offer)

    def test_an_unreachable_feed_is_never_reported_as_current(self) -> None:
        self.assertEqual(settle(None, installed=716), ("unreachable", None))


class ThePythonMirrorMatchesTheSwiftStruct(unittest.TestCase):
    """Every key read above is declared by the Swift type this file claims to mirror."""

    def test_the_altstore_shape_is_declared(self) -> None:
        for key in ("apps", "versions", "buildVersion", "downloadURL", "size", "sha256",
                    "localizedDescription"):
            self.assertIn(f"let {key}", CHECKER_SOURCE.replace("var ", "let "),
                          f"AltStoreDocument must declare {key!r}")
        self.assertIn("private struct AltStoreDocument", CHECKER_SOURCE)
        self.assertIn("private struct MacDocument", CHECKER_SOURCE)

    def test_the_mac_shape_is_declared(self) -> None:
        mac = CHECKER_SOURCE.split("private struct MacDocument", 1)[1]
        for key in ("version", "build", "url", "size", "sha256", "notes"):
            self.assertIn(f"let {key}", mac, f"MacDocument must declare {key!r}")

    def test_a_number_and_a_string_build_are_both_understood(self) -> None:
        self.assertIn("if let text = try? container.decode(String.self)", CHECKER_SOURCE)
        self.assertIn("else if let number = try? container.decode(Int.self)", CHECKER_SOURCE)
        document = {"apps": [{"versions": [
            {"version": "0.1.715", "buildVersion": 716, "downloadURL": "https://x/y.ipa"}]}]}
        found = decode_altstore(document)
        assert found is not None
        self.assertEqual(found["build"], 716)
        self.assertEqual(_build("716"), 716)
        self.assertIsNone(_build("seven"))
        self.assertIsNone(_build("0"), "zero is 'unknown', never 'the oldest build'")

    def test_the_swift_offers_the_documents_maximum_build(self) -> None:
        self.assertIn("candidates.max(by: { $0.build < $1.build })", CHECKER_SOURCE)
        self.assertIn("guard found.build > installed else", CHECKER_SOURCE)


class TheCheckRunsOnLaunchAndOnASchedule(unittest.TestCase):
    """The report was "nothing works"; a check that never runs is the first thing to rule out."""

    def test_the_phone_asks_at_every_launch(self) -> None:
        source = IOS_APP.read_text(encoding="utf-8")
        self.assertIn("await app.updates.check(atLaunch: true)", source)
        self.assertIn("if phase == .active { Task { await app.updates.check() } }", source,
                      "a return to the foreground is the phone's usual 'launch'")

    def test_the_mac_asks_at_every_launch(self) -> None:
        source = MAC_APP.read_text(encoding="utf-8")
        self.assertIn("await updates.check(atLaunch: true)", source,
                      "Sparkle's silent background probe is no longer the only launch path")

    def test_both_apps_run_the_schedule(self) -> None:
        for name, path in (("macOS", MAC_APP), ("iOS", IOS_APP)):
            with self.subTest(platform=name):
                self.assertIn("runScheduledChecks()", path.read_text(encoding="utf-8"))
        self.assertIn("public static let scheduleInterval: TimeInterval = 6 * 60 * 60",
                      CHECKER_SOURCE)

    def test_the_schedule_is_not_a_throttle(self) -> None:
        # It sleeps between asks; it must not refuse one. The only refusal left is the in-session
        # foreground window, and a launch is never subject to it.
        schedule = CHECKER_SOURCE.split("public func runScheduledChecks(", 1)[1]
        self.assertIn("await check()", schedule)
        self.assertIn("Task.sleep", schedule)
        self.assertNotIn("timeIntervalSince(lastCheck)", schedule)

    def test_a_failed_check_still_names_its_reason(self) -> None:
        latest = CHECKER_SOURCE.split("private func latestUpdate() async", 1)[1]
        self.assertIn("Self.note(\"update: \\(url.absoluteString) unavailable:", latest)
        self.assertIn("return last", latest)
        # And the row in Settings prints the five outcomes, not one.
        settings = IOS_SETTINGS.read_text(encoding="utf-8")
        for phrase in ("Could not check \u00b7 \\(mine)", "Up to date \u00b7 \\(mine)",
                       "is not installable here", "is being ignored"):
            self.assertIn(phrase, settings)


class TheNotificationArrivesUnasked(unittest.TestCase):
    """Requirement: told without pressing anything, and the telling survives a relaunch."""

    def test_the_phone_draws_a_row_above_the_list(self) -> None:
        source = IOS_APP.read_text(encoding="utf-8")
        self.assertIn("UpdateBanner(updates: app.updates)", source)
        # The banner is an inset of the list, so it is above the rows rather than over them.
        self.assertIn(".safeAreaInset(edge: .top, spacing: 0) {", source)
        self.assertGreater(source.index("UpdateBanner(updates: app.updates)"),
                           source.index("BotsTab(model: app.model)"))
        banner = IOS_BANNER.read_text(encoding="utf-8")
        self.assertIn("if let update = updates.available", banner,
                      "drawn from the offer, not from a one-shot event")
        self.assertIn("UIApplication.shared.open(update.url)", banner,
                      "the press opens the feed's own artifact")
        self.assertIn('.accessibilityIdentifier("updateBanner")', banner)

    def test_a_dismissal_suppresses_the_card_not_the_offer(self) -> None:
        # `settle`'s declined branch keeps `available`, and `dismissPrompt` only closes the sheet —
        # so the row is still there after "Not now", and after a relaunch (both re-derived from the
        # feed, since neither is stored).
        branch = CHECKER_SOURCE.split("if !manual, found.build == skippedBuild", 1)[1]
        branch = branch.split("return (.declined", 1)[0]
        self.assertIn("available = found", branch,
                      "the offer must survive a 'not now', or the banner dies with the card")
        dismiss = CHECKER_SOURCE.split("public func dismissPrompt() {", 1)[1]
        dismiss = dismiss.split("/// The user chose Download", 1)[0]
        self.assertIn("isPromptVisible = false", dismiss)
        self.assertNotIn("available = nil", dismiss)
        self.assertIn("public var hasOffer: Bool { available != nil }", CHECKER_SOURCE)

    def test_the_mac_glyph_opens_the_published_link(self) -> None:
        store = MAC_STORE.read_text(encoding="utf-8")
        self.assertIn("func adoptUpdate(_ update: AvailableUpdate?)", store)
        self.assertIn("updateDownloadURL = update?.url", store)
        self.assertIn("NSWorkspace.shared.open(url)", store)
        sidebar = MAC_SIDEBAR.read_text(encoding="utf-8")
        self.assertIn("if let version = store.updateAvailable {", sidebar)
        self.assertIn("store.installAvailableUpdate()", sidebar)

    def test_the_mac_checker_is_the_reporter_not_sparkle(self) -> None:
        source = MAC_APP.read_text(encoding="utf-8")
        self.assertIn("private var checkForUpdatesNow: () -> Void", source)
        self.assertIn("await self.updates.check(manual: true)", source)
        # The menu bar and Settings → About both get the app's own check.
        self.assertEqual(source.count("checkForUpdates: checkForUpdatesNow"), 2)
        self.assertIn("SUFeedURL", (ROOT / "project.yml").read_text(encoding="utf-8"))


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
