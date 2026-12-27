"""Settings ▸ Desktop, on both apps: one section, one client, and the host's own command.

The section reports two facts that used to be indistinguishable from the outside — a host whose
image has no screen, and a host whose accessibility sidecar is switched off — and it prints the
command that changes the second one. The failure this file guards against is the tempting one: an
app that hard-codes the command it saw in a build, and then keeps telling people to run it after the
host's own installer line has changed. `GET /v1/desktop` sends `commands`, the section draws what it
was sent, and neither app spells a command of its own.

The rest is placement and reachability: a section nobody can open is a section nobody has.
"""
from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
KIT = ROOT / "Sources" / "DuneKit" / "DesktopReport.swift"
SECTION = ROOT / "Sources" / "DuneUI" / "DesktopSettingsSection.swift"
MAC = ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift"
PHONE = ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift"
MAC_STORE = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift"
PHONE_ENV = ROOT / "Apps" / "DuneMobile" / "App" / "AppEnvironment.swift"

#: Every spelling a command could be pasted as. The section must contain none of them.
COMMAND_LITERALS = ("curl ", "dunebot.app/install", "--with-agent-desktop",
                    "--without-agent-desktop", "| sh")


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class TheSectionDrawsTheHostsCommand(unittest.TestCase):
    """One command, from the host, in monospace, with a Copy button that reaches the pasteboard."""

    SOURCE = read(SECTION)

    def test_no_command_is_spelled_in_the_app(self) -> None:
        for literal in COMMAND_LITERALS:
            with self.subTest(literal=literal):
                self.assertNotIn(literal, self.SOURCE,
                                 "the command is the host's; a copy here would go stale silently")

    def test_the_flip_command_comes_from_the_report(self) -> None:
        # `flipCommand` is the model's one derived value: what is on gets taken off.
        self.assertIn("report.flipCommand", self.SOURCE)
        kit = read(KIT)
        self.assertIn("agentDesktop.enabled ? commands.remove : commands.add", kit)
        # The upgrade line is drawn from `commands` too, never from a literal.
        self.assertIn("report.commands.upgrade", self.SOURCE)

    def test_the_block_is_monospaced_and_wraps(self) -> None:
        self.assertIn("TypeScale.mono(", self.SOURCE)
        # Wrapping, not truncating: the tail of an install line says what it will do.
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", self.SOURCE)
        self.assertNotIn(".lineLimit(1)", self.SOURCE)
        self.assertIn(".textSelection(.enabled)", self.SOURCE)

    def test_copy_exists_on_both_platforms(self) -> None:
        self.assertIn("Text(didCopy ? \"Copied\" : \"Copy\")", self.SOURCE)
        self.assertIn("#if os(macOS)", self.SOURCE)
        self.assertIn("NSPasteboard.general.setString(command, forType: .string)", self.SOURCE)
        self.assertIn("#else", self.SOURCE)
        self.assertIn("UIPasteboard.general.string = command", self.SOURCE)
        # Each pasteboard sits in its own branch: a copy that only worked on one platform would
        # have both spellings in one file with no `#if` between them.
        mac = self.SOURCE.split("#if os(macOS)", 1)[1]
        self.assertLess(mac.index("NSPasteboard"), mac.index("UIPasteboard"),
                        "the iOS pasteboard must be the #else branch")

    def test_loading_and_failure_are_drawn_and_the_failure_is_verbatim(self) -> None:
        self.assertIn("case .loading", self.SOURCE)
        self.assertIn("ProgressView()", self.SOURCE)
        self.assertIn("case .failed(let message)", self.SOURCE)
        # The host's sentence, printed as it arrived. A rewrite here is a rewrite of the evidence.
        self.assertIn("Text(message)", self.SOURCE)
        self.assertIn("error.localizedDescription", self.SOURCE)
        # And a way out of the failure that is not a relaunch.
        self.assertIn('Button("Try again")', self.SOURCE)
        # No spinner without an end: the client's own timeout is what fails the read.
        kit = read(KIT)
        self.assertIn("request.timeoutInterval = 12", kit)


class TheClientReadsTheRouteItClaims(unittest.TestCase):
    """`GET /v1/desktop`, device-authenticated like `/v1/bots`, decoded into one model."""

    SOURCE = read(KIT)

    def test_it_calls_the_desktop_route(self) -> None:
        self.assertIn('appendingPathComponent("v1/desktop")', self.SOURCE)
        self.assertIn('request.httpMethod = "GET"', self.SOURCE)
        self.assertIn('request.setValue("Bearer \\(endpoint.bearer)"', self.SOURCE)

    def test_it_is_built_like_its_neighbours(self) -> None:
        # A value type with a per-request endpoint closure, so a re-pair or a refreshed token is
        # never served from a stale copy.
        self.assertIn("public struct DesktopReportClient: Sendable", self.SOURCE)
        self.assertIn("public typealias Endpoint = @Sendable () async throws -> "
                      "(baseURL: URL, bearer: String)", self.SOURCE)
        self.assertIn("public func get() async throws -> DesktopReport", self.SOURCE)

    def test_the_model_matches_the_answer(self) -> None:
        self.assertIn("public struct DesktopReport: Decodable, Sendable", self.SOURCE)
        for field in ("botComputer", "agentDesktop", "commands"):
            with self.subTest(field=field):
                self.assertIn(f"public let {field}:", self.SOURCE)
        for field in ("installed", "chromium", "x11vnc", "xvfb", "enabled", "address",
                      "add", "remove", "upgrade"):
            with self.subTest(field=field):
                self.assertIn(f"public let {field}:", self.SOURCE)


class BothAppsDrawTheOneSection(unittest.TestCase):
    """The Mac has a Desktop pane; the phone has the same section under Connection."""

    MAC = read(MAC)
    PHONE = read(PHONE)

    def test_neither_app_draws_its_own_rows(self) -> None:
        for name, source in (("the Mac's settings", self.MAC), ("the phone's settings", self.PHONE)):
            with self.subTest(app=name):
                self.assertIn("DesktopSettingsSection(load:", source)
                # The words and the pasteboard live in the section, not twice in the apps.
                self.assertNotIn("NSPasteboard", source)
                self.assertNotIn("UIPasteboard", source)

    def test_the_mac_pane_exists_and_is_reachable(self) -> None:
        self.assertIn("computer, desktop", self.MAC)
        self.assertIn('case .desktop: return "Desktop"', self.MAC)
        self.assertIn("case .desktop:", self.MAC)
        # The sidebar is `SettingsSection.allCases`, so a case without a pane is a compile error.
        self.assertIn("DesktopSettingsPane(store: store)", self.MAC)

    def test_it_sits_after_connection_and_before_anything_destructive(self) -> None:
        section = self.MAC.split("enum SettingsSection: String", 1)[1]
        order = section.split("var id: String", 1)[0]
        self.assertLess(order.index("connection"), order.index("desktop"),
                        "the Mac's sidebar must put Desktop after Connection")
        groups = self.MAC.split("var group: SettingsGroup {", 1)[1]
        host = [line for line in groups.splitlines() if ": return .host" in line][0]
        self.assertLess(host.index("connection"), host.index("desktop"),
                        "Connection leads the Host group; Desktop is its last row")

        body = self.PHONE.split("var body: some View {", 1)[1].split("groupHeader(\"Account\")", 1)[0]
        self.assertLess(body.index("connectionSection"), body.index("desktopSection"))
        self.assertLess(body.index("Connection & saved hosts"), body.index("Agent runtime sign-ins"))
        self.assertLess(body.index("Agent runtime sign-ins"), body.index("Paired devices"))

    def test_each_app_has_the_client_under_its_own_credential(self) -> None:
        # The Mac resolves the token per request against the host paired now; the phone hands the
        # environment's per-host credential. Neither caches an address the pairing can change.
        self.assertIn("var desktop: DesktopReportClient", read(MAC_STORE))
        self.assertIn("let desktop: DesktopReportClient", read(PHONE_ENV))
        self.assertIn("self.desktop = DesktopReportClient(endpoint:", read(PHONE_ENV))


if __name__ == "__main__":
    unittest.main()
