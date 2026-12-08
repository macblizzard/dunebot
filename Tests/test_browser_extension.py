"""The extension is a fill target, not a password store.

It is the one component that touches both a secret and a web page, so its guarantees are pinned here
rather than trusted: it talks to the bridge at a known path, it answers with an id and a boolean, and it
never keeps or logs what it was given.

Written as ``unittest.TestCase`` on purpose. These were plain classes with bare ``assert`` statements:
pytest collected them, so they looked green locally, but CI runs ``unittest discover`` — which collects only
TestCase subclasses — so in CI they were **zero tests** and enforced nothing.
"""

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
EXT = ROOT / "browser-extension"
SOURCE = (EXT / "background.js").read_text(encoding="utf-8")


class TestTheManifest(unittest.TestCase):
    def test_it_is_a_valid_mv3_manifest(self) -> None:
        manifest = json.loads((EXT / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["manifest_version"], 3)
        self.assertEqual(manifest["background"]["service_worker"], "background.js")

    def test_it_asks_only_for_what_filling_needs(self) -> None:
        manifest = json.loads((EXT / "manifest.json").read_text(encoding="utf-8"))
        self.assertLessEqual(set(manifest["permissions"]),
                             {"scripting", "tabs", "storage", "alarms"})
        self.assertNotIn("activeTab", manifest["permissions"])
        self.assertEqual(set(manifest["host_permissions"]), {"http://*/*", "https://*/*"},
                         "a sign-in is an HTTP(S) page; file and other schemes are not its job")

    def test_every_file_it_names_exists(self) -> None:
        manifest = json.loads((EXT / "manifest.json").read_text(encoding="utf-8"))
        for relative in (manifest["background"]["service_worker"],
                         manifest["action"]["default_popup"]):
            self.assertTrue((EXT / relative).is_file(), relative)


class TestItCannotKeepASecret(unittest.TestCase):
    def test_it_speaks_to_the_bridge_the_bridge_expects(self) -> None:
        self.assertIn("/v1/browser/ws", SOURCE,
                      "the extension and the bridge must agree on the path")

    def test_the_reply_carries_an_id_and_no_value(self) -> None:
        """The reply names the call and says whether it worked (and, for a probe, the page's shape).

        It must never echo what was filled — that is the line between "the login worked" and "the bot has
        the password".
        """
        self.assertIn("send({ id: message.id, ...reply })", SOURCE)
        for line in SOURCE.splitlines():
            if "send({" in line and "value" in line:
                self.fail(f"a reply line mentions a value: {line.strip()}")

    def test_nothing_is_logged(self) -> None:
        self.assertNotIn("console.log", SOURCE,
                         "a value could reach a log through a debug print")

    def test_nothing_is_written_to_storage(self) -> None:
        for line in SOURCE.splitlines():
            if "chrome.storage" in line:
                self.assertNotIn("value", line.lower(), line)

    def test_it_uses_the_native_setter(self) -> None:
        """A plain `el.value =` leaves React-controlled forms empty and looks like a wrong password."""
        self.assertIn('getOwnPropertyDescriptor(proto, "value").set', SOURCE)


class TestSixBoxCodes(unittest.TestCase):
    """Doctolib's Keycloak asks for a 6-digit code as six one-character inputs.

    Filling the whole code into the first box is silently wrong — it looks exactly like a wrong code, and
    the owner retries a code that was never entered. Verified against the live page: 6 boxes, 6 filled.
    """

    def test_it_distributes_digits_across_boxes(self) -> None:
        self.assertIn("perBox", SOURCE, "no distribution path for a multi-box one-time code")
        self.assertIn("autocomplete*=one-time-code", SOURCE)

    def test_it_still_fills_a_single_code_field(self) -> None:
        """A page with one code input must keep working: the spread only runs above one box."""
        self.assertIn("boxes.length > 1", SOURCE)


class TestTheHostInstallsAndLoadsIt(unittest.TestCase):
    """Three things have to be true before a fill can land, and each used to be missing.

    The extension shipped in the repository with a dial line for the retired bridge's 8787, the
    `full` image never copied it anywhere, and the bot's Chromium was started without
    `--load-extension` — so a login card could not reach a page on any host. These pin all three, at
    the places that own them.
    """

    def setUp(self) -> None:
        self.image = (ROOT / "deploy" / "docker" / "Dockerfile.full").read_text(encoding="utf-8")
        self.browser = (ROOT / "duned" / "src" / "browser.rs").read_text(encoding="utf-8")
        self.launcher = (ROOT / "duned" / "src" / "bot_browser.rs").read_text(encoding="utf-8")
        self.extension = (ROOT / "duned" / "src" / "browser_extension.rs").read_text(encoding="utf-8")

    def test_the_image_installs_one_directory_per_version(self) -> None:
        self.assertIn("COPY browser-extension", self.image,
                      "the image must carry the extension, not just the repository")
        self.assertIn("/opt/dune-extension/dune-signin-$version", self.image,
                      "a versioned directory: Chrome binds an unpacked extension to its path")
        self.assertIn('"version": "\\([^"]*\\)"', self.image,
                      "the version comes from the manifest, not a second spelling of it")

    def test_the_build_context_carries_the_directory_it_copies(self) -> None:
        # `.dockerignore` is an allow-list: a path the image COPYs and the context omits fails the
        # build with "not found", which is one CI round trip nobody needs.
        ignored = (ROOT / ".dockerignore").read_text(encoding="utf-8")
        self.assertIn("!browser-extension/", ignored,
                      "Dockerfile.full COPYs browser-extension, so the context must carry it")

    def test_the_browser_is_launched_with_it_loaded(self) -> None:
        self.assertIn("crate::browser_extension::stage(", self.launcher,
                      "the launch stages the extension it will load")
        self.assertIn("crate::browser_extension::launch_flags(", self.launcher)
        self.assertIn("--load-extension={dir}", self.extension)
        self.assertIn("--disable-extensions-except={dir}", self.extension,
                      "without this Chromium may load whichever other extension it finds")

    def test_the_dial_port_is_the_one_the_host_serves(self) -> None:
        served = re.search(r"pub const DEFAULT_PORT: u16 = (\d+);", self.browser)
        self.assertIsNotNone(served, "the browser channel names its port once")
        dialed = re.search(r'const BRIDGE_URL = "ws://127\.0\.0\.1:(\d+)/v1/browser/ws"', SOURCE)
        self.assertIsNotNone(dialed, "the extension dials a literal port")
        self.assertEqual(dialed.group(1), served.group(1),
                         "the extension must dial DUNED_BROWSER_PORT's default, not the retired bridge")
        self.assertNotIn("ws://127.0.0.1:8787", SOURCE,
                         "8787 was the bridge; a copy that dials it is loaded and mute")

    def test_a_configured_port_is_written_into_the_staged_copy(self) -> None:
        self.assertIn("fn rewrite_port", self.extension)
        self.assertIn("port_written", self.extension,
                      "a source with no dial line stages anyway and says so")

    def test_the_status_route_says_what_was_loaded(self) -> None:
        self.assertIn('"extension"', self.launcher)
        self.assertIn("extension_version", self.launcher,
                      "what the running process actually loaded, not what a restart would have")

    def test_the_skill_does_not_name_an_installer_that_does_not_exist(self) -> None:
        skill = (ROOT / "duned" / "assets" / "agent-skills" / "signin" / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn("/opt/dune-extension/dune-signin-", skill)
        self.assertNotIn("The installer writes each version", skill,
                         "there is no installer script; the image installs it")
