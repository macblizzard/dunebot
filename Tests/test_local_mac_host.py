"""The host on the Mac is the full container, and setup refuses before it downloads.

The Linux host is one container (`ghcr.io/macblizzard/dunebot:full`): duned, four harnesses, the bot
desktop and the bot browser. This feature makes the Mac's **This Mac** install that same image, so a
Mac host is not a smaller product, and nothing a bot needs is missing:

* the installer references the published image, not a `duned-darwin-*` download;
* it preflights the runtime — CLI, daemon, Linux containers, a supported architecture, 2 GB of
  Docker memory, free disk, and port 8788 — with a sentence for each failure;
* the requirements are on screen before the press;
* the container is this user's, loopback-only, restarting with Docker, its state on a named volume;
* the sign-in still goes through the one account route at `127.0.0.1:8788`.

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
LINUX_INSTALLER = read(ROOT / "setup" / "install-container.sh")


class TheHostIsTheFullContainer(unittest.TestCase):
    def test_the_published_full_image(self):
        self.assertIn('ghcr.io/macblizzard/dunebot:full', INSTALLER)
        # The bare macOS binary is not the host any more: it has no X, no Chromium, no harnesses.
        self.assertNotIn("duned-darwin-arm64", INSTALLER)
        self.assertNotIn("duned-darwin-x86_64", INSTALLER)
        self.assertNotIn("launchctl bootstrap", INSTALLER)

    def test_the_container_is_named_and_holds_its_state(self):
        self.assertIn('"dunebot-local"', INSTALLER)
        self.assertIn(r'"\(Self.volume):/data"', INSTALLER)
        self.assertIn('"--restart", "unless-stopped"', INSTALLER)
        self.assertIn('"127.0.0.1:8788:8788"', INSTALLER)

    def test_the_first_account_can_be_created_through_the_port_mapping(self):
        # docker-proxy makes every request arrive from the gateway rather than loopback; the image's
        # loopback-only bootstrap rule would otherwise refuse the first account.
        self.assertIn('"DUNED_ACCOUNT_BOOTSTRAP=1"', INSTALLER)


class TheRuntimeIsCheckedBeforeTheDownload(unittest.TestCase):
    def test_cli_and_daemon(self):
        self.assertIn('"/usr/local/bin/docker"', INSTALLER)
        self.assertIn('"/opt/homebrew/bin/docker"', INSTALLER)
        self.assertIn('"/Applications/Docker.app/Contents/Resources/bin/docker"', INSTALLER)
        self.assertIn('["version", "--format", "{{.Server.Version}}"]', INSTALLER)

    def test_linux_containers_and_architecture_are_the_hard_limits(self):
        self.assertIn('"{{.OSType}}|{{.Architecture}}"', INSTALLER)
        self.assertIn('osType == "linux"', INSTALLER)
        self.assertIn("switch Docker back to Linux containers", INSTALLER)

    def test_memory_is_advice_not_a_gate(self):
        # The owner asked for the host to start on a Docker VM below 2 GB; the app may say it is
        # slower, not refuse the press.
        self.assertNotIn("MemTotal", INSTALLER)
        self.assertNotIn("2 * 1024 * 1024 * 1024", INSTALLER)
        self.assertIn("2 GB of memory for Docker is recommended", CHOICE)

    def test_disk_and_port(self):
        self.assertIn(".volumeAvailableCapacityForImportantUsageKey", INSTALLER)
        self.assertIn("3 * 1024 * 1024 * 1024", INSTALLER)
        self.assertIn("portOpen(8788)", INSTALLER)
        self.assertIn("Something is already listening on 127.0.0.1:8788", INSTALLER)

    def test_the_preflight_runs_on_install_and_on_refresh(self):
        self.assertGreaterEqual(INSTALLER.count("await preflight()"), 3,
                                "install, start and the status refresh all check the runtime")

    def test_the_app_does_not_start_anything_before_the_press(self):
        for text in (ONBOARDING, SHEET):
            self.assertNotIn("installer.install()", text,
                             "only the card's own buttons start the container")
        self.assertIn("Task { await installer.install() }", CHOICE)


class TheCardSetsItUpWithoutATerminal(unittest.TestCase):
    def test_the_setup_button_is_under_the_requirements(self):
        self.assertIn('DuneButton("Set up this Mac"', CHOICE)
        self.assertIn("Task { await installer.install() }", CHOICE)
        # Rendered after the requirement list, which is what "under the requirements" means.
        self.assertLess(CHOICE.index("if showsRequirements { requirements }"),
                        CHOICE.index("DuneButton(\"Set up this Mac\""))

    def test_a_stopped_host_is_started_from_the_card(self):
        self.assertIn('DuneButton("Start the host"', CHOICE)
        self.assertIn("Task { await installer.start() }", CHOICE)

    def test_a_docker_problem_can_open_docker_desktop(self):
        self.assertIn("var canOpenDockerApp: Bool", INSTALLER)
        self.assertIn('Self.installedApplication(named: "Docker.app")', INSTALLER)
        self.assertIn("NSWorkspace.shared.openApplication(at: app", INSTALLER)
        self.assertIn('DuneButton("Open Docker Desktop"', CHOICE)
        self.assertIn("installer.openDocker()", CHOICE)

    def test_a_new_local_host_is_detected_and_the_button_says_it_creates_the_account(self):
        # `/setup` is served only while the host has no user; its status is the whole check.
        self.assertIn("private func setupPending() async -> Bool?", INSTALLER)
        self.assertIn('appendingPathComponent("setup")', INSTALLER)
        self.assertIn("http.statusCode == 200", INSTALLER)
        self.assertIn("firstRun = await setupPending()", INSTALLER)
        self.assertIn('"Create account & connect"', ONBOARDING)
        self.assertIn("localHost.firstRun == true", ONBOARDING)
        # And that press uses the one account route, which creates the first user in the container.
        self.assertIn("await store.signIn(host: typedHost", ONBOARDING)
        self.assertIn('"DUNED_ACCOUNT_BOOTSTRAP=1"', INSTALLER)


class TheRequirementsAreOnScreen(unittest.TestCase):
    def test_the_card_states_them_before_a_press(self):
        for line in (
            "Docker (Docker Desktop, Colima or OrbStack), running, with Linux containers",
            "2 GB of memory for Docker is recommended",
            "About 3 GB of free disk",
            "Port 127.0.0.1:8788 free on this Mac",
        ):
            self.assertIn(line, CHOICE)
        self.assertIn('Text("Good to know")', CHOICE)

    def test_the_card_offers_three_runtimes_and_a_retry(self):
        self.assertIn("ForEach(LocalHostInstaller.Runtime.allCases)", CHOICE)
        self.assertIn("func runtimeRow(_ runtime: LocalHostInstaller.Runtime)", CHOICE)
        self.assertIn('TextButton("Check again")', CHOICE)

    def test_the_docker_runtime_is_downloaded_and_started_without_a_terminal(self):
        self.assertIn("func installDocker(_ runtime: Runtime) async", INSTALLER)
        self.assertIn("case .dockerDesktop", INSTALLER)
        self.assertIn("case .colima", INSTALLER)
        self.assertIn("case .orbstack", INSTALLER)
        self.assertIn("https://desktop.docker.com/mac/main/\\(LocalHostInstaller.architecture)/Docker.dmg",
                      INSTALLER)
        self.assertIn("https://orbstack.dev/download/stable/latest/\\(LocalHostInstaller.architecture)",
                      INSTALLER)
        self.assertIn('"install", "colima", "docker"', INSTALLER)
        self.assertIn('"attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint"', INSTALLER)
        self.assertIn('"/usr/bin/ditto"', INSTALLER)
        self.assertIn('"/usr/bin/open"', INSTALLER)
        self.assertIn("waitUntilDockerReady", INSTALLER)
        self.assertIn("Task { await installer.installDocker(runtime) }", CHOICE)

    def test_the_runtime_install_replaces_the_form_with_one_progress_screen(self):
        self.assertIn("var dockerInstall:", INSTALLER)
        self.assertIn("var isInstallingDocker: Bool", INSTALLER)
        self.assertIn("DockerInstallProgress(installer: localHost)", ONBOARDING)
        self.assertIn('Text("Docker is being installed and set up")', ONBOARDING)
        self.assertIn("DockerInstallProgress(installer: localHost)", SHEET)

    def test_the_linux_installer_checks_the_same_list(self):
        for needle in (
            "Requirements: Docker with Linux containers",
            "{{.OSType}}",
            "{{.MemTotal}}",
            "{{.DockerRootDir}}",
            '"$PORT"',
        ):
            self.assertIn(needle, LINUX_INSTALLER)


class BothSignInScreensAskWhereTheHostIs(unittest.TestCase):
    def test_the_choice_and_the_card(self):
        for name, text in (("onboarding", ONBOARDING), ("sheet", SHEET)):
            self.assertIn("HostLocationChoice(location: $location)", text, name)
            self.assertIn("LocalHostCard(installer: localHost)", text, name)

    def test_local_signs_in_to_the_loopback_host(self):
        self.assertIn('static let address = "127.0.0.1:8788"', INSTALLER)
        self.assertIn("http://127.0.0.1:8788", INSTALLER)
        for name, text in (("onboarding", ONBOARDING), ("sheet", SHEET)):
            self.assertIn("LocalHostInstaller.address", text, name)
            self.assertIn("await store.signIn(host: typedHost", text, name)

    def test_the_address_field_is_for_the_other_machine_only(self):
        for name, text in (("onboarding", ONBOARDING), ("sheet", SHEET)):
            self.assertIn("if location == .anotherMachine", text, name)
            self.assertIn("if location == .thisMac", text, name)


class NoAdministratorAndNoStaleHost(unittest.TestCase):
    def test_no_sudo_on_code_lines(self):
        for name, text in (("installer", INSTALLER), ("choice", CHOICE)):
            code = [line for line in text.splitlines()
                    if not line.strip().startswith("//")]
            self.assertFalse([line for line in code if "sudo" in line], name)

    def test_an_earlier_bare_host_is_stopped_first(self):
        # 0.1.755 wrote a LaunchAgent host; it would hold 8788 and fail the container's publish.
        self.assertIn("dev.dunebot.host", INSTALLER)
        self.assertIn('["bootout", "gui/\\(getuid())/\\(Self.legacyAgent)"]', INSTALLER)


class TheHealthAnswerIsTheOnlyProofOfRunning(unittest.TestCase):
    def test_running_comes_from_the_probe_not_the_inspect(self):
        refresh = INSTALLER.split("func refresh() async", 1)[1].split("// MARK: - Install", 1)[0]
        self.assertIn("HostProbe(origin: Self.origin).check(timeout: 2)", refresh)
        self.assertIn("phase = .running", refresh)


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
