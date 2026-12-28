"""The connect screen, and more than one host after that.

Swift does not build on this host, so these are source guards. They pin the contract the owner
stated, in the order the app walks it:

* a fresh Mac install opens directly on **connect**: the This Mac card installs the host and the
  same screen's account fields create the first account — no commands page, no terminal;
* the phone keeps its two pages — **set up your host** with commands, the host's own `/setup` page
  and **Setup done** — and only then **connect**;
* the connect step posts to the account login route and nowhere invented;
* **no pairing code, sheet or URL appears anywhere on the onboarding path**;
* the address field normalises `host:port` / `http://…` / `https://…` to an origin and refuses a
  path, a query or a space **with a sentence that says so**;
* every failure is the host's own words — 401, unreachable, not a Dunebot host — and not a generic
  "something went wrong";
* the screens keep a remembered-host list, and Settings can add another host later;
* onboarding never runs again for a host that has a credential;
* two saved hosts keep their own credentials and caches, a launch with two asks which, a launch
  with one goes straight in, and a signed-out entry says so.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SOURCES = ROOT / "Sources"
APPS = ROOT / "Apps"
DOCS = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


ADDRESS = read(SOURCES / "DuneKit" / "HostAddress.swift")
ONBOARDING = read(SOURCES / "DuneKit" / "Onboarding.swift")

MAC_VIEW = read(APPS / "DuneMac" / "Onboarding" / "OnboardingView.swift")
MAC_PICKER = read(APPS / "DuneMac" / "Onboarding" / "HostPickerView.swift")
MAC_ROOT = read(APPS / "DuneMac" / "Workspace" / "WorkspaceRoot.swift")
MAC_STORE = read(APPS / "DuneMac" / "Workspace" / "WorkspaceStore.swift")
MAC_SETTINGS = read(APPS / "DuneMac" / "Views" / "MacSettingsView.swift")
MAC_PAIRING_STORE = read(APPS / "DuneMac" / "Pairing" / "PairingStore.swift")
MAC_ADDRESS = read(APPS / "DuneMac" / "Pairing" / "PairingAddress.swift")

MOBILE_VIEW = read(APPS / "DuneMobile" / "Views" / "OnboardingScreen.swift")
MOBILE_PICKER = read(APPS / "DuneMobile" / "Views" / "HostPickerScreen.swift")
MOBILE_APP = read(APPS / "DuneMobile" / "DuneMobileApp.swift")
MOBILE_ENV = read(APPS / "DuneMobile" / "App" / "AppEnvironment.swift")
MOBILE_HOST = read(APPS / "DuneMobile" / "App" / "PairedHost.swift")
MOBILE_SETTINGS = read(APPS / "DuneMobile" / "Views" / "SettingsScreen.swift")

APP_MODEL = read(SOURCES / "DuneAppKit" / "AppModel.swift")

ONBOARDING_PATH = {
    "mac onboarding": MAC_VIEW,
    "mac picker": MAC_PICKER,
    "ios onboarding": MOBILE_VIEW,
    "ios picker": MOBILE_PICKER,
}


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (same helper as the other guards)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class StepOneComesFirst(unittest.TestCase):
    """The phone keeps two pages; the Mac opens on the one screen it can act on."""

    def test_the_phone_flow_starts_on_setting_up_the_host(self):
        flow = block(ONBOARDING, "public struct OnboardingFlow", "/// The words step one puts on screen")
        self.assertIn("public init(step: OnboardingStep = .setUpHost", flow)
        self.assertIn("public static var freshInstall: OnboardingFlow { OnboardingFlow() }", flow)
        self.assertIn("public static var anotherHost: OnboardingFlow {", flow)
        self.assertIn("OnboardingFlow(step: .connect, connectsOnly: true)", flow)

    def test_the_mac_has_no_installation_page(self):
        for gone in ("setUpHostStep", "Setup done", "Step 1 of 2", "Step 2 of 2"):
            self.assertNotIn(gone, MAC_VIEW,
                             f"the Mac onboarding no longer has {gone!r}")
        self.assertIn("connectStep", MAC_VIEW)
        self.assertIn("LocalHostCard(installer: localHost)", MAC_VIEW)
        self.assertNotIn("@State private var current", MAC_VIEW,
                         "no stored current step is left in the Mac view")

    def test_both_shells_read_the_gate_before_anything_else(self):
        # A fresh install is "nothing saved and nothing open" on both platforms, and that is the
        # first branch of the window / the root view.
        self.assertIn("var needsOnboarding: Bool { pairing == nil && savedHosts.isEmpty }", MAC_STORE)
        self.assertIn("var needsOnboarding: Bool { store.host == nil && store.hosts.isEmpty }",
                      MOBILE_ENV)
        self.assertIn("if store.needsOnboarding {\n                OnboardingView(store: store)",
                      MAC_ROOT)
        self.assertIn("if app.needsOnboarding {\n                OnboardingScreen()", MOBILE_APP)

    def test_the_phone_page_is_the_instructions_with_one_primary_button(self):
        ios_step = block(MOBILE_VIEW, "private var setUpPage: some View", "// MARK: - Page two")
        self.assertIn("DuneButton(\"Continue to connect\"", ios_step)
        self.assertIn("OnboardingGuide.composeCommand", ios_step)
        self.assertIn("OnboardingGuide.setupURL", ios_step)
        self.assertNotIn("SecureField", ios_step, "step one asks for nothing")
        self.assertNotIn("DuneButton(\"Connect\"", ios_step)

    def test_every_command_has_a_copy_button(self):
        for name, row in (("mac", block(MAC_VIEW, "struct SetupCommandRow: View", "/// The Tailscale")),
                          ("ios", block(MOBILE_VIEW, "struct MobileSetupCommandRow: View",
                                        "enum OnboardingMotion"))):
            self.assertTrue(row, name)
            self.assertIn('Text(didCopy ? "Copied" : "Copy")', row)
        self.assertIn("pasteboard.setString(command, forType: .string)", MAC_VIEW)
        self.assertIn("UIPasteboard.general.string = command", MOBILE_VIEW)


class SetupDoneGoesToTheConnectStep(unittest.TestCase):
    def test_the_phone_flow_has_exactly_one_way_forward(self):
        flow = block(ONBOARDING, "public struct OnboardingFlow", "/// The words step one puts on screen")
        self.assertIn("public mutating func setupDone() {\n        step = .connect", flow)
        self.assertIn("public var showsConnectForm: Bool { step == .connect }", flow)

    def test_only_the_phone_moves_between_pages(self):
        self.assertIn("withAnimation(OnboardingMotion.page) { current = .connect }", MOBILE_VIEW)
        # The Mac's screen is the form already: no movement, no second page.
        self.assertNotIn("current = .connect", MAC_VIEW)
        self.assertNotIn("setUpHostStep", MAC_VIEW)
        mac_step = block(MAC_VIEW, "private var connectStep: some View", "private var footer")
        # The password row is the secure one; the widget itself lives in the shared field builder.
        self.assertIn('field(title: "Password",', mac_step)
        self.assertIn("secure: true", mac_step)
        self.assertIn('SecureField("", text: text', MAC_VIEW)
        self.assertIn("connectTitle", mac_step)
        ios_step = block(MOBILE_VIEW, "private var connectPage: some View", "/// Addresses this phone")
        self.assertIn("DuneButton(\"Connect\"", ios_step)

    def test_back_is_only_where_there_is_somewhere_to_go_back_to(self):
        flow = block(ONBOARDING, "public struct OnboardingFlow", "/// The words step one puts on screen")
        self.assertIn("public var canGoBack: Bool { step == .connect && !connectsOnly }", flow)
        self.assertIn("if flow.canGoBack {", MOBILE_VIEW)
        self.assertNotIn("Back\"", MAC_VIEW, "the Mac has no page behind it")


class TheConnectStepPostsToTheAccountRoute(unittest.TestCase):
    """No second route, no token exchange, no invented endpoint: `/v1/account/login`."""

    def test_the_views_call_the_one_sign_in_path(self):
        self.assertIn("await store.signIn(host: typedHost, username: typedUser, password: typedPassword)",
                      MAC_VIEW)
        self.assertIn("await app.signIn(host: typedHost, username: typedUser, password: typedPassword)",
                      MOBILE_VIEW)

    def test_that_path_posts_to_the_account_login_route(self):
        for store, client, origin in ((MAC_STORE, "AccountSignInClient(origin: origin)", "origin"),
                                      (MOBILE_ENV, "AccountSignInClient(origin: base)", "base")):
            sign_in = block(store, "func signIn(host rawHost: String", "/// A credential was refused"
                            if store is MOBILE_ENV else "/// Store the record")
            self.assertIn(client, sign_in)
            self.assertIn(f".login(username: username, password: password", sign_in)
        account = read(SOURCES / "DuneKit" / "AccountSession.swift")
        self.assertIn('appendingPathComponent("v1/account/login")', account)

    def test_the_onboarding_views_invent_no_route_of_their_own(self):
        for name, text in ONBOARDING_PATH.items():
            self.assertNotIn("URLSession", text, f"{name} must not talk to the network itself")
            self.assertNotIn("/v1/", text, f"{name} must not name a route")
            self.assertNotIn("httpMethod", text, f"{name} must not build a request")


class NoPairingOnTheOnboardingPath(unittest.TestCase):
    """The whole point: a fresh install never meets a code."""

    def test_no_view_on_the_path_mentions_pairing(self):
        for name, text in ONBOARDING_PATH.items():
            lowered = text.lower()
            for offender in ("pair", "pairing", "dunebot://", "qr"):
                self.assertNotIn(offender, lowered,
                                 f"{name} contains {offender!r} — the onboarding path has no pairing")

    def test_the_guide_has_no_code_to_mint(self):
        # The file's prose says pairing *is gone*; what it must not contain is a way to do it.
        guide = block(ONBOARDING, "public enum OnboardingGuide", "/// \"Is what answered")
        self.assertNotIn("pair", guide.lower())
        self.assertNotIn("dunebot://", ONBOARDING.lower())
        self.assertNotIn("/v1/pair", ONBOARDING.lower())
        self.assertIn('public static let setupPath = "/setup"', guide)

    def test_nothing_is_prefilled_with_a_demo_host_or_a_credential(self):
        for name, text in ONBOARDING_PATH.items():
            self.assertNotIn("demo", text.lower(), name)
            self.assertNotIn("preview-refresh-token", text, name)
            self.assertNotIn("example-password", text, name)
        # The address and the account are the only things a saved row can fill in.
        for name, text in (("mac", MAC_VIEW), ("ios", MOBILE_VIEW)):
            prefill = block(text, "private func prefill()", "private func submit()")
            self.assertIn("host = prefill.address", prefill, name)
            self.assertIn("username = prefill.username ?? \"\"", prefill, name)
            self.assertNotIn("password =", prefill, f"{name} must never prefill a password")


class TheAddressFieldNormalisesAndRefuses(unittest.TestCase):
    """One rule, both apps, and a sentence for every refusal."""

    def test_the_three_accepted_shapes(self):
        self.assertIn("public static func origin(from raw: String) -> Result<URL, Refusal>", ADDRESS)
        parse = block(ADDRESS, "public static func origin(from raw: String)", "/// The string form")
        # A bare `host:port` gets a scheme: https, or http on this machine.
        self.assertIn('text = (looksLoopback(text) ? "http://" : "https://") + text', parse)
        self.assertIn('case "https": scheme = "https"', parse)
        self.assertIn('case "http": scheme = "http"', parse)

    def test_it_normalises_to_an_origin(self):
        parse = block(ADDRESS, "public static func origin(from raw: String)", "/// The string form")
        self.assertIn("components.host = rawHost.lowercased()", parse)
        self.assertIn("components.port = nil", parse, "a default port is dropped")
        self.assertIn('components.percentEncodedPath = ""', parse)

    def test_a_path_a_query_and_a_space_are_refused_with_their_own_sentence(self):
        for case in ("case space", "case path", "case query", "case cleartext", "case empty"):
            self.assertIn(case, ADDRESS)
        self.assertIn("public var sentence: String {", ADDRESS)
        self.assertIn("An address has no spaces", ADDRESS)
        self.assertIn("Leave the path off", ADDRESS)
        self.assertIn("Leave the `?…` off", ADDRESS)
        self.assertIn("has to be `https://`", ADDRESS)

    def test_the_field_shows_the_refusal_and_does_not_send_it(self):
        for name, text in (("mac", MAC_VIEW), ("ios", MOBILE_VIEW)):
            submit = block(text, "private func submit()", "}\n}" if name == "mac" else "/// The paged")
            self.assertIn("case .failure(let refusal) = HostAddress.origin(from: host)", submit, name)
            self.assertIn("fieldNote = refusal.sentence", submit, name)
            # Nothing is sent when the address is refused: the return comes before the call.
            self.assertLess(submit.index("refusal.sentence"), submit.index("signIn(host:"), name)

    def test_both_sign_in_paths_use_the_same_rule(self):
        self.assertIn("case .failure(let refusal):\n            signInNotice = refusal.sentence",
                      MAC_STORE)
        self.assertIn("case .failure(let refusal):\n            signInNotice = refusal.sentence",
                      MOBILE_ENV)
        # And the older normalisers are now thin wrappers, so there is one implementation.
        self.assertIn("guard case .success(let origin) = HostAddress.origin(from: raw) else { return nil }",
                      MAC_ADDRESS)
        self.assertIn("guard case .success(let origin) = HostAddress.origin(from: raw) else { return nil }",
                      MOBILE_HOST)


class FailuresAreTheHostsOwnWords(unittest.TestCase):
    def test_a_wrong_password_is_the_host_s_sentence(self):
        account = read(SOURCES / "DuneKit" / "AccountSession.swift")
        self.assertIn("if let detail, !detail.isEmpty { return detail }", account)

    def test_unreachable_says_so(self):
        self.assertIn("Could not reach that address", ONBOARDING)

    def test_not_a_dunebot_host_is_its_own_answer(self):
        probe = block(ONBOARDING, "public struct HostProbe", "/// One row of a saved-host list")
        self.assertIn('appendingPathComponent("v1/health")', probe)
        self.assertIn("case notDunebot(status: Int?)", probe)
        self.assertIn("it is not a Dunebot host", probe)
        # Checked before the password travels, on both platforms.
        self.assertLess(MAC_STORE.index("HostProbe(origin: origin).check()"),
                        MAC_STORE.index(".login(username: username, password: password)"))
        self.assertLess(MOBILE_ENV.index("HostProbe(origin: base).check()"),
                        MOBILE_ENV.index(".login(username: username, password: password"))


class RememberedHostsExist(unittest.TestCase):
    def test_the_connect_step_lists_saved_hosts(self):
        self.assertIn('Text("Saved hosts")', MAC_VIEW)
        self.assertIn("ForEach(store.hostRows)", MAC_VIEW)
        self.assertIn('SectionCaption("SAVED HOSTS"', MOBILE_VIEW)
        self.assertIn("ForEach(app.savedRows)", MOBILE_VIEW)

    def test_a_row_carries_name_origin_state_and_reach(self):
        row = block(ADDRESS, "public struct SavedHostRow", "/// One row of a saved-host list")
        for field in ("public let origin: String", "public let display: String",
                      "public let username: String?", "public let signedIn: Bool",
                      "public let reach: HostReach"):
            self.assertIn(field, row)
        self.assertIn("public var statusLine: String {", row)
        self.assertIn("public enum HostReach", ADDRESS)
        self.assertIn('if host.hasSuffix(".ts.net") { return .tailnet }', ADDRESS)


class SettingsCanAddAnotherHost(unittest.TestCase):
    def test_the_mac_connection_tab_offers_it(self):
        connection = block(MAC_SETTINGS, "private struct ConnectionSettingsTab: View",
                           "// MARK: - ")
        # No ellipsis on a settings button (2026-12-01), and the name he gave the action.
        self.assertIn('Button("Connect a server") {', connection)
        self.assertIn("store.connectPrefill = nil", connection)
        self.assertIn(".sheet(isPresented: $showAddHost) {\n            OnboardingView(store: store, flow: .anotherHost)",
                      connection)
        # Step one's instructions stay reachable from this screen.
        self.assertIn('DisclosureGroup("Setting up a host"', connection)
        self.assertIn("OnboardingGuide.composeCommand", connection)

    def test_the_phone_connection_section_offers_it(self):
        section = block(MOBILE_SETTINGS, "private var connectionSection: some View", "private func hostRow")
        self.assertIn('Label("Connect a server"', section)
        # Presented by the Settings sheet itself, never from the root behind it.
        self.assertIn("showAddHost = true", section)
        self.assertIn(".sheet(isPresented: $showAddHost) {\n            OnboardingScreen(flow: .anotherHost)",
                      MOBILE_SETTINGS)
        self.assertIn('Label("Setting up a host"', MOBILE_SETTINGS)
        self.assertIn("OnboardingGuide.composeCommand", MOBILE_SETTINGS)

    def test_add_a_host_is_the_connect_step_only(self):
        self.assertNotIn("flow.canGoBack", MAC_VIEW, "the Mac has no earlier page")
        self.assertIn("let connectsOnly: Bool", ONBOARDING)
        self.assertIn("public var showsInstallInstructions: Bool { step == .setUpHost }", ONBOARDING)
        # The sheet presents the flow that starts at `.connect`.
        self.assertIn("flow: .anotherHost", MAC_SETTINGS)
        self.assertIn("flow: .anotherHost", MOBILE_APP)


class OnboardingNeverReturnsForAHostWithACredential(unittest.TestCase):
    def test_the_gate_requires_nothing_saved(self):
        self.assertIn("var needsOnboarding: Bool { pairing == nil && savedHosts.isEmpty }", MAC_STORE)
        self.assertIn("var needsOnboarding: Bool { store.host == nil && store.hosts.isEmpty }",
                      MOBILE_ENV)

    def test_a_saved_host_with_a_credential_is_never_the_onboarding_screen(self):
        # The store only counts a record as a credential when it holds one.
        self.assertIn("var hasCredential: Bool {", MAC_ADDRESS)
        self.assertIn("if isAccount { return true }", MAC_ADDRESS)
        self.assertIn("func hasCredential(_ record: PairedHost) -> Bool", MOBILE_HOST)
        # And the gates are read, not recomputed, by the shells.
        self.assertEqual(MAC_ROOT.count("store.needsOnboarding"), 1)
        self.assertEqual(MOBILE_APP.count("app.needsOnboarding"), 1)


class TwoHostsKeepTheirOwnState(unittest.TestCase):
    def test_the_mac_stores_one_record_per_origin(self):
        store = MAC_PAIRING_STORE
        self.assertIn("func savedAddresses() -> [PairingAddress]", store)
        self.assertIn("func save(_ addresses: [PairingAddress]) -> Storage?", store)
        self.assertIn("var list = savedAddresses().filter { $0.originString != address.originString }",
                      store)
        self.assertIn("func remove(origin: String)", store)
        self.assertIn("static let limit = 8", store)
        # The pre-multi-host record is read once and migrated, not left beside the list.
        self.assertIn('private static let legacyFileName = "pairing.json"', store)
        self.assertIn("deleteLegacy()", store)

    def test_the_phone_keys_the_credential_by_origin(self):
        host = MOBILE_HOST
        self.assertIn('"dunebot.refreshToken.\\(record.baseURL.absoluteString)"', host)
        self.assertIn('"dunebot.accountSession.\\(record.baseURL.absoluteString)"', host)
        self.assertIn("func credential(for record: PairedHost) -> HostCredential.Source?", host)
        self.assertIn("func signOut(_ record: PairedHost)", host)
        self.assertIn("func forget(_ record: PairedHost)", host)

    def test_the_caches_are_keyed_by_origin(self):
        # Mac: the model's cache and the last-opened bot.
        self.assertIn("cache: DuneCacheStore(host: address.originString)", MAC_STORE)
        self.assertIn("pairing?.originString ?? model.hostName", MAC_STORE)
        # Phone: one model, re-pointed when the host changes.
        self.assertIn("public func pointCache(at host: String, name: String? = nil)", APP_MODEL)
        self.assertIn("private var diskCache: DuneCacheStore", APP_MODEL)
        self.assertIn("model.pointCache(at: record.cacheScope, name: record.displayName)",
                      MOBILE_ENV)
        self.assertIn("model.pointCache(at: store.host?.cacheScope ?? host.cacheScope, name: host.displayName)", MOBILE_ENV)
        self.assertIn("var cacheScope: String {", MOBILE_HOST)

    def test_switching_is_a_credential_switch_not_a_rebuild(self):
        mac = block(MAC_STORE, "func activate(_ record: PairingAddress) async -> Bool", "/// The picker's tap")
        self.assertIn("adopt(record)", mac)
        self.assertIn("await connect()", mac)
        self.assertNotIn("unpair", mac, "switching must not revoke the host being left")
        phone = block(MOBILE_ENV, "func activate(_ row: SavedHostRow) async -> Bool", "/// Sign one saved host out")
        self.assertIn("store.activate(record)", phone)
        self.assertIn("await model.stop()", phone, "the old socket stops before the credential changes")
        self.assertNotIn("logout", phone)


class ThePickerAppearsForTwoHostsOnly(unittest.TestCase):
    def test_two_saved_hosts_ask_which_one(self):
        self.assertIn("isHostChoicePending = savedHosts.filter(\\.hasCredential).count > 1", MAC_STORE)
        self.assertIn("isHostChoicePending = store.hosts.filter { store.hasCredential($0) }.count > 1",
                      MOBILE_ENV)
        self.assertIn("guard isPaired, !connectAttempted, !didDisconnectThisRun, !isHostChoicePending",
                      MAC_STORE)
        self.assertIn("guard store.isPaired, !isHostChoicePending else { return }", MOBILE_ENV)
        self.assertIn("else if store.needsHostPicker || store.isHostChoicePending {\n                HostPickerView(store: store)",
                      MAC_ROOT)
        self.assertIn("else if app.needsHostPicker || app.isHostChoicePending {\n                HostPickerScreen()",
                      MOBILE_APP)

    def test_one_saved_host_goes_straight_in(self):
        self.assertIn("var needsHostPicker: Bool { pairing == nil && savedHosts.count > 1 && !needsOnboarding }",
                      MAC_STORE)
        self.assertIn("var needsHostPicker: Bool { store.host == nil && store.hosts.count > 1 }",
                      MOBILE_ENV)

    def test_the_picker_lists_each_host_and_an_add_row(self):
        for name, text in (("mac", MAC_PICKER), ("ios", MOBILE_PICKER)):
            self.assertIn("ForEach(rows)", text, name)
            self.assertIn('"Add another host"', text, name)
            self.assertIn("row.reach", text, name)
            self.assertIn("row.statusLine", text, name)


class ASignedOutEntrySaysSo(unittest.TestCase):
    def test_the_row_has_a_signed_out_state_and_says_it(self):
        self.assertIn('return who.isEmpty ? "signed out — sign in again" : "\\(who) · signed out"',
                      ADDRESS)
        self.assertIn("var signedOutAt: Date? = nil", MAC_ADDRESS)
        self.assertIn("var signedOutAt: Date? = nil", MOBILE_HOST)

    def test_signing_out_keeps_the_row(self):
        self.assertIn("func signedOut(at date: Date = Date()) -> PairingAddress", MAC_ADDRESS)
        mac = block(MAC_STORE, "func signOutSavedHost(_ record: PairingAddress) async {",
                    "/// Forget a saved host outright")
        self.assertIn("pairingStore.save(record.signedOut())", mac)
        self.assertNotIn("pairingStore.remove", mac)
        phone = block(MOBILE_HOST, "func signOut(_ record: PairedHost) {", "/// Forget a host outright")
        self.assertIn("row.signedOutAt = Date()", phone)
        self.assertIn("hosts[index] = row", phone, "the row stays in the roster")

    def test_a_tap_on_a_signed_out_row_opens_the_form(self):
        for name, text, call in (("mac", MAC_PICKER, "store.connect(to: row)"),
                                 ("ios", MOBILE_PICKER, "app.connect(to: row)")):
            pick = block(text, "private func pick(", "}\n}")
            self.assertIn("guard row.signedIn else {", pick, name)
            self.assertIn(call, pick, name)

    def test_connection_offers_sign_out_and_connect_a_new_server(self):
        mac = block(MAC_SETTINGS, "private struct ConnectionSettingsTab: View", "// MARK: - ")
        self.assertIn('Button("Connect a server")', mac)
        self.assertIn('"Sign out"', mac)
        # The pane's three actions, and no fourth row pretending to be a verb.
        self.assertNotIn('Button("Disconnect")', mac)
        self.assertNotIn("isSignInSheetPresented", mac)
        # The phone carries the same three verbs: its pane was left behind when the Mac's was cut
        # down, and offered five rows with two of them the same door.
        phone = block(MOBILE_SETTINGS, "private var connectionSection: some View", "private func hostRow")
        self.assertIn('Label("Connect a server"', phone)
        self.assertIn('Label("Manage Devices"', phone)
        self.assertIn('Label("Sign out"', phone)


class TheDocsSayWhatEachScreenIsFor(unittest.TestCase):
    def test_the_mac_screen_and_the_phone_pages_are_written_down(self):
        self.assertIn("**On the Mac that is the whole flow.**", DOCS)
        self.assertIn("Set up this Mac", DOCS)
        self.assertIn("Create account & connect", DOCS)
        self.assertIn("### 1. Set up your host", DOCS)
        self.assertIn("### 2. Connect", DOCS)
        self.assertIn("Continue to connect", DOCS)
        self.assertIn("LAN HTTP is unencrypted", DOCS)
        self.assertIn("No pairing code is minted, pasted or scanned", DOCS)

    def test_the_limits_are_stated(self):
        self.assertIn("reachable from this device", DOCS)
        self.assertIn("needs Tailscale running on *this device*", DOCS)
        self.assertIn("not a Dunebot host", DOCS)

    def test_the_multi_host_rules_are_stated(self):
        self.assertIn("Several hosts", DOCS)
        self.assertIn("host picker", DOCS)
        self.assertIn("Sign out", DOCS)
        self.assertIn("Add a host", DOCS)


if __name__ == "__main__":
    unittest.main()
