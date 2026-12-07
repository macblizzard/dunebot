"""The host on the Mac, and the sign-in screen's first question: this Mac, or another machine.

The Linux host is installed by `setup/install.sh`. This feature is the same host, on the machine
the app is running on, without an administrator:

* the binary is one of the published `duned-darwin-*` assets, its `SHA256SUMS` entry is checked
  before anything is installed, and a mismatch installs nothing;
* the state lives under the owner's Application Support folder and the unit is a per-user
  LaunchAgent — no `sudo`, nothing outside the home folder;
* the install runs on a press, never as a side effect of opening the screen;
* both Mac sign-in screens ask where the host is first, and **This Mac** sends the login to
  `127.0.0.1:8788` (the address the local install publishes) through the same account route.

Swift does not build on this host, so these are source guards; the Mac build is the compiler.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
APPS = ROOT / "Apps"
MAC = APPS / "DuneMac"


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


INSTALLER = read(MAC / "Pairing" / "LocalHostInstaller.swift")
CHOICE = read(MAC / "Pairing" / "HostLocationChoice.swift")
ONBOARDING = read(MAC / "Onboarding" / "OnboardingView.swift")
SHEET = read(MAC / "Pairing" / "AccountSignInSheet.swift")


class TheHostInstallsFromThePublishedRelease(unittest.TestCase):
    def test_the_binary_is_a_published_darwin_asset(self):
        for asset in ("duned-darwin-arm64", "duned-darwin-x86_64"):
            self.assertIn(asset, INSTALLER)
        self.assertIn("macblizzard/dunebot-releases/releases", INSTALLER)
        # The feed the daemon's own updater walks: app releases carry no host binary.
        self.assertIn('tag.hasPrefix("duned-v")', INSTALLER)

    def test_the_checksum_is_the_trust_anchor(self):
        verify = INSTALLER.split("let expected = try expectedDigest", 1)[1]
        self.assertIn("let actual = try digest(of: staged)", verify)
        self.assertIn("guard actual == expected", verify)
        # A mismatch deletes the download and installs nothing.
        self.assertLess(verify.index("removeItem(at: staged)"), verify.index("installBinary"))
        self.assertIn("The download does not match the published checksum", INSTALLER)
        self.assertIn("SHA256SUMS", INSTALLER)
        self.assertIn("import CryptoKit", INSTALLER)

    def test_a_release_without_a_checksum_is_skipped(self):
        self.assertIn('urls["SHA256SUMS"]', INSTALLER)
        self.assertIn("guard let binary = urls[assetName], let sums = urls", INSTALLER)


class ItIsAPerUserInstall(unittest.TestCase):
    def test_the_state_is_in_the_owner_s_folder(self):
        self.assertIn('Library/Application Support/Dunebot/Host', INSTALLER)
        self.assertIn("DUNE_HOME", INSTALLER)
        self.assertIn("DUNED_PORT", INSTALLER)

    def test_the_unit_is_a_launch_agent_loaded_in_the_user_domain(self):
        self.assertIn("Library/LaunchAgents", INSTALLER)
        self.assertIn('"/bin/launchctl", ["bootstrap", domain, launchAgentURL.path]',
                      INSTALLER)
        self.assertIn('"gui/\\(getuid())"', INSTALLER)
        self.assertIn('"kickstart", "-k", domainLabel', INSTALLER)
        self.assertIn("<key>RunAtLoad</key><true/>", INSTALLER)

    def test_no_administrator_and_no_password(self):
        for name, text in (("installer", INSTALLER), ("choice", CHOICE)):
            code = [line for line in text.splitlines()
                    if not line.strip().startswith("//")]
            self.assertFalse([line for line in code if "sudo" in line],
                             f"{name} must not need an administrator")
            self.assertNotIn("SecureField", text, f"{name} must not collect a password")
            self.assertNotIn("password:", text, f"{name} must not bind a password")
        # The password field stays in the view that signs in, and goes to the store's one route.
        self.assertIn('SecureField(""', SHEET)


class ThePressInstallsNeverTheOpen(unittest.TestCase):
    def test_the_installer_is_only_called_from_a_button(self):
        for text in (ONBOARDING, SHEET):
            on_appear = text.split(".onAppear", 1)[1].split(".preferredColorScheme", 1)[0]
            self.assertNotIn("install()", on_appear)
            self.assertNotIn("await localHost.install", on_appear)
        # The button is in the card, and the card is what the screens show.
        self.assertIn('DuneButton("Install host on this Mac"', CHOICE)
        self.assertIn("Task { await installer.install() }", CHOICE)

    def test_a_failed_start_is_stopped_not_claimed_running(self):
        self.assertIn("guard await waitUntilAnswering() else", INSTALLER)
        self.assertIn('try? run("/bin/launchctl", ["bootout", domainLabel])', INSTALLER)
        # "Running" is only ever the health answer, never the presence of a file.
        refresh = INSTALLER.split("func refresh() async", 1)[1].split("MARK: - Install", 1)[0]
        self.assertIn("HostProbe(origin: Self.origin).check(timeout: 2)", refresh)
        self.assertIn("phase = .running", refresh)
        self.assertIn("phase = .stopped", refresh)


class BothSignInScreensAskWhereTheHostIs(unittest.TestCase):
    def test_the_choice_comes_before_the_fields(self):
        for name, text in (("onboarding", ONBOARDING), ("sheet", SHEET)):
            self.assertIn("HostLocationChoice(location: $location)", text, name)
            self.assertIn("LocalHostCard(installer: localHost)", text, name)
            step = text.split("HostLocationChoice(location: $location)", 1)[1]
            self.assertIn("Username", step, name)

    def test_local_signs_in_to_the_loopback_host(self):
        self.assertIn('static let address = "127.0.0.1:8788"', INSTALLER)
        self.assertIn("http://127.0.0.1:8788", INSTALLER)
        for name, text in (("onboarding", ONBOARDING), ("sheet", SHEET)):
            self.assertIn("LocalHostInstaller.address", text, name)
        # One route still: the local address is handed to the same store call.
        self.assertIn("await store.signIn(host: typedHost", ONBOARDING)
        self.assertIn("await store.signIn(host: typedHost", SHEET)

    def test_the_address_field_is_for_the_other_machine_only(self):
        for name, text in (("onboarding", ONBOARDING), ("sheet", SHEET)):
            self.assertIn("if location == .anotherMachine", text, name)
            self.assertIn("if location == .thisMac", text, name)

    def test_a_mac_with_a_saved_host_keeps_its_form(self):
        self.assertIn("if savedHosts.contains(where: { $0.reach == .loopback }) { return .thisMac }",
                      CHOICE)
        self.assertIn("return savedHosts.isEmpty ? .thisMac : .anotherMachine", CHOICE)


class NoPasswordReachesALog(unittest.TestCase):
    LOG_CALL = re.compile(r"(ClientLog\.note|ClientLog\.error|print\(|NSLog\(|debugPrint\(|os_log)")

    def test_the_new_files_log_nothing_about_a_password(self):
        for path in (MAC / "Pairing" / "LocalHostInstaller.swift",
                     MAC / "Pairing" / "HostLocationChoice.swift"):
            for number, line in enumerate(read(path).splitlines(), 1):
                if "password" in line.lower():
                    self.assertIsNone(self.LOG_CALL.search(line),
                                      f"{path.name}:{number} logs a password")


if __name__ == "__main__":
    unittest.main()
