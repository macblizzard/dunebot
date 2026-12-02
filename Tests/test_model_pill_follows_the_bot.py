"""The composer's model pill names the open bot's model, not the last bot's.

The owner's report: two bots on two providers with two models, and the pill printed one bot's
model on both. The pill has one source of truth — `AppModel.modelLabel` / `modelProvider`, loaded
by `loadModelLabel()` — and the defect was in who refreshed it and who was allowed to publish:

1. **`selectBot` never re-read it.** Every other door that moves the selection (`beginOpen` →
   `endlessSession`, `openSession`, `openPreviousConversation`, connect) called `loadModelLabel`;
   the Mac's bot list only calls `selectBot`, so the pill kept the previous bot's name indefinitely.
2. **A read could publish for a bot that was no longer selected.** `loadModelLabel` read
   `selectedBotID` *after* its `await`, so a slow catalogue answer for bot A overwrote the label
   bot B had just set — the "one bot's model on both" screenshot exactly.
3. **`resetForBotSwitch` cleared everything the old bot owned but the pill.** Between the switch
   and the new read, the previous bot's model was still on screen.

Swift does not build on every host that runs this suite, so these are source-level guards on the
wiring, in the style of `Tests/test_add_bot_and_open_refresh.py`. What they cannot prove is that
the host really answers two different models for two bots — `duned`'s own catalogue tests do that.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
PILL = (ROOT / "Sources" / "DuneUI" / "ComposerModelPill.swift").read_text(encoding="utf-8")
MAC_STORE = (ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(
    encoding="utf-8")


def code(text: str) -> str:
    """A source without its `//` comments: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def between(text: str, start: str, end: str) -> str:
    """The slice from `start` to the next `end` — for reading one member."""
    begin = text.index(start)
    return text[begin:text.index(end, begin)]


def flat(source: str) -> str:
    return re.sub(r"\s+", " ", source)


MODEL_CODE = code(MODEL)
SELECT_BOT = between(MODEL_CODE, "public func selectBot(_ id: String?) async {",
                     "public func startPrefetch()")
RESET = between(MODEL_CODE, "private func resetForBotSwitch() {",
                "private func latestHostStamp(for botID: String) -> Date {")
LOAD = between(MODEL_CODE, "private func loadModelLabel() async {",
               "private func appendStreamed(_ text: String) {")


class SwitchingBotsResettlesThePill(unittest.TestCase):
    def test_select_bot_re_reads_the_model_for_the_bot_it_selected(self) -> None:
        self.assertIn("selectedBotID = resolved", SELECT_BOT, "the door itself, first")
        assigned = SELECT_BOT.index("selectedBotID = resolved")
        reload = SELECT_BOT.find("await loadModelLabel()", assigned)
        self.assertGreater(reload, assigned,
                           "selectBot moves the selection but never re-reads the model: this is "
                           "the reported bug — the pill keeps the previous bot's model")
        # Before the session list is fetched, so the pill settles with the switch, not after it.
        self.assertLess(reload, SELECT_BOT.index("await loadSessions()", assigned),
                        "the model read is behind the session load")

    def test_the_bot_switch_reset_clears_the_pill(self) -> None:
        self.assertIn("modelLabel = nil", RESET,
                      "the previous bot's model survives the switch until a read lands")
        self.assertIn("modelProvider = nil", RESET,
                      "the provider is the other half of the wrong-model pill")

    def test_deleting_the_open_bot_re_names_the_pill(self) -> None:
        (delete,) = [m for m in re.finditer(
            r"public func deleteBot\(_ profile: String\) async throws \{(.*?)\n    \}",
            MODEL_CODE, re.S)]
        body = delete.group(1)
        self.assertIn("modelLabel = nil", body)
        self.assertIn("await loadModelLabel()", body,
                      "the replacement bot's model never reaches the pill after a delete")


class TheAnswerBelongsToTheBotThatAsked(unittest.TestCase):
    def test_the_bot_is_captured_before_the_first_await(self) -> None:
        capture = LOAD.index("let botID = selectedBotID")
        first_await = LOAD.index("await ")
        self.assertLess(capture, first_await,
                        "reading selectedBotID after an await lets a slow answer land on the "
                        "wrong bot")
        # The only use of the live selection past that point is the comparison that discards a
        # stale answer — never the id it asks the host about.
        after = LOAD[first_await:]
        self.assertEqual(after.count("selectedBotID"), 1, "the read asks for the selection again")
        self.assertIn("botID == selectedBotID", after)

    def test_only_the_newest_read_publishes(self) -> None:
        self.assertIn("modelLabelEpoch &+= 1", LOAD, "each read takes a generation")
        guard = flat(LOAD[LOAD.index("guard epoch == modelLabelEpoch"):])
        self.assertIn("botID == selectedBotID", guard,
                      "a read for a bot that is no longer selected must not publish")
        # The publish is after the guard, and the guard covers both halves of the pill.
        self.assertGreater(LOAD.index("modelLabel = answer.label"),
                           LOAD.index("guard epoch == modelLabelEpoch"))
        self.assertIn("modelProvider = answer.provider", LOAD)

    def test_each_read_is_scoped_to_the_bot_it_asked_about(self) -> None:
        # Both transports take the captured id: the engine's `model.options` per profile, the
        # host's `GET /v1/models?bot=`. An unscoped read answers for the gateway's default profile.
        self.assertIn("client.modelCatalog(profile: botID)", LOAD)
        self.assertIn("modelCatalog(for: botID)", LOAD)
        self.assertNotIn("profile: selectedBotID", LOAD)
        self.assertNotIn("for: selectedBotID", LOAD)


class TheBindingAnswersBeforeAnythingThatCanBeSilent(unittest.TestCase):
    """The case `fa4481d` shipped without: a host bot has a model and the pill still said `Model`.

    After that fix Codex turns ran, so the host was fine — the chain was not. It asked the engine
    roster's `Bot` (a host bot carries no model there), the catalogue (a host may answer with no
    `current` and no `default`), and the harness roster (empty until it is fetched); three silences
    left the literal fallback. `GET /v1/bots/{bot}` is the route the Model sheet's save is a
    `PATCH` of, so it is asked first now — and it is the answer that cannot be unknown for a bot
    that has a model.

    Source-level, like the rest of this file: it pins the order and the route, not the host's
    runtime answer. That a real host serves the binding is `duned/src/bot_admin.rs`'s own tests.
    """

    def test_the_binding_is_read_before_the_roster_and_the_catalogue(self) -> None:
        binding = LOAD.index("client.botBinding(bot: botID)")
        self.assertLess(binding, LOAD.index("selectedBot?.model"),
                        "the roster's row — empty for a host bot — was asked before the binding")
        self.assertLess(binding, LOAD.index("modelCatalog(for: botID)"),
                        "the catalogue was asked before the bot's own binding")
        self.assertLess(binding, LOAD.index("harnessRoster.first { $0.id == botID }"),
                        "the driver's name is the last resort; the binding is the first read")

    def test_a_bound_model_is_published_verbatim_and_returns(self) -> None:
        self.assertIn("answer = (boundModel, nil)", LOAD,
                      "the binding's model is the answer; no provider is split in here")
        self.assertLess(LOAD.index("answer = (boundModel, nil)"),
                        LOAD.index("let catalogue = try? await modelCatalog(for: botID)"),
                        "a bot with a bound model must not wait for a catalogue to name it")

    def test_the_case_that_shipped_the_word_model(self) -> None:
        """`provider/model` in the binding, no roster model, empty harness roster ⇒ provider/model.

        The three facts of the report, as a guard on the branch: the binding's `if let boundModel`
        is the first arm of the chain, it assigns the string exactly as stored, it consults neither
        of the other two sources, and `SessionLine.model` leaves a slashed name whole — so the pill
        reads `opencode-go/deepseek-v4.1-flash`, never `Model`.
        """
        # The binding is asked BEFORE the route table now, so the arm is the first `if` of the whole
        # chain rather than the first `else if` of the host branch. The earlier version of this guard
        # passed while the engine branch above it answered first and nothing was ever read — which is
        # how the pill kept printing `Model`. The claim it must pin is the *order*: the binding read
        # comes before the branch that can short-circuit it.
        self.assertIn("if let boundModel {", LOAD,
                      "the binding's answer is the chain's first branch")
        arm = LOAD.index("if let boundModel {")
        read = LOAD.index("client.botBinding(bot: botID)")
        self.assertLess(read, arm, "the binding is used before it is read")
        self.assertLess(arm, LOAD.index("isEnginePath(.botEdit)"),
                        "the route table still decides before the binding is asked")
        self.assertLess(arm, LOAD.index("if !pinned.isEmpty"))
        self.assertLess(arm, LOAD.index("else if let botID, let catalogue"))
        bound_body = LOAD[arm:LOAD.index("} else if botID == nil || isEnginePath(.botEdit) {", arm)]
        self.assertNotIn("selectedBot", bound_body,
                         "the binding's arm must not consult the roster it outranks")
        self.assertNotIn("harnessRoster", bound_body,
                         "the binding's arm must not consult a roster that can be empty")
        self.assertIn('guard !name.contains("/") else { return name }', PILL,
                      "a pinned `provider/model` is printed whole, not prefixed a second time")

    def test_the_read_is_the_route_the_model_sheet_saves_through(self) -> None:
        pointer = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(
            encoding="utf-8")
        self.assertIn('bridgeGET("v1/bots/\\(escaped)")', pointer,
                      "the client must GET the bot's own route (`duned/src/bot_admin.rs` "
                      "`read_route`), not a second catalogue")
        self.assertIn('HostBotBinding(model: field("model"), harness: field("harness"))', pointer)
        client = (ROOT / "Sources" / "DuneKit" / "GatewayClient.swift").read_text(encoding="utf-8")
        self.assertIn("func botBinding(bot: String) async throws -> HostBotBinding", client,
                      "the protocol must expose the binding, or the app cannot ask for it")

    def test_the_fallback_word_is_reached_only_after_four_answers(self) -> None:
        # Every attempt, in the order the code must make them. `Model` is nowhere in this list:
        # it is only the `??` after the view has drawn whatever the chain resolved.
        attempts = [
            "client.botBinding(bot: botID)",
            "answer = (boundModel, nil)",
            "answer = (selectedBot?.model, nil)",
            "let catalogue = try? await modelCatalog(for: botID)",
            "let boundDriver = harnessRoster.first { $0.id == botID }",
        ]
        positions = [LOAD.index(token) for token in attempts]
        self.assertEqual(positions, sorted(positions),
                         "the chain must be binding → roster pin → catalogue → driver; the pill's "
                         "word is a last resort, not the first answer")
        body = between(code(PILL), "public var body: some View {", "private func modelName")
        self.assertIn("SessionLine.model(provider: provider, model: model) ?? Self.unnamedPill", body)
        self.assertEqual(code(PILL).count("unnamedPill"), 2,
                         "the word is defined once and used once, as the final `??`")


class TheHonestFallbacksSurvive(unittest.TestCase):
    def test_a_pinned_model_is_printed_as_pinned(self) -> None:
        self.assertIn("answer = (selectedBot?.model, nil)", LOAD,
                      "a pin is still the bot's own answer, printed exactly as stored")
        # …and the pin is read from the selected bot's roster row, which is where a host bot's
        # pin lives and what `configureModel` mirrors.
        self.assertIn("selectedBot?.model ??", LOAD)

    def test_the_catalogue_then_the_driver_name(self) -> None:
        self.assertIn("catalogue.settled", LOAD,
                      "a bot with no pin is on the driver's default, not unnamed")
        self.assertIn('harnessRoster.first { $0.id == botID }?.harness ?? ""', LOAD,
                      "the driver's name is still the last true answer")
        self.assertIn("answer = (driver.isEmpty ? nil : driver, nil)", LOAD)

    def test_a_nameless_pill_is_still_a_door(self) -> None:
        self.assertIn('public static let unnamedPill = "Model"', PILL)
        self.assertIn("SessionLine.model(provider: provider, model: model) ?? Self.unnamedPill",
                      PILL)

    def test_the_macs_header_chip_discards_an_answer_for_the_bot_it_left(self) -> None:
        refresh = between(code(MAC_STORE), "func refreshDuneModelLabel() async {",
                          "func loadBots() async {")
        self.assertIn("let id = model.selectedBotID", refresh)
        self.assertIn("guard model.selectedBotID == id else { return }", refresh,
                      "the header chip has the same race as the pill")


if __name__ == "__main__":
    unittest.main()
