"""Connection state belongs to the host, and a provider id is free-form.

Two owner reports, one branch.

**1. A paired host that answered HTTP was painted "Not connected".** Dunebot 0.1.706 on the owner's
Mac, paired to a containerised host with **no engine at all**: the sidebar listed his bot (`aria —
Dunebot profile`) — so the token, the pairing and `GET /v1/bots` all worked — while the main pane said
`Not connected / Connect to <engine> to load its bots.` with a `Connect` button, and a banner said
`Reconnecting to <engine> — attempt 4.` with `Retry`. `AppModel.start()` already asked
`GET /v1/health` first and set `.connected`, so the answer was being **written over later** by the
engine's relay socket and by `loadSessions`' catch on the engine's `session.list`.

That second channel is gone with the engine: there is no relay socket, no `applyRelayState` funnel,
and no engine session list to fail. `GET /v1/health` is the whole connection: `performStart` sets
`.connected` when it answers, `.failed` with the host's sentence when it does not, and a bounded
launch-recovery probe re-asks until the host answers or the window closes. Nothing else may write a
downgrade.

**2. The provider picker was a fixed list.** `ProviderCatalog.common` (and the web app's `PROVIDERS`)
offered ten ids, so `opencode-go` — a real id `opencode` writes into `auth.json` — could not be picked.
The list is a convenience and now includes it; the typed id wins (one rule, `ProviderCatalog.chosen`,
and `provider_other` over `provider` on the web form), and the masked rows show the id the host
actually stored rather than a display name.

Swift does not build on this host, so these checks read the source — the same method as
`test_harness_only_apps.py`. They fail if the socket starts deciding the connection again, if any
connection sentence names the engine, if the unreachable and empty-roster states collapse into one
silence, or if the picker goes back to being an allowlist.
"""

from __future__ import annotations

import pathlib
import re
import unittest

from _legacy import LEGACY_NAMES

ROOT = pathlib.Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
PANE = (ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationPane.swift").read_text(encoding="utf-8")
SIDEBAR = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift").read_text(encoding="utf-8")
BANNER = (ROOT / "Sources" / "DuneUI" / "ConnectionBanner.swift").read_text(encoding="utf-8")
MOBILE_LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")
MOBILE_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
PAIRING = (ROOT / "Apps" / "DuneMac" / "Pairing" / "PairingAddress.swift").read_text(encoding="utf-8")
PAIRED_HOST = (ROOT / "Apps" / "DuneMobile" / "App" / "PairedHost.swift").read_text(encoding="utf-8")
CATALOG = (ROOT / "Sources" / "DuneKit" / "ProviderCredentials.swift").read_text(encoding="utf-8")
MAC_PROVIDERS = (ROOT / "Apps" / "DuneMac" / "Views" / "ProvidersSettingsTab.swift").read_text(encoding="utf-8")
MOBILE_PROVIDERS = (ROOT / "Apps" / "DuneMobile" / "Views" / "ProviderLoginsScreen.swift").read_text(encoding="utf-8")
WEB = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
CREDENTIALS = (ROOT / "duned" / "src" / "harness" / "credentials.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising, so a removed guard fails the check that names it rather than the
    import of the whole file — the other checks are about code that is still there.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def copy_strings(source: str) -> list[str]:
    """Every double-quoted literal in a Swift file, as text (no escape decoding).

    Copy sweeps need the literals alone: `hostName` and `harnessRoster` are symbols, and a symbol is
    not a sentence a person reads.
    """
    return re.findall(r'"((?:[^"\\]|\\.)*)"', source)


START = block(MODEL, "private func performStart() async {",
              "/// `GET /v1/health` through the HTTP client's own endpoint.")


class HealthDecidesTheConnection(unittest.TestCase):
    def test_a_failed_launch_keeps_asking_in_the_background(self):
        # A cold start's first dial can lose a race with the phone's own network stack. The
        # failure is still reported at once, but the app now heals itself instead of waiting for
        # a force-quit: a bounded probe re-runs the one start pass when the host answers.
        wrapper = block(MODEL, "public func start() async {", "private func performStart() async {")
        self.assertTrue(wrapper, "start() is the single-flight door")
        self.assertIn("if let inFlight = startTask {", wrapper)
        self.assertIn("await inFlight.value", wrapper)
        self.assertIn("scheduleLaunchRecovery()", START,
                      "a launch that reached nothing must schedule the heal")
        self.assertIn("private func scheduleLaunchRecovery() {", MODEL)
        self.assertIn("if self.startTask != nil { continue }", MODEL,
                      "the probe must not race a pass that already owns the question")
        self.assertIn("await self.start()", MODEL)
        self.assertIn("launchRecoveryTask?.cancel()", MODEL,
                      "a deliberate disconnect stops the heal")

    def test_start_asks_health_first_and_a_200_is_connected(self):
        self.assertIn("hostReachable = await probeHost()", START)
        self.assertIn("if hostReachable {", START)
        self.assertIn("connection = .connected", START)
        # `hostReachable` is published, so the launch gate and the views read one answer.
        self.assertIn("public private(set) var hostReachable = false", MODEL)
        # One route, one bearer: health is the client's own call, not a socket probe.
        events = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
        self.assertIn("public func health() async throws -> Bool", events)

    def test_no_second_channel_can_write_a_downgrade(self):
        # The relay socket, its attempt ladder and `applyRelayState` went with the engine. There is
        # no other writer of a live-ish state: `.reconnecting` has no producer in the model, and the
        # two places that touch `connection` are the start pass, the deliberate stop, and a retry.
        self.assertFalse("applyRelayState" in MODEL,
                         "the relay funnel is the engine transport's, and that transport is gone")
        self.assertFalse("connection = .reconnecting" in MODEL,
                         "nothing reconnects a channel that no longer exists")
        writers = [line.strip() for line in MODEL.splitlines()
                   if "connection = ." in line and "case .failed(let why)" not in line]
        for line in writers:
            self.assertRegex(line, r"connection = \.(connecting|connected|failed\(|offline)")

    def test_no_relay_reconnect_when_the_host_answered(self):
        # The banner's vocabulary still maps `.reconnecting` to a banner, but health never produces
        # the state, so an answered host never reaches it.
        self.assertIn("case .reconnecting(let attempt): return .reconnecting(attempt: attempt)", BANNER)
        self.assertIn("case .connecting: return .connecting", BANNER)
        self.assertIn("case .open, .idle: return nil", BANNER)
        # `Retry` is the banner's, and the banner is drawn from `connection`: an answered host never
        # reaches it. Assert the view's own gate so a caller cannot paint one anyway.
        self.assertIn("return ConnectionBanner.kind(for: model.connection.transportState)", PANE)
        self.assertIn("if case .failed = model.connection { return nil }", PANE)

    def test_a_host_that_is_really_unreachable_still_says_so_and_offers_retry(self):
        # The launch pass asks health; a failure is reported at once, named after the host, and a
        # bounded recovery probe keeps asking so a cold start heals itself.
        self.assertIn("is not answering", START)
        self.assertIn("connection = .failed(", START)
        self.assertIn("scheduleLaunchRecovery()", START)
        self.assertIn("private static let launchRecoveryWindow: TimeInterval = 60", MODEL)
        self.assertIn("private static let launchRecoveryBeat: TimeInterval = 3", MODEL)
        self.assertIn("let reachable = await self.probeHost()", MODEL)
        # The retry the person can press, in both shells.
        self.assertIn('TextButton("Retry now"', BANNER)
        self.assertIn('"Try again"', SIDEBAR)
        self.assertIn("Task { await store.reconnect() }", SIDEBAR)
        # And the notice above the composer: an unreachable host is retried, not re-paired.
        notice = block(PANE, "if case .failed(let why) = model.connection, store.isPaired {",
                       "ApprovalInbox(model: model, store: store)")
        self.assertIn("if model.hostReachable {", notice)
        self.assertIn('MacInlineNotice(message: why, actionTitle: "Try again")', notice)
        self.assertIn("Task { await store.reconnect() }", notice)


class NoEngineNameInConnectionCopy(unittest.TestCase):
    """Sweep: no connection or onboarding sentence may name the engine."""

    # Built from the one place the needle is spelled (`Tests/_legacy.py`), so this guard and
    # `test_no_legacy_name` can never disagree about which word they are looking for.
    ENGINE = re.compile(re.escape(LEGACY_NAMES[0]), re.IGNORECASE)

    def test_no_string_literal_names_the_engine(self):
        offenders = []
        for path in sorted(list((ROOT / "Apps").rglob("*.swift")) + list((ROOT / "Sources").rglob("*.swift"))):
            for literal in copy_strings(path.read_text(encoding="utf-8")):
                if self.ENGINE.search(literal):
                    offenders.append(f"{path.relative_to(ROOT)}: {literal}")
        self.assertEqual(offenders, [], "connection copy names the paired host, never the engine")

    def test_the_engine_named_sentences_are_gone(self):
        for gone in ("to load its bots",
                     f"Connect to {LEGACY_NAMES[0]}",
                     f"Reconnecting to {LEGACY_NAMES[0]}",
                     "listed no profiles", "The gateway answered"):
            for name, source in (("ConversationPane", PANE), ("BotSidebarView", SIDEBAR),
                                 ("BotListScreen", MOBILE_LIST), ("SettingsScreen", MOBILE_SETTINGS),
                                 ("ConnectionBanner", BANNER)):
                self.assertNotIn(gone, source, f"{name} still says {gone!r}")

    def test_the_new_sentences_name_the_paired_host(self):
        # The pane, the sidebar and the phone all speak about the host they are paired to.
        self.assertIn('private var host: String { store.pairing?.displayHost ?? model.hostName }', PANE)
        self.assertIn('"\\(host) isn\'t answering', PANE)
        self.assertIn('"Check that \\(host) is reachable on the tailnet, then try again."', PANE)
        self.assertIn('private var host: String { store.pairing?.displayHost ?? model.hostName }', SIDEBAR)
        self.assertIn('"\\(host) isn\'t answering. Check that it is reachable, then try again."', SIDEBAR)


class EmptyRosterHasItsOwnMessage(unittest.TestCase):
    def test_both_shells_say_no_bots_yet(self):
        self.assertIn('Text("No bots yet")', SIDEBAR)
        self.assertIn('SectionCaption("NO BOTS YET")', SIDEBAR)
        self.assertIn('Text("No bots yet")', MOBILE_LIST)
        self.assertIn('if model.bots.isEmpty { return "No bots yet" }', PANE)

    def test_the_empty_roster_points_at_settings_and_the_plus_menu(self):
        # The owner's correction (2026-12-07): the first bot is made in the app — a provider signed
        # in under Settings, then the ＋ — so the host's web app is not the door and no button may
        # send anyone to it. The page itself still exists on the daemon; this app just never points
        # at it from an empty roster.
        sentence = ("Sign in to an agent runtime in Settings → Agent runtimes, "
                    "then create your first bot from the + menu.")
        self.assertIn(sentence, PANE)
        self.assertIn(sentence, SIDEBAR)
        self.assertIn(sentence, MOBILE_LIST)
        for name, source in (("ConversationPane", PANE), ("BotSidebarView", SIDEBAR),
                             ("BotListScreen", MOBILE_LIST)):
            self.assertNotIn("Create a bot in the web app", source, f"{name} still offers it")
            self.assertNotIn("Open the web app", source, f"{name} still offers it")
            self.assertNotIn("has no bots yet. Create one in", source, f"{name} still says it")
        # A derivation kept for a button that no longer exists is dead code waiting to be reused.
        self.assertNotIn("webAppURL", PAIRING)
        self.assertNotIn("webAppURL", PAIRED_HOST)
        self.assertIn('"/app/bots"', WEB)

    def test_an_unreachable_host_is_a_different_state_from_an_empty_roster(self):
        # Unreachable: a retry, named after the host.
        self.assertIn("} else if unreachable {", PANE)
        self.assertIn('DuneButton("Try again",', PANE)
        # Empty roster: no Connect button, because there is nothing to connect to.
        empty = block(PANE, "} else if model.bots.isEmpty {", "} else if model.selectedBotID != nil")
        self.assertNotIn('"Connect"', empty)
        self.assertIn('"Check again"', empty)


class TheProviderIdIsFreeForm(unittest.TestCase):
    def test_opencode_go_is_a_suggestion(self):
        common = block(CATALOG, "public static let common: [String] = [", "]")
        self.assertIn('"opencode-go"', common)
        # The rest of the shipped suggestions stay: this adds, it does not replace.
        for kept in ("anthropic", "openai", "google", "github-copilot", "openrouter",
                     "xai", "deepseek", "groq", "mistral", "azure"):
            self.assertIn(f'"{kept}"', common)
        web_list = block(WEB, "const PROVIDERS: &[&str] = &[", "];")
        self.assertIn('"opencode-go"', web_list)

    def test_a_typed_id_overrides_the_suggestion(self):
        chosen = block(CATALOG, "public static func chosen(picked: String, typed: String) -> String {", "\n}")
        self.assertIn("let other = typed.trimmingCharacters(in: .whitespacesAndNewlines)", chosen)
        self.assertIn("return other.isEmpty ? picked : other", chosen)
        # Both sheets ask the one function, so neither can drift.
        for name, source in (("ProvidersSettingsTab", MAC_PROVIDERS),
                             ("ProviderLoginsScreen", MOBILE_PROVIDERS)):
            self.assertIn("ProviderCatalog.chosen(picked: provider, typed: otherProvider)", source,
                          f"{name} must use the shared rule")
        # The web form: the typed field wins over the select.
        self.assertIn('let provider = if typed.is_empty() { picked } else { typed };', WEB)

    def test_the_stored_id_is_what_the_list_shows(self):
        # The list rows draw the provider id, not a display name that would hide which one it is.
        # On the Mac it is the login column's first line, through `accountLine` — the one function
        # that decides whether the owner's label needs saying at all. (It was `maskLine`, which put
        # the id and the mask on one run of text in the middle of the row; the table draws the
        # account above its mask now, so the id keeps its own line and still appears once.)
        self.assertIn(
            "static func accountLine(driver: ProviderDriver, credential: ProviderCredential) -> String",
            MAC_PROVIDERS)
        self.assertIn("Text(Self.accountLine(driver: row.driver, credential: credential))", MAC_PROVIDERS)
        self.assertIn("Text(credential.mask)", MAC_PROVIDERS)
        self.assertNotIn("Text(credential.provider)", MAC_PROVIDERS,
                         "the id is drawn once, by `accountLine` — never beside its own mask as well")
        mobile_row = block(MOBILE_PROVIDERS, "ForEach(driver.credentials) { credential in", "Spacer(minLength: 4)")
        self.assertIn("Text(credential.provider)", mobile_row)
        # And after a save, the host's own answer is printed beside its mask — the id it stored and
        # the mask it wrote, never a value.
        self.assertIn('Text("\\(write.provider) · \\(write.mask)")', MAC_PROVIDERS)
        self.assertIn('Text("\\(write.provider) · \\(write.mask)")', MOBILE_PROVIDERS)
        # The web table's first column is the stored id, straight from `auth.json`'s key.
        self.assertIn('td class="mono" { (entry.provider) }', WEB)

    def test_the_web_form_accepts_a_free_form_id(self):
        self.assertIn('input type="text" name="provider_other"', WEB)
        self.assertIn('option value="" { "Other — type it below" }', WEB)
        self.assertIn('form.get("provider_other").map(|s| s.trim())', WEB)

    def test_the_daemon_checks_the_shape_never_the_membership(self):
        check = block(CREDENTIALS, "fn check_provider(provider: &str) -> Result<(), CredentialError> {", "fn check_key")
        self.assertIn("valid_provider(provider)", check)
        shape = block(CREDENTIALS, "pub fn valid_provider(id: &str) -> bool {", "fn check_provider")
        self.assertIn("MAX_PROVIDER_CHARS", shape)
        self.assertNotIn("PROVIDERS", shape, "a slug is judged by its shape, not by a list")
        # `PROVIDERS` is the picker's list and lives only in the web module.
        self.assertFalse("PROVIDERS" in CREDENTIALS,
                         "the daemon must not consult the picker's suggestions")
        # And the sheet's text field is offered beside the picker in both apps.
        for name, source in (("ProvidersSettingsTab", MAC_PROVIDERS),
                             ("ProviderLoginsScreen", MOBILE_PROVIDERS)):
            self.assertIn('TextField("Or another provider id", text: $otherProvider)', source, name)


class TheDocsSayWhatTheCodeDoes(unittest.TestCase):
    def test_health_not_the_relay_is_the_connection(self):
        # The relay is gone; the doc names health as the one authority and says what a real outage
        # still does differently from a dropped stream.
        flat = " ".join(DOCS.split())
        self.assertIn("Connection state comes from host health.", flat)
        self.assertIn("`hostReachable` is the authority from then on", flat)
        self.assertIn("A genuinely unreachable host still says so", flat)
        self.assertNotIn("applyRelayState", DOCS,
                         "the relay funnel is the deleted engine transport's")

    def test_any_provider_id_opencode_accepts_can_be_configured(self):
        self.assertIn("**Any provider id `opencode` accepts can be configured.**", DOCS)
        self.assertIn("**the typed id wins**", DOCS)
        self.assertIn("`opencode-go`", DOCS)


if __name__ == "__main__":
    unittest.main()
