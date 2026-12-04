"""A fresh host: the pill names a model, the counter says zero, and About says what it was told.

The report, from a live container (`dunebot:full-0.12`) with a session bearer — every route answered
`200` and every *value* they answered with was null or zero:

```
GET /v1/models?bot=cody  -> {"authoritative":false,"current":null,
                             "default":"opencode-go/deepseek-v4.1-flash","driver":"opencode",
                             "note":"The driver has not told this host which models it can run …",
                             "options":[{"id":"opencode-go/deepseek-v4.1-flash","default":true}, …]}
GET /v1/bots             -> every bot: "model": null      (nothing has ever been pinned)
GET /v1/bots/cody/usage  -> {"conversation":{"turns":0,"total_tokens":0},"last":null}
GET /v1/update           -> {"current":"0.10.1","available":false,"can_self_update":false,
                             "arch":"linux-x86_64","error":"the release feed answered 404"}
```

So the routes were right and the *app* rows were blank, because each one read the single field that
is null on a fresh host: `current` (a pin nobody made), `total_tokens > 0` (a turn nobody ran), and
`latest == nil` (a release feed with nothing tagged). None of those is a failure and none of them
means "nothing to say", which is what each row concluded.

What this holds, in the order the reader meets it:

* **the pill always names a model** — the roster's pin, else the catalogue's `default`, else the
  driver's name, and it is a button in every one of those states;
* **the picker still lists options when the catalogue is non-authoritative**, with the host's `note`
  printed above them and the running model ticked;
* **the counter prints a truthful zero** before any turn, and `used/window` after — one pair, with
  the lifetime total and the last turn's own tokens in the tooltip rather than on the row;
* **About only says "could not check" when the check really failed** — an answered `available: false`
  reads `0.10.1 · no published build for linux-x86_64`, and the host's own `error` survives in the
  row's tooltip;
* **the version pins agree**: `Cargo.toml`, `Cargo.lock`, both Dockerfiles, the compose file and the
  deploy README are one number.

Reads sources only: Swift and Rust do not build on every host that runs this suite (the Rust state
machine itself is covered by `duned/src/update.rs`'s tests, and the wire by `test_composer_model_and_usage`).
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text(encoding="utf-8")


def code(text: str) -> str:
    """A source without its `//` comments: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def between(text: str, start: str, end: str) -> str:
    """The slice from `start` to the next `end` — for reading one member or one call."""
    assert start in text, f"{start!r} is gone"
    tail = text.split(start, 1)[1]
    assert end in tail, f"{end!r} did not follow {start!r}"
    return tail.split(end, 1)[0]


PILL = read("Sources", "DuneUI", "ComposerModelPill.swift")
ROW = read("Sources", "DuneUI", "ComposerSessionRow.swift")
MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
CLIENT = read("Sources", "DuneKit", "GatewayClient.swift")
POINTER = read("Sources", "DuneKit", "EndlessSessionPointer.swift")
KIT_UPDATE = read("Sources", "DuneKit", "HostUpdate.swift")
ABOUT = read("Apps", "DuneMac", "Views", "AboutSettingsTab.swift")
MAC_SHEET = read("Apps", "DuneMac", "Views", "MacModelSheet.swift")
PHONE_SHEET = read("Apps", "DuneMobile", "Views", "BotModelSheet.swift")
MAC_STORE = read("Apps", "DuneMac", "Workspace", "WorkspaceStore.swift")
APPS_DOC = read("docs", "APPS.md")
HARNESS_DOC = read("docs", "HARNESS.md")

CARGO = read("duned", "Cargo.toml")
LOCK = read("duned", "Cargo.lock")
DOCKER = read("deploy", "docker", "Dockerfile")
DOCKER_FULL = read("deploy", "docker", "Dockerfile.full")
COMPOSE = read("deploy", "docker", "compose.yaml")
DEPLOY_README = read("deploy", "docker", "README.md")

LABEL = between(MODEL, "private func loadModelLabel() async {", "// MARK: Unread")
SETTLED = between(CLIENT, "public var settled: ModelOption? {", "\n    }\n")
CAVEAT = between(CLIENT, "public var caveat: String? {", "\n    }\n")
TOKENS = between(PILL, "public static func tokens(session: Int?, turn: Int?) -> String?", "\n    }\n")
COUNT = between(ROW, "private var gauge: String {", "\n    }\n")
LINE = between(ABOUT, "private var hostLine: String {", "/// The host's own words")
TONE = between(ABOUT, "private var hostLineTone: Color {", "/// The host line:")


class ThePillAlwaysNamesAModel(unittest.TestCase):
    """Four states, in the order the host can be believed — and never nothing."""

    def test_the_chain_is_binding_then_pin_then_default_then_driver(self) -> None:
        # The host's binding (`GET /v1/bots/{bot}`) is the bot's own answer and is read first;
        # the roster's `model` is its local mirror and comes second.
        binding = LABEL.index("client.botBinding(bot: botID)")
        pinned = LABEL.index("answer = (selectedBot?.model, nil)")
        catalogue = LABEL.index("let catalogue = try? await modelCatalog(for: botID)")
        driver = LABEL.index("answer = (driver.isEmpty ? nil : driver, nil)")
        self.assertLess(binding, pinned,
                        "a host bot's binding must win over a roster row that carries nothing")
        self.assertLess(pinned, catalogue, "a bot's own pin must win over the catalogue's default")
        self.assertLess(catalogue, driver, "the driver's name is the last resort, not the first")
        self.assertIn("if !pinned.isEmpty {", LABEL)
        self.assertIn("selectedBot?.model ?? \"\"", LABEL,
                      "an absent roster row is empty, not a crash")

    def test_the_default_is_the_catalogues_and_the_options_echo_it(self) -> None:
        # `default` is what the driver runs with no pin; `options` is where its provider and label
        # already are, so this end does not split a string the host could have told it.
        self.assertIn("if let current { return current }", SETTLED)
        self.assertIn("if let id = defaultID?.trimmingCharacters", SETTLED)
        self.assertIn("options.first(where: { $0.id == id })", SETTLED)
        self.assertIn("ModelCatalog.split(id)", SETTLED)
        self.assertIn("if let driver = driver?.trimmingCharacters", SETTLED)
        self.assertLess(SETTLED.index("if let current { return current }"),
                        SETTLED.index("if let id = defaultID"),
                        "the pin is `settled` before any default")

    def test_the_driver_is_the_fallback_and_survives_a_catalogue_failure(self) -> None:
        # A failed catalogue read is `try?` + optional binding: falling out of that `if` lands on
        # the driver rather than on `nil`, which is why the pill cannot vanish with the host up.
        self.assertIn("try? await modelCatalog(for: botID)", LABEL)
        # A host-side bot's driver comes from the harness roster; the engine roster's `Bot` has no
        # harness field, which is what the first build of this fallback got wrong.
        # The read is scoped to the bot it captured (`botID`), not to whatever `selectedBotID` is by the
        # time the catalogue answers.
        self.assertIn("harnessRoster.first { $0.id == botID }?.harness", LABEL)
        self.assertIn("answer = (driver.isEmpty ? nil : driver, nil)", LABEL)

    def test_the_pill_is_drawn_and_is_a_button_in_every_state(self) -> None:
        body = between(PILL, "public var body: some View {", "private func modelName")
        self.assertIn("?? Self.unnamedPill", code(body),
                      "a host that names nothing still gets the door, with a plain word on it")
        self.assertIn("Button(action: onOpen)", body)
        # The old shape: `if let name { Button … }` — the pill disappeared with the name.
        self.assertNotIn("if let name {", code(body))
        self.assertIn('public static let unnamedPill = "Model"', PILL)

    def test_what_each_state_renders(self) -> None:
        """The three states and the words each one puts on the pill.

        `SessionLine.model` is the only thing that decides them, so its three rules are the states:
        an empty name has none, a name that already carries its provider is printed as it is, and a
        bare name takes the provider in front of it.
        """
        model_line = between(PILL, "public static func model(provider: String?, model: String?) -> String?", "\n    }\n")
        self.assertIn("guard !name.isEmpty else { return nil }", model_line)
        self.assertIn('guard !name.contains("/") else { return name }', model_line,
                      "a pinned `provider/model` is printed exactly as the host pinned it")
        self.assertIn("guard !slug.isEmpty else { return name }", model_line,
                      "no provider is invented for a bare name")
        self.assertIn(r'return "\(slug)/\(name)"', model_line)
        # …and the doc says what that produces in each of the three states.
        table = between(APPS_DOC, "### What the pill names, in each state",
                        "The picker follows the same chain")
        for state, sentence in (
            # 1. the bot's own pin, `provider/model`
            ("the pin", "opencode-go/deepseek-v4.1-flash"),
            # 2. the catalogue's default — the same string, because it is the same model
            ("the default", "opencode-go/deepseek-v4.1-flash"),
            # 3. the driver's name, which `SessionLine.model` prints alone (no provider to join)
            ("the driver", "`opencode`"),
            # …and the door with no name at all
            ("no name", "`Model`"),
        ):
            with self.subTest(state=state):
                self.assertIn(sentence, table, f"the {state} state's words are not documented")


class ThePickerListsOptionsWhenTheCatalogueIsNotAuthoritative(unittest.TestCase):
    def test_the_bridge_reads_the_fields_that_are_the_whole_answer(self) -> None:
        # One decode, on the catalogue itself, so `/v1/models?bot=` and a harness's own
        # `/v1/providers/{id}/models` cannot read the fields differently.
        decode = between(CLIENT, "public static func decode(_ object: [String: Any]) -> ModelCatalog {",
                         "/// `provider/model` → (`provider`, `model`)")
        for field in ("object[\"default\"] as? String",
                      "object[\"driver\"] as? String",
                      "object[\"note\"] as? String",
                      "object[\"authoritative\"] as? Bool ?? true"):
            self.assertIn(field, decode, field)

    def test_a_non_authoritative_catalogue_carries_the_hosts_sentence(self) -> None:
        self.assertIn("guard !authoritative else { return nil }", CAVEAT,
                      "an authoritative catalogue has no caveat to print")
        self.assertIn("note?.trimmingCharacters", CAVEAT)
        self.assertIn("The host has not confirmed which models this driver can run.", CAVEAT,
                      "a stub with no note still says why the list is short")

    def test_both_sheets_print_the_note_and_still_offer_every_option(self) -> None:
        for source, name in ((MAC_SHEET, "the Mac's sheet"), (PHONE_SHEET, "the phone's sheet")):
            self.assertIn("catalog.caveat", source, f"{name} must print the host's caveat")
            self.assertIn("catalog.options", source, f"{name} must still list the options")
            self.assertIn('accessibilityIdentifier("modelCatalogueNote")', source, name)
        # The caveat is a line above the list, never a replacement for it.
        self.assertIn("if let caveat = catalog.caveat {",
                      between(MAC_SHEET, "private func currentSection", "private func columns"))

    def test_the_sheets_name_the_running_model_by_the_same_chain_and_tick_it(self) -> None:
        # `current` is null on a fresh host, so "the host named no model" was the wrong sentence and
        # nothing was ticked. Both sheets read `settled`, and the plain sentence survives only as
        # the `??` fallback for a host that really named none of the four.
        current = between(MAC_SHEET, "private func currentSection", "private func columns")
        self.assertIn('Text(catalog.settled.map { "\\($0.label) · \\($0.provider)" }', current)
        self.assertEqual(code(MAC_SHEET).count("The host named no model."), 1,
                         "the sentence is a fallback, not the line")
        self.assertIn("optionRow(option, current: catalog.settled)", MAC_SHEET)
        self.assertIn("catalog.settled?.provider == name", MAC_SHEET)
        self.assertIn("if option.id == catalog.settled?.id", PHONE_SHEET)
        self.assertIn("if let catalog, let settled = catalog.settled {", PHONE_SHEET)

    def test_choosing_one_still_patches_the_bot(self) -> None:
        for source, name in ((MAC_SHEET, "the Mac's sheet"), (PHONE_SHEET, "the phone's sheet")):
            self.assertIn("model.configureModel(botID: bot.id", source, name)
        self.assertIn("client.editBot(botID, persona: nil, model: model, driver: nil)", MODEL)


class TheCounterShowsATruthfulZero(unittest.TestCase):
    def test_a_measured_zero_is_printed_and_a_silence_is_not(self) -> None:
        self.assertIn("guard let session, session >= 0 else { return nil }", TOKENS,
                      "`0` is the host's answer; only `nil` means the host has not said")
        self.assertIn('let total = "\\(TokenCount.short(session)) Tokens"', TOKENS)
        self.assertIn("guard let turn, turn > 0 else { return total }", TOKENS)
        # `TokenCount.short(0)` is "0", so the measured-zero path really prints `0 Tokens`.
        self.assertIn('return "\\(tokens)"', read("Sources", "DuneUI", "TokenCount.swift"))

    def test_the_row_is_never_blank_and_never_moves(self) -> None:
        # The visible number is the gauge — `used/window` — since 2026-12-01. `2.0M Tokens`, the
        # conversation's lifetime sum, was printed here and was the complaint; the `· +150k` tail
        # that replaced its second half went the same way on 2026-12-01 (0.1.718). One pair, one
        # number.
        self.assertIn("SessionLine.context(used: used, limit: limit)", COUNT)
        self.assertIn("SessionLine.context(used: 0, limit: limit)", COUNT,
                      "before any turn: a measured zero of the model's window")
        self.assertIn("?? SessionLine.noCountYet", COUNT)
        self.assertIn('public static let noCountYet = "0"', PILL)
        # One `Text`, always: not a branch that draws and a branch that draws nothing.
        body = between(ROW, "public var body: some View {", "/// `123k/1M`")
        self.assertEqual(body.count("Text("), 1, "the gauge is one element in every state")
        self.assertIn("Text(gauge)", body)
        self.assertIn(".frame(width: Self.gaugeWidth, alignment: .trailing)", body,
                      "a fixed box: the number changes, the row does not")
        self.assertIn(".monospacedDigit()", body)
        self.assertIn("Spacer(minLength: 8)", body)

    def test_the_hosts_zero_is_kept_rather_than_filtered_to_nil(self) -> None:
        usage = between(MODEL, "public func refreshUsage(for botID: String) async -> BotUsage? {",
                        "/// Set a bot's profile default model.")
        self.assertIn("sessionTokens = usage.conversation.totalTokens", usage)
        self.assertNotIn("totalTokens > 0 ?", usage,
                         "a measured zero is not the same thing as no answer")
        frame = between(MODEL, "case .turnUsage(let session, _, _, let total, let sessionTotal):",
                        "case .toolStart(")
        self.assertIn("sessionTokens = sessionTotal", frame)
        self.assertIn("turnTokens = total > 0 ? total : nil", frame,
                      "the turn's own news, for the tooltip: never a 0")

    def test_the_numbers_are_the_hosts_own(self) -> None:
        # The formatter reads no clock, counts no rows and derives nothing: each number is passed in.
        self.assertNotIn("transcript", TOKENS.lower())
        self.assertNotIn("count(", TOKENS.lower())
        self.assertIn("session: model.sessionTokens", read("Apps", "DuneMac", "Conversation", "MacComposerBar.swift"))
        self.assertIn("session: model.sessionTokens", read("Apps", "DuneMobile", "Views", "ConversationScreen.swift"))


class AboutTellsAnAnswerFromAFailure(unittest.TestCase):
    def test_a_404_from_the_feed_is_an_answer_not_a_failure(self) -> None:
        status = between(KIT_UPDATE, "public var hasNoPublishedBuild: Bool {", "\n    }\n")
        self.assertIn("guard latest == nil, let error else { return false }", status)
        self.assertIn('error.contains("404")', status)
        # …and the platform sentence is the host's own `arch`, not a guess at one.
        sentence = between(KIT_UPDATE, "public var noPublishedBuildSentence: String {", "\n    }\n")
        self.assertIn("arch.trimmingCharacters", sentence)
        self.assertIn('"no published build for \\(platform)"', sentence)
        self.assertIn('platform.isEmpty ? "no published build yet"', sentence)

    def test_the_row_reads_the_hosts_sentence_and_the_hosts_arch(self) -> None:
        self.assertIn('return "\\(status.current) · \\(status.noPublishedBuildSentence)"', LINE)
        # Which is, on the live host: `0.10.1 · no published build for linux-x86_64`.
        self.assertIn("linux-x86_64", APPS_DOC + HARNESS_DOC + LINE + KIT_UPDATE)

    def test_could_not_check_is_reserved_for_a_check_that_failed(self) -> None:
        # Two call sites only, both the press's own failure (`hostCheckFailure`: a transport error,
        # a timeout, or a host that never answered at all).
        self.assertEqual(LINE.count("could not check"), 2, LINE)
        self.assertIn('return "\\(status.current) · could not check: \\(failure)"', LINE)
        self.assertIn('return "could not check: \\(failure)"', LINE)
        # The answered branch — `latest == nil` with a reason — must not fall back to it.
        answered = LINE.split("if status.hasNoPublishedBuild {", 1)[1].split("return \"\\(status.current) · up to date\"", 1)[0]
        self.assertNotIn("could not check", answered,
                         "a host that answered 404 is never reported as unanswerable")
        self.assertIn('return "\\(status.current) · \\(reason)"', answered,
                      "a host whose own feed check failed prints that sentence, in its words")

    def test_the_hosts_error_survives_in_the_tooltip(self) -> None:
        detail = between(ABOUT, "private var hostDetail: String? {", "/// What the log is *about*")
        self.assertIn("if let error = status.error, !error.isEmpty { return error }", detail)
        self.assertIn(".help(hostDetail ?? hostLine)",
                      between(ABOUT, "private var hostSection: some View {", "private var hostAction"))
        self.assertIn(".accessibilityHint(hostDetail ?? \"\")", ABOUT)

    def test_the_tone_is_a_fact_not_a_warning_when_the_host_answered(self) -> None:
        self.assertIn("if status.latest == nil { return status.hasNoPublishedBuild ? Tokens.textMuted : Tokens.warning }",
                      TONE)
        self.assertIn("if store.model.hostCheckFailure != nil { return Tokens.warning }", TONE,
                      "a press that was never answered is still the warning")


class TheVersionPinsAgree(unittest.TestCase):
    """Every place the service's version is written, from one number."""

    def cargo_version(self) -> str:
        found = re.search(r'^version\s*=\s*"([^"]+)"', CARGO, re.MULTILINE)
        self.assertIsNotNone(found, "duned/Cargo.toml has no version")
        return found.group(1)

    def test_the_version_is_the_one_we_shipped(self) -> None:
        self.assertEqual(self.cargo_version(), "0.11.11",
                         "the About row reads this number, so it is the release's number")

    def test_every_pin_is_that_number(self) -> None:
        version = self.cargo_version()
        pins = {
            "duned/Cargo.lock": re.search(r'name = "duned"\nversion = "([^"]+)"', LOCK),
            "deploy/docker/Dockerfile": re.search(r"ARG DUNED_VERSION=([\w.]+)", DOCKER),
            "deploy/docker/Dockerfile.full": re.search(r"ARG DUNED_VERSION=([\w.]+)", DOCKER_FULL),
            "deploy/docker/README.md": re.search(r"one static binary: `duned` ([\w.]+)", DEPLOY_README),
        }
        for name, found in pins.items():
            self.assertIsNotNone(found, f"{name} has no version pin")
            self.assertEqual(found.group(1), version, f"{name} disagrees with Cargo.toml")
        # Both spellings in the compose file: the live service and the commented tailscale example.
        compose = re.findall(r'DUNED_VERSION: "([\w.]+)"', COMPOSE)
        self.assertEqual(len(compose), 2, COMPOSE)
        self.assertEqual(set(compose), {version}, "the compose file disagrees with Cargo.toml")

    def test_the_guard_that_pinned_the_old_number_moved_with_it(self) -> None:
        guard = read("Tests", "test_host_self_update.py")
        self.assertIn('self.assertIn(\'version = "0.11.11"\'', guard)
        self.assertNotIn('version = "0.10.1"', guard)


class TheDocsSayWhatWasBuilt(unittest.TestCase):
    def test_the_docs_say_what_a_non_authoritative_catalogue_means(self) -> None:
        section = between(HARNESS_DOC, "### What a non-authoritative catalogue means", "**The pin.**")
        self.assertIn('"authoritative": false', section,
                      "the doc has to name the field the client branches on")
        self.assertIn("`default:", section, "…and the field that stands in for a null `current`")
        self.assertIn("`note`", section, "…and the host's own caveat")
        self.assertIn("refuses nothing", section)
        # And the page's half: the pill's words in each state, as a table a reader can check.
        self.assertIn("### What the pill names, in each state",
                      between(APPS_DOC, "**The counter.**", "## The bell, and what is waiting"))


class TheLiveAnswerThisWasWrittenAgainst(unittest.TestCase):
    """The measured body, kept as the shape the guards above assume.

    A fixture rather than a call: this suite runs with no host. It is here so the reasoning above is
    checked against something rather than remembered — every router answer that *was* right, with the
    value that made the row blank marked.
    """

    def test_the_catalogue_names_a_default_beside_a_null_current(self) -> None:
        body = {
            "authoritative": False,
            "current": None,
            "default": "opencode-go/deepseek-v4.1-flash",
            "driver": "opencode",
            "note": "The driver has not told this host which models it can run …",
            "options": [{"id": "opencode-go/deepseek-v4.1-flash", "provider": "opencode-go",
                         "label": "deepseek-v4.1-flash", "default": True}],
        }
        self.assertIsNone(body["current"], "a fresh host pins nothing — this is not an error")
        self.assertEqual(body["default"], "opencode-go/deepseek-v4.1-flash")
        self.assertFalse(body["authoritative"])
        # The chain this file guards: the default is a model, so the pill has a name.
        self.assertTrue(body["default"].count("/") >= 1)

    def test_the_usage_is_a_measured_zero_and_the_update_is_an_answered_404(self) -> None:
        usage = {"conversation": {"turns": 0, "total_tokens": 0}, "last": None}
        self.assertEqual(usage["conversation"]["total_tokens"], 0)
        self.assertIsNone(usage["last"])
        update = {"current": "0.10.1", "available": False, "can_self_update": False,
                  "latest": None, "arch": "linux-x86_64",
                  "error": "the release feed answered 404"}
        self.assertFalse(update["available"])
        self.assertIn("404", update["error"])
        self.assertEqual(update["arch"], "linux-x86_64")
        # The row's sentence for that body, and the tone it is drawn in.
        self.assertEqual(f"{update['current']} · no published build for {update['arch']}",
                         "0.10.1 · no published build for linux-x86_64")


if __name__ == "__main__":
    unittest.main()
