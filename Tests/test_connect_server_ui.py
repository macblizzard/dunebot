"""Guards for the "connect to a server" surfaces (`feat/connect-ui`).

The feature adds a second door to the one pairing record the apps already write: Bonjour discovery of
a server on the local network, and an address-and-token form that asks `/v1/health` before it stores
anything. The pairing code path is deliberately untouched, so these guards exist in three groups:

* the discovery helper browses Bonjour, carries name/host/port and a health answer, stores nothing,
  and never blocks the main thread (`NetServiceBrowser`, `SearchForServices`, `probe` are all read
  positionally from the source rather than trusted);
* the manual form validates against `/v1/health` **before** the app's pairing verb, and both surfaces
  do it in that order;
* the QR/code path still has every symbol and call site it had before.

They are source assertions, like the rest of `Tests/`: they cannot prove the Swift behaves, only that
the shapes a reviewer looks for are there and in the order that matters.

A Mac build must compile `Sources/DuneAppKit/ServerDiscovery.swift`,
`Sources/DuneAppKit/ServerConnectModel.swift`, `Apps/DuneMac/Pairing/ConnectServerSheet.swift` and
`Apps/DuneMobile/Views/ConnectServerScreen.swift`; no manifest edit is needed because every target's
sources are directory globs (`Package.swift` `path:`, `project.yml` `sources: - path:`), which the
last class here asserts.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[1]

DISCOVERY = ROOT / "Sources" / "DuneAppKit" / "ServerDiscovery.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "ServerConnectModel.swift"
MAC_SHEET = ROOT / "Apps" / "DuneMac" / "Pairing" / "ConnectServerSheet.swift"
MOBILE_SCREEN = ROOT / "Apps" / "DuneMobile" / "Views" / "ConnectServerScreen.swift"
MAC_SETTINGS = ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift"
MOBILE_SETTINGS = ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift"
MAC_ENV = ROOT / "Apps" / "DuneMobile" / "App" / "AppEnvironment.swift"

PAIRING_LINK = ROOT / "Sources" / "DuneAppKit" / "PairingLink.swift"
PAIR_HOST_SHEET = ROOT / "Apps" / "DuneMac" / "Pairing" / "PairHostSheet.swift"
PAIRING_ADDRESS = ROOT / "Apps" / "DuneMac" / "Pairing" / "PairingAddress.swift"
MOBILE_PAIRING_SHEET = ROOT / "Apps" / "DuneMobile" / "Views" / "PairingSheet.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def code_only(source: str) -> str:
    """The source without its comment lines: prose may name a symbol the code must not use."""
    return "\n".join(line for line in source.splitlines()
                     if not line.strip().startswith("//"))


def body(source: str, signature: str, ends: tuple[str, ...] = ("\n    }", "\n}")) -> str:
    """The text of one Swift declaration, from its signature to the next closing line."""
    start = source.index(signature)
    rest = source[start + len(signature):]
    cut = min((rest.index(end) for end in ends if end in rest), default=len(rest))
    return rest[:cut]


def slice_between(source: str, start: str, end: str) -> str:
    """The text from one marker to a later one — for declarations with nested braces."""
    first = source.index(start)
    return source[first:source.index(end, first)]


class DiscoveryHelper(unittest.TestCase):
    """`DunebotServerBrowser` finds candidates; it never pairs and never stores."""

    def setUp(self) -> None:
        self.source = read(DISCOVERY)

    def test_browses_bonjour_for_both_service_types(self) -> None:
        self.assertIn("import Foundation", self.source)
        self.assertIn("NetServiceBrowser", self.source)
        self.assertIn('serviceType = "_dunebot._tcp."', self.source,
                      "Dunebot's own Bonjour type is browsed")
        self.assertIn('webServiceType = "_http._tcp."', self.source,
                      "the generic web type is browsed for a daemon that only advertises that")
        self.assertIn("searchForServices(ofType: type, inDomain: \"local.\")", self.source)

    def test_http_services_are_only_dunebot_with_the_txt_marker(self) -> None:
        self.assertIn('txtMarker = "dunebot"', self.source)
        resolve = body(self.source, "public func netServiceDidResolveAddress")
        self.assertIn("sender.type == Self.webServiceType", resolve)
        self.assertIn("text[Self.txtMarker] == nil", resolve,
                      "an _http._tcp service without the marker is not a Dunebot server")
        # The prefilter: a resolve per web server on the network is not free.
        found = slice_between(self.source,
                              "didFind service: NetService,",
                              "public func netServiceBrowser(_ browser: NetServiceBrowser,\n                                  didRemove")
        self.assertIn("Self.webServiceType", found)
        self.assertIn("name.contains(Self.txtMarker)", found)

    def test_a_row_carries_name_host_port_and_a_health_answer(self) -> None:
        struct = slice_between(self.source,
                               "public struct DiscoveredServer",
                               "/// Finds Dunebot servers advertised")
        for field in ("let name: String", "let host: String", "let port: Int", "var reach: Reach"):
            self.assertIn(field, struct)
        self.assertIn("case answering(ServerHealth)", struct)
        self.assertIn("case unreachable(String)", struct)
        self.assertIn("/v1/health", struct, "the row says what was asked")

    def test_the_advertised_url_wins_over_host_and_port(self) -> None:
        self.assertIn('txtAddressKey = "url"', self.source)
        self.assertIn("let advertised = text[Self.txtAddressKey]", self.source)
        self.assertIn("let address = advertised ??", self.source,
                      "a tailnet front door is the address a client can pair with")

    def test_health_is_the_unauthenticated_route(self) -> None:
        self.assertIn("v1/health", self.source)
        self.assertNotIn("Authorization", self.source,
                         "health answers without a bearer; discovery sends no credential")

    def test_discovery_stores_nothing(self) -> None:
        code = code_only(self.source)
        for forbidden in ("PairingAddress", "PairedHost", "UserDefaults", "JSONEncoder",
                          "pairingStore", "Codable"):
            self.assertNotIn(forbidden, code,
                             f"discovery must not persist a host ({forbidden})")

    def test_a_row_is_forgotten_when_the_surface_goes(self) -> None:
        stop = body(self.source, "public func stop() {")
        self.assertIn("servers = []", stop, "a settings sheet that closes leaves no rows behind")
        self.assertIn("browser.stop()", stop)


class MainThreadGuards(unittest.TestCase):
    """Discovery may not block the main thread; the one slow call is awaited."""

    def setUp(self) -> None:
        self.source = read(DISCOVERY)

    def test_the_browser_is_main_actor_isolated(self) -> None:
        self.assertRegex(self.source, r"@MainActor\s+public final class DunebotServerBrowser")

    def test_the_search_starts_from_the_main_actor_class(self) -> None:
        declaration = self.source.index("public final class DunebotServerBrowser")
        search = self.source.index("searchForServices(ofType:")
        self.assertGreater(search, declaration,
                           "the search is issued by the @MainActor browser, not a background object")
        start = slice_between(self.source, "public func start() {", "public func stop() {")
        self.assertIn("searchForServices(ofType:", start)
        self.assertIn("browser.delegate = self", start,
                      "delegate callbacks arrive on the run loop this class was created on")

    def test_no_blocking_or_background_primitives(self) -> None:
        code = code_only(self.source)
        for forbidden in ("DispatchQueue", "DispatchSemaphore", "Thread.sleep", ".wait(",
                          "OperationQueue", "sleep("):
            self.assertNotIn(forbidden, code,
                             f"{forbidden} would block a thread that draws the list")

    def test_the_health_probe_is_awaited_inside_a_task(self) -> None:
        probe = body(self.source, "private func probe(_ id: String, base: URL)")
        self.assertIn("Task {", probe)
        self.assertIn("await DunebotHealth.probe(base)", probe,
                      "the request is awaited, never run inline on the main actor")

    def test_the_probe_itself_is_nonisolated_async(self) -> None:
        declaration = self.source.index("public enum DunebotHealth")
        before = self.source[max(0, declaration - 200):declaration]
        self.assertNotIn("@MainActor", before,
                         "the probe is a plain async function, so awaiting it hops off the actor")
        signature = body(self.source, "public static func probe(_ base: URL")
        self.assertIn("async -> HealthAnswer", signature)


class ManualEntryGuards(unittest.TestCase):
    """The form checks the server before the app writes a host record."""

    def setUp(self) -> None:
        self.model = read(MODEL)
        self.mac = read(MAC_SHEET)
        self.mobile = read(MOBILE_SCREEN)

    def test_validation_parses_checks_and_only_then_returns_an_entry(self) -> None:
        validated = body(self.model, "public func validated() async -> ManualServerEntry?")
        parse = validated.index("try ServerAddress.parse(")
        credential = validated.index("throw ServerEntryError.missingToken")
        probe = validated.index("await DunebotHealth.probe(base)")
        entry = validated.index("return ManualServerEntry(")
        self.assertLess(parse, credential, "shape first, then the token")
        self.assertLess(credential, probe, "no request is sent for a form with no token")
        self.assertLess(probe, entry, "the entry exists only after /v1/health answered")

    def test_an_entry_cannot_be_built_from_raw_text_elsewhere(self) -> None:
        appkit = ROOT / "Sources" / "DuneAppKit"
        constructions = sum(read(path).count("ManualServerEntry(address:")
                            for path in appkit.glob("*.swift"))
        self.assertEqual(constructions, 1,
                         "only validated() constructs the thing the pairing verb accepts")
        for surface in (self.mac, self.mobile):
            self.assertNotIn("ManualServerEntry(", surface,
                             "a view receives the entry, it does not build one")

    def test_both_surfaces_validate_before_they_pair(self) -> None:
        mac_submit = body(self.mac, "private func submit() {")
        self.assertLess(mac_submit.index("await model.validated()"),
                        mac_submit.index("try store.pair("),
                        "the Mac cannot store a host that never answered")
        mobile_submit = body(self.mobile, "private func submit() {")
        self.assertLess(mobile_submit.index("await model.validated()"),
                        mobile_submit.index("await app.connectManually("),
                        "the phone cannot store a host that never answered")

    def test_the_mac_rewrites_the_checked_address_for_its_socket_record(self) -> None:
        # `PairingAddress.parse` accepts ws/wss only, so an https health base is translated the same
        # way a scanned `dunebot://` link is. Getting this wrong is a pairing that refuses "https".
        mac_submit = body(self.mac, "private func submit() {")
        self.assertIn("ServerAddress.websocketBase(entry.address)", mac_submit)
        rewrite = body(self.model, "public static func websocketBase(_ address: String)")
        self.assertIn('? "ws" : "wss"', rewrite)

    def test_plain_http_is_refused_outside_loopback(self) -> None:
        self.assertIn("LoopbackHost.isLoopback(host)", self.model)
        self.assertIn("throw ServerEntryError.plaintext", self.model)
        self.assertIn("scheme == \"http\", !LoopbackHost.isLoopback(host)", self.model)

    def test_a_discovered_row_only_fills_the_address(self) -> None:
        choose = body(self.model, "public func choose(_ server: DiscoveredServer)")
        self.assertIn("address = server.address", choose)
        self.assertNotIn("pair", choose)
        self.assertNotIn("save", choose)

    def test_error_copy_is_short_declaratives(self) -> None:
        errors = body(self.model, "public var errorDescription: String? {")
        strings = re.findall(r'return "([^"]+)"', errors)
        self.assertGreaterEqual(len(strings), 5)
        for line in strings:
            self.assertNotIn("!", line, f"no exclamation marks: {line}")
            self.assertNotIn("!!", line)
            self.assertLess(len(line), 130, f"one sentence, not a paragraph: {line}")

    def test_the_phone_insists_on_a_device_id(self) -> None:
        self.assertIn("public let requiresDeviceID: Bool", self.model)
        self.assertIn("throw ServerEntryError.missingDeviceID", self.model)
        self.assertIn("ServerConnectModel(requiresDeviceID: true)", self.mobile,
                      "a refresh token is minted against a device id on this platform")

    def test_a_plain_http_row_says_so_before_a_tap(self) -> None:
        self.assertIn("needsSecureAddress", read(DISCOVERY))
        for surface in (read(MAC_SHEET), read(MOBILE_SCREEN)):
            self.assertIn("server.needsSecureAddress", surface)
            self.assertIn('"Plain HTTP. Pair it by its tailnet name."', surface)

    def test_both_forms_ask_for_an_address_and_a_token(self) -> None:
        for surface in (self.mac, self.mobile):
            self.assertIn('title: "Address"', surface)
            self.assertIn('title: "Device token"', surface)


class Surfaces(unittest.TestCase):
    """Both apps draw the list and the form, and settings can reach them."""

    def test_the_mac_sheet_is_a_settings_surface(self) -> None:
        sheet = read(MAC_SHEET)
        self.assertIn("@MainActor\nstruct ConnectServerSheet: View", sheet)
        self.assertIn("@StateObject private var browser = DunebotServerBrowser()", sheet)
        self.assertIn("@StateObject private var model = ServerConnectModel()", sheet)
        self.assertIn('Text("Servers on your network")', sheet)
        self.assertIn('Text("Add a server by address")', sheet)
        self.assertIn('DuneButton("Connect"', sheet)
        settings = read(MAC_SETTINGS)
        self.assertIn("showConnectServer = true", settings)
        self.assertIn("ConnectServerSheet(store: store)", settings)

    def test_the_phone_screen_is_a_settings_surface(self) -> None:
        screen = read(MOBILE_SCREEN)
        self.assertIn("@MainActor\nstruct ConnectServerScreen: View", screen)
        self.assertIn("@StateObject private var browser = DunebotServerBrowser()", screen)
        self.assertIn('DuneButton("Connect"', screen)
        self.assertIn('sectionHeader("Servers on your network")', screen)
        self.assertIn('sectionHeader("Add a server by address")', screen)
        self.assertIn('navigationTitle("Connect to a server")', screen)
        settings = read(MOBILE_SETTINGS)
        self.assertIn("NavigationLink {\n                ConnectServerScreen()", settings,
                      "the phone reaches it from Settings → Connection")
        self.assertIn('"Connect to a server…"', settings)

    def test_discovery_starts_and_stops_with_the_surface(self) -> None:
        for surface in (read(MAC_SHEET), read(MOBILE_SCREEN)):
            self.assertIn("browser.start()", surface)
            self.assertIn("browser.stop()", surface)

    def test_bonjour_types_are_declared_in_both_app_manifests(self) -> None:
        document = yaml.safe_load(read(ROOT / "project.yml"))
        for target in ("DuneMac", "DuneMobile"):
            properties = document["targets"][target]["info"]["properties"]
            self.assertEqual(properties["NSBonjourServices"], ["_dunebot._tcp", "_http._tcp"],
                             f"{target} must declare the types it browses")
            self.assertTrue(properties["NSAppTransportSecurity"]["NSAllowsLocalNetworking"])

    def test_the_manifests_pick_the_new_files_up_without_an_edit(self) -> None:
        package = read(ROOT / "Package.swift")
        self.assertIn('path: "Sources/DuneAppKit"', package,
                      "SwiftPM compiles every file in the target directory")
        document = yaml.safe_load(read(ROOT / "project.yml"))
        for target, directory in (("DuneMac", "Apps/DuneMac"), ("DuneMobile", "Apps/DuneMobile")):
            self.assertIn(directory, document["targets"][target]["sources"][0]["path"])

    def test_the_docs_name_both_paths_and_the_daemon_task(self) -> None:
        apps = read(ROOT / "docs" / "APPS.md")
        self.assertIn("## Connecting to a server", apps)
        self.assertIn("Servers on your network", apps)
        self.assertIn("Daemon task", apps)
        self.assertIn("_dunebot._tcp", apps)
        dunned = read(ROOT / "docs" / "DUNED.md")
        self.assertIn("mDNS advertising", dunned)
        self.assertIn("daemon task, not built", dunned)


class QRPathUnchanged(unittest.TestCase):
    """The code path keeps every symbol and call site it had before this branch."""

    def test_pairing_link_still_classifies_and_parses(self) -> None:
        link = read(PAIRING_LINK)
        for symbol in ("public static func classify(", "public static func parse(",
                       "case link(PairingLink)", "case codeNeedingHost(String)",
                       "case unusable"):
            self.assertIn(symbol, link)

    def test_the_mac_code_path_still_claims(self) -> None:
        sheet = read(PAIR_HOST_SHEET)
        self.assertIn("switch PairingLink.classify(code, defaultHost: fallbackHost)", sheet)
        self.assertIn("case .codeNeedingHost(let digits):", sheet)
        self.assertIn("PairingClaim.claim(code: link.code,", sheet)
        self.assertIn("try store.pair(urlText: link.websocketBase,", sheet)

    def test_the_phone_code_path_still_scans(self) -> None:
        sheet = read(MOBILE_PAIRING_SHEET)
        self.assertIn("QRScannerView { value in", sheet)
        self.assertIn("let paired = await app.pair(code: code,", sheet)
        environment = read(MAC_ENV)
        self.assertIn("let claim = try await bridge.claim(code: code,", environment)

    def test_the_plaintext_rule_is_still_the_one_it_was(self) -> None:
        address = read(PAIRING_ADDRESS)
        self.assertIn("if scheme == \"ws\", !LoopbackHost.isLoopback(host) {", address)
        self.assertIn("components.scheme = \"wss\"", address)

    def test_the_new_surfaces_do_not_touch_the_code_path(self) -> None:
        for surface in (read(MAC_SHEET), read(MOBILE_SCREEN)):
            code = code_only(surface)
            for forbidden in ("PairingLink", "PairingClaim", "bridge.claim", "QRScannerView",
                              "PairingPayload"):
                self.assertNotIn(forbidden, code,
                                 f"the second door must not reimplement pairing ({forbidden})")


if __name__ == "__main__":
    unittest.main()
