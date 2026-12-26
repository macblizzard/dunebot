"""Three harnesses a bot can be given — and the login each one takes, from the apps.

The owner's ask: `opencode`, `omp` (OhMyPi) and `codex` must each be **choosable per bot**, and each
must be **loggable from the app** — Codex with its own sign-in button, `omp` and `opencode` with a
provider to pick and an API key to type.

The host answers these routes (built in parallel, `feat/three-harnesses`):

```
GET    /v1/providers                        → {drivers:[{id,label,installed,version,transport,
                                                 login:{state,account,setup:{kind,url,code,
                                                 instructions,providers:[{id,label,has_key}]}}}]}
POST   /v1/providers/:id/login              → 202 {login_id,url,code,instructions}
GET    /v1/providers/:id/login/:login_id     → {state,account,detail}
POST   /v1/providers/:id/login/cancel
PUT    /v1/providers/:id/providers/:provider with a key → {provider,mask}
DELETE /v1/providers/:id/providers/:provider → clears it
GET    /v1/providers/:id/models              → that driver's catalogue
```

Swift does not build on this host, so these are text guards over the sources: they pin the wiring (the
route is the host's, the row is a read, the state is drawn three ways, the pending row polls) and the
one rule that cannot regress — **no view ever holds or prints a key**, and a mask is only ever the one
the host wrote.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text(encoding="utf-8")


MAC = read("Apps", "DuneMac", "Views", "ProvidersSettingsTab.swift")
IOS = read("Apps", "DuneMobile", "Views", "ProviderLoginsScreen.swift")
CLIENT = read("Sources", "DuneKit", "BotEventsClient.swift")
MODELS = read("Sources", "DuneKit", "ProviderCredentials.swift")
PICKER = read("Sources", "DuneUI", "HarnessPicker.swift")
ADD = read("Sources", "DuneUI", "BotAdminViews.swift")
MAC_BOT = read("Apps", "DuneMac", "Views", "MacBotSettingsSheet.swift")
IOS_BOT = read("Apps", "DuneMobile", "Views", "BotModelSettingsScreen.swift")
IOS_DOOR = read("Apps", "DuneMobile", "Views", "BotSettingsDoor.swift")
MAC_MODEL = read("Apps", "DuneMac", "Views", "MacModelSheet.swift")
IOS_MODEL = read("Apps", "DuneMobile", "Views", "BotModelSheet.swift")
MAC_SIDEBAR = read("Apps", "DuneMac", "Sidebar", "BotSidebarView.swift")
IOS_LIST = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
APP_MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
POINTER = read("Sources", "DuneKit", "EndlessSessionPointer.swift")
DOCS = read("docs", "APPS.md")


def flat(source: str) -> str:
    """Whitespace collapsed: a call or a route split across lines is still that call."""
    return re.sub(r"\s+", " ", source)


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (so a removed guard fails its own test)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheThreeRowsComeFromTheRoute(unittest.TestCase):
    """The rows are the host's answer, not a list this app keeps."""

    def test_the_client_reads_the_drivers_route(self) -> None:
        body = block(CLIENT, "public func providerCredentials() async throws -> [ProviderDriver] {",
                     "\n    /// `POST /v1/providers/{driver}/login`")
        self.assertTrue(body, "providerCredentials is gone")
        self.assertIn("Self.providersURL(base: endpoint.baseURL)", body)
        self.assertIn('request.httpMethod = "GET"', body)
        self.assertIn('object["drivers"] as? [[String: Any]]', body)
        self.assertIn("rows.compactMap(ProviderDriver.decode)", body)
        # `/v1/providers`, component by component — the harness surface, not the engine catalogue.
        url = block(CLIENT, "public static func providersURL(base: URL) -> URL {", "\n    }")
        self.assertIn('appendingPathComponent("v1")', url)
        self.assertIn('appendingPathComponent("providers")', url)

    def test_each_pane_draws_the_rows_it_was_given(self) -> None:
        # One row per driver the host answered, in the host's order.
        self.assertIn("ForEach(rows) { row in", MAC)
        self.assertIn("ForEach(drivers) { driver in", IOS)
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            self.assertIn("drivers = try await model.providerCredentials()", source, name)
            # No invented roster: the three ids are not hard-coded into a view.
            for literal in ('"opencode"', '"omp"', '"codex"'):
                self.assertNotIn(literal, source, f"{name} hard-codes {literal}")

    def test_the_contract_names_the_three_and_their_flows(self) -> None:
        contract = block(MODELS, "public enum HarnessContract {", "\n}\n")
        self.assertTrue(contract)
        self.assertIn('("opencode", "OpenCode", .providerPicker)', contract)
        self.assertIn('("omp", "OhMyPi", .providerPicker)', contract)
        self.assertIn('("codex", "Codex", .chatgpt)', contract)
        # It is a fallback for a host that names no setup — never a gate on what a host may list.
        self.assertIn("public static func kind(for driver: String) -> HarnessLoginSetupKind?", MODELS)


class TheLoginColumnShowsAllThreeStates(unittest.TestCase):
    """`none`, `pending`, `ready` — three words, three sentences, in both apps."""

    def test_the_model_has_three_states_and_three_sentences(self) -> None:
        state = block(MODELS, "public enum HarnessLoginState: String, Sendable, Equatable {", "\n}")
        for word in ("case none", "case pending", "case ready"):
            self.assertIn(word, state)
        summary = block(MODELS, "public var summary: String {", "return \"Not signed in\"")
        self.assertIn('"Signed in as \\(account)"', MODELS)
        self.assertIn('"Waiting for you"', MODELS)
        self.assertIn('"Not signed in"', MODELS)
        self.assertIn("case .ready", summary)

    def test_both_panes_branch_on_the_state(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            self.assertIn(".login.isReady", source, name)
            self.assertIn(".login.isPending", source, name)
            self.assertIn('"Not signed in"', source, name)
        # The Mac's LOGIN cell is the place the three are drawn, in one chain.
        cell = block(MAC, "private func loginCell(_ row: Row) -> some View {",
                     "/// A waiting flow's one thing to carry")
        self.assertIn("if row.driver.login.isReady {", cell)
        self.assertIn("} else if row.driver.login.isPending {", cell)
        self.assertIn("Text(\"Not signed in\")", cell)
        self.assertIn("row.driver.login.summary", cell)

    def test_a_signed_in_row_names_the_account_not_a_key(self) -> None:
        # `summary` is "Signed in as <account>" and there is no field in the model for a value.
        self.assertIsNone(re.search(r"public let key\b", MODELS))
        self.assertNotIn("public var key", MODELS)


class ThePendingStateCarriesAndPolls(unittest.TestCase):
    """A waiting flow shows the URL or code with a copy button, and the row keeps asking."""

    def test_the_url_or_code_is_shown_with_a_copy_button(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            self.assertIn('HarnessSetupLine(label: "code", value: code, monospaced: true)', source, name)
            self.assertIn('HarnessSetupLine(label: "link", value: url)', source, name)
        line = block(PICKER, "public struct HarnessSetupLine: View {", "static func copy(")
        self.assertTrue(line)
        self.assertIn('Button(copied ? "Copied" : "Copy")', line)
        self.assertIn("HarnessSetupLine.copy(value)", line)
        # The clipboard write is one implementation on both platforms.
        copy = block(PICKER, "static func copy(_ text: String) {", "\n    }")
        self.assertIn("UIPasteboard.general.string = text", copy)
        self.assertIn("NSPasteboard.general.setString(text, forType: .string)", copy)

    def test_each_pane_polls_while_a_row_waits(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            self.assertIn(".task(id: stateSignature) { await pollWhilePending() }", source, name)
            self.assertIn("private var stateSignature: String {", source, name)
            self.assertIn(".login.state.rawValue", source, name)
            loop = block(source, "private func pollWhilePending() async {", "\n    }")
            self.assertTrue(loop, name)
            self.assertIn("drivers.contains(where: { $0.login.isPending })", loop)
            self.assertIn("Task.sleep", loop)
            self.assertIn("await reload()", loop)

    def test_codex_polls_its_status_route_and_flips_without_a_refresh(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            poll = block(source, "private func poll(loginID: String) async {", "\n    }")
            self.assertTrue(poll, f"{name}: no status poll")
            self.assertIn("model.harnessLoginStatus(driver:", poll)
            self.assertIn("Task.sleep", poll)
            self.assertIn("if status.isReady {", poll)
            self.assertIn("await onChanged()", poll)
            # The ticket is the host's handle; the sheet cannot invent one.
            self.assertIn("try await model.startHarnessLogin(driver: driver.driver)", source, name)

    def test_closing_a_waiting_sheet_cancels_it(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            close = block(source, "private func close() {", "\n    }")
            self.assertTrue(close, name)
            self.assertIn("model.cancelHarnessLogin(driver: driver.driver)", close, name)


class ThePickerIsForTheTwoThatTakeOne(unittest.TestCase):
    """A provider picker and a key field for `opencode` and `omp`; a browser flow for `codex`."""

    def test_the_sheets_branch_on_the_kind_the_host_named(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            self.assertIn("private var setupKind: HarnessLoginSetupKind {", source, name)
            self.assertIn("driver.login.setup?.kind ?? HarnessContract.kind(for: driver.driver)",
                          source, name)
            self.assertIn("case .providerPicker:", source, name)
            self.assertIn("case .chatgpt:", source, name)
            # Never an id check: which flow a harness gets is the host's `kind`, not a name match.
            self.assertNotIn('driver.driver == "codex"', source, name)

    def test_the_provider_flow_has_a_picker_and_a_masked_field(self) -> None:
        ends = {"Mac": "// MARK: A harness with no app login", "iPhone": "// MARK: config-file"}
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            flow = block(source, "private var providerFlow: some View {", ends[name])
            self.assertTrue(flow, f"{name}: providerFlow is gone")
            self.assertNotIn("private var chatGPTFlow", flow, name)
            self.assertIn('Picker("Provider", selection: $provider)', flow, name)
            self.assertIn("ForEach(choices)", flow, name)
            self.assertIn('TextField("Or another provider id"', flow, name)
            self.assertIn('SecureField("API key", text: $key)', flow, name)
            # The chosen provider's key is what is written; the host's answer is a mask.
            # The write itself is `save()`'s, one call for both apps' sheets.
            save = block(source, "private func save() async {", "\n    }")
            self.assertIn("model.setHarnessProviderKey(driver: driver.driver", save, name)

    def test_the_chatgpt_flow_has_no_key_field(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            flow = block(source, "private var chatGPTFlow: some View {",
                         "// MARK: opencode and omp")
            self.assertTrue(flow, f"{name}: chatGPTFlow is gone")
            self.assertNotIn("SecureField", flow, name)
            # Both doors are a press, and the press starts the host's flow.
            self.assertIn("await start()", flow, name)
            start = block(source, "private func start() async {", "\n    }")
            self.assertIn("try await model.startHarnessLogin(driver: driver.driver)", start, name)

    def test_a_picker_lists_the_hosts_providers_and_their_keys(self) -> None:
        choice = block(MODELS, "public struct HarnessProviderChoice", "\n}\n")
        self.assertIn("public let id: String", choice)
        self.assertIn("public let label: String", choice)
        self.assertIn("public let hasKey: Bool", choice)
        self.assertIn('row["has_key"]', MODELS)
        # The inventory says a key exists; it never carries one.
        self.assertNotIn("public let key", choice)


class TheHarnessPickerOffersThree(unittest.TestCase):
    """Installed is selectable — signed in or not; uninstalled is disabled with the reason."""

    def test_the_three_arms_of_the_picker_are_the_ones_asked_for(self) -> None:
        self.assertIn("public var isSelectable: Bool { installed }", PICKER)
        note = block(PICKER, "public var note: String {", "\n    }\n")
        self.assertTrue(note)
        self.assertIn('if !installed { return "not installed on this host" }', note)
        self.assertIn('return "not signed in — Sign in in Providers"', note)
        self.assertIn('return "signed in as \\(account)"', note)
        # Installed and signed out is still chosen: only an uninstalled row is disabled.
        self.assertIn(".disabled(!option.isSelectable || !isEnabled)", PICKER)
        self.assertIn('.accessibilityValue(option.note)', PICKER)
        self.assertIn('.accessibilityIdentifier("harness.\\(option.id)")', PICKER)

    def test_the_create_sheet_has_the_picker_and_sends_the_choice(self) -> None:
        self.assertIn("private let onCreate: (String, String, BotFaceChoice?, String?) async throws -> Void",
                      ADD)
        self.assertIn("private let loadHarnesses: () async -> [HarnessOption]", ADD)
        self.assertIn("field(\"Harness\", hint: \"which agent answers as this bot\")", ADD)
        self.assertIn("HarnessPicker(options: harnesses,", ADD)
        # The choice travels to the host as `harness`, and nil means "the host decides".
        self.assertIn("try await onCreate(normalised,", ADD)
        self.assertIn("let options = await loadHarnesses()", ADD)
        self.assertIn("options.first(where: { $0.installed && $0.signedIn })", ADD)
        for name, source in (("Mac", MAC_SIDEBAR), ("iPhone", IOS_LIST)):
            self.assertIn("loadHarnesses: { HarnessOption.options(from:", source, name)
            self.assertIn("harness: harness", source, name)

    def test_the_model_carries_the_harness_through_to_the_route(self) -> None:
        self.assertIn("harness: String? = nil, model: String? = nil) async throws -> String", APP_MODEL)
        self.assertIn("try await client.editBot(bot, persona: nil, model: nil, driver: name)", APP_MODEL)
        # The client writes the field the daemon calls `harness` (with `driver` as its alias).
        self.assertIn('body["harness"] = driver', POINTER)

    def test_both_bot_settings_sheets_have_the_picker(self) -> None:
        self.assertIn("HarnessPicker(options: harnesses,", MAC_BOT)
        self.assertIn("try await model.setBotHarness(chosen, for: bot.id)", MAC_BOT)
        self.assertIn("HarnessPicker(options: harnesses,", IOS_BOT)
        # The phone's sheet takes the write as a closure, and the door supplies it.
        self.assertIn("var chooseHarness: ((String) async throws -> Void)? = nil", IOS_BOT)
        self.assertIn("writeHarness(chosen, save: chooseHarness)", IOS_BOT)
        self.assertIn('SectionCaption("HARNESS")', MAC_BOT)
        self.assertIn('Text("Harness")', IOS_BOT)
        # The phone's door wires the same three closures from the same read.
        self.assertIn("loadHarnesses: {", IOS_DOOR)
        self.assertIn("currentHarness: model.harness(for: bot.id)", IOS_DOOR)
        self.assertIn("chooseHarness: { harness in", IOS_DOOR)


class TheModelSheetFollowsTheHarness(unittest.TestCase):
    """The model list is the bot's harness's own catalogue, and it says which harness that is."""

    def test_the_catalogue_route_is_the_bots_own(self) -> None:
        catalogue = block(APP_MODEL, "public func modelCatalog(for botID: String) async throws -> ModelCatalog {",
                          "\n    /// Take the catalogue's context window")
        self.assertTrue(catalogue)
        self.assertIn("try await client.modelCatalogue(bot: botID)", catalogue)
        self.assertIn("if navigationIsCurrent(epoch, bot: botID) { applyCatalogueWindow(catalogue) }", catalogue)
        self.assertLess(catalogue.index("let epoch = navigationEpoch"),
                        catalogue.index("try await client.modelCatalogue(bot: botID)"))
        self.assertIn("epoch == navigationEpoch && bot == selectedBotID", APP_MODEL)
        self.assertIn("!Task.isCancelled && navigationOwns(epoch, bot: bot)", APP_MODEL)
        self.assertIn('bridgeGET("v1/models?bot=', POINTER)

    def test_a_harness_catalogue_can_be_asked_for_before_a_bot_exists(self) -> None:
        self.assertIn("public func harnessModels(driver: String) async throws -> ModelCatalog {", CLIENT)
        self.assertIn('appendingPathComponent("models")', CLIENT)
        self.assertIn("return ModelCatalog.decode(object)", CLIENT)
        # One decode for both routes, so the two can never disagree.
        self.assertIn("public static func decode(_ object: [String: Any]) -> ModelCatalog {",
                      read("Sources", "DuneKit", "ClientModels.swift"))

    def test_both_model_sheets_name_the_harness(self) -> None:
        for name, source in (("Mac", MAC_MODEL), ("iPhone", IOS_MODEL)):
            self.assertIn('accessibilityIdentifier("modelSheetHarness")', source, name)
            self.assertIn("model.harness(for: bot.id)", source, name)


class NoSecretInAnyView(unittest.TestCase):
    """No key in a view, a label, a log, a tooltip or an error — and no mask this app composed."""

    def test_no_view_can_print_a_value(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS), ("picker", PICKER)):
            for banned in ("print(", "ClientLog", "os_log", "NSLog", "announce("):
                self.assertNotIn(banned, source, f"{name}: {banned}")

    def test_no_view_composes_a_mask(self) -> None:
        # The bullets are the host's mask, echoed; this app never builds one.
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            self.assertNotIn("••••", source, name)
            self.assertNotIn("masked(", source, name)

    def test_the_only_mask_rendered_is_the_hosts(self) -> None:
        # Two sources of a mask and no others: an older host's list, and the answer to a write.
        self.assertIn("credential.mask", MAC)
        self.assertIn("write.mask", MAC)
        self.assertIn("credential.mask", IOS)
        self.assertIn("write.mask", IOS)

    def test_no_accessibility_label_or_tooltip_carries_a_key(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS), ("picker", PICKER)):
            for call in re.findall(r"\.(?:accessibilityLabel|accessibilityValue|help)\(([^)]*)\)", source):
                self.assertNotIn("key", call.lower(), f"{name}: {call}")
                self.assertNotIn("mask", call.lower(), f"{name}: {call}")

    def test_a_write_failure_is_the_hosts_sentence(self) -> None:
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            sentence = block(source, "sentence(for error: Error) -> String {", "\n    }")
            self.assertTrue(sentence, name)
            self.assertIn("return error.localizedDescription", sentence, name)
        # The field is emptied on the way out, success or failure, in both sheets.
        for name, source in (("Mac", MAC), ("iPhone", IOS)):
            save = block(source, "private func save() async {", "\n    }")
            self.assertTrue(save, name)
            self.assertIn('key = ""', save, name)


class TheDocsSayIt(unittest.TestCase):
    def test_one_section_covers_choosing_and_signing_in(self) -> None:
        self.assertIn("## Choosing a harness, and signing each one in", DOCS)
        section = block(DOCS, "## Choosing a harness, and signing each one in", "\n## ")
        for sentence in (
            "**not signed in — Sign in in Agent runtimes**",
            "**not installed on this host**",
            "**Start sign-in**",
            "**masked**",
            "PUT /v1/providers/{id}/providers/{provider}",
        ):
            self.assertIn(sentence, section)


if __name__ == "__main__":
    unittest.main()
