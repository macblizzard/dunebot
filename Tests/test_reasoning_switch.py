"""Settings → Chat: one switch that turns the model's thinking off, on every harness.

The switch is host-wide rather than a per-device `UserDefaults` flag: a bot's turn is spawned by
the host, so a client-local preference could never reach it. Three pieces make it real:

* the host stores `{"reasoning": "off"}` and answers `GET`/`PUT /v1/settings/reasoning`;
* every turn reads it when it is claimed and passes it down to the harness;
* the harness applies it at the two places a driver accepts one — its own spawn flags (`omp acp
  --thinking off`) and its session's `thought_level` config option, which is also how a warm
  session is corrected after the switch moves.

What cannot be asserted here is a live provider call; these tests pin the contract the source
implements, the same way the other cross-platform shells are pinned.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text(encoding="utf-8")


BRIDGE = read("duned", "src", "bridge_routes.rs")
MAIN = read("duned", "src", "main.rs")
TURN = read("duned", "src", "harness_turn.rs")
HARNESS = read("duned", "src", "harness", "mod.rs")
ACP = read("duned", "src", "harness", "acp.rs")
DRIVERS = read("duned", "src", "harness", "drivers.rs")
PREWARM = read("duned", "src", "harness", "prewarm.rs")
WARM = read("duned", "src", "harness", "warm.rs")
CONVERSATION = read("duned", "src", "conversation.rs")
WEB_TURN = read("duned", "src", "web", "turn.rs")

PROTOCOL = read("Sources", "DuneKit", "EndlessSessionPointer.swift")
APP_MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
IOS_SETTINGS = read("Apps", "DuneMobile", "Views", "SettingsScreen.swift")
MAC_SETTINGS = read("Apps", "DuneMac", "Views", "MacSettingsView.swift")


class TheHostOwnsTheSwitch(unittest.TestCase):
    def test_one_document_answers_off(self) -> None:
        self.assertIn('const DOC_HARNESS_SETTINGS: &str = "harness_settings"', BRIDGE)
        self.assertIn("pub(crate) fn reasoning_disabled", BRIDGE)
        self.assertIn('value.eq_ignore_ascii_case("off")', BRIDGE)
        # The write stores the same word the read looks for, not a bool the two ends could spell
        # differently.
        self.assertIn('if disabled { "off" } else { "on" }', BRIDGE)

    def test_the_route_is_mounted_beside_the_other_fleet_settings(self) -> None:
        self.assertIn('"/v1/settings/reasoning"', MAIN)
        self.assertIn("bridge_routes::get_reasoning", MAIN)
        self.assertIn("bridge_routes::put_reasoning", MAIN)

    def test_a_change_closes_the_children_spawned_under_the_old_answer(self) -> None:
        # `--thinking off` is an argv flag: a warm child cannot be told about it otherwise.
        self.assertIn("Pool::shared().close_driver(driver.id).await", BRIDGE)
        self.assertIn("crate::harness::drivers::DRIVERS", BRIDGE)

    def test_every_turn_path_reads_it_when_the_turn_is_claimed(self) -> None:
        # The chat turn, its continuation, a compaction and the browser turn all take the same
        # answer; a second copy of the rule is how one of them would keep thinking.
        self.assertGreaterEqual(TURN.count("reasoning_off: crate::bridge_routes::reasoning_disabled"),
                                2)
        self.assertIn("reasoning_off: crate::bridge_routes::reasoning_disabled(&st.store)",
                      CONVERSATION)
        self.assertIn("reasoning_off: crate::bridge_routes::reasoning_disabled(&registry.app.store)",
                      WEB_TURN)


class TheHarnessObeysIt(unittest.TestCase):
    def test_the_context_carries_the_switch(self) -> None:
        self.assertIn("pub reasoning_off: bool", HARNESS)
        self.assertIn("spawn_argv_for_turn(bot.binding.model.as_deref(), ctx.reasoning_off)",
                      HARNESS)

    def test_omp_gets_its_documented_flag(self) -> None:
        self.assertIn('no_thinking_args: &["--thinking", "off"]', DRIVERS)
        self.assertIn("pub fn spawn_argv_for_turn", DRIVERS)
        self.assertIn("args.extend(self.no_thinking_args", DRIVERS)

    def test_a_warm_session_is_corrected_through_its_own_option(self) -> None:
        # The session option is the only lever that reaches a child that already exists.
        self.assertIn("pub async fn set_config_option", ACP)
        self.assertIn('"session/set_config_option"', ACP)
        self.assertIn("apply_reasoning(client, &session_id, &session_options, ctx.reasoning_off)",
                      HARNESS)
        # …and the option list travels with the parked session, since the pool hands back a link.
        self.assertIn("config_options: Vec<serde_json::Value>", WARM)
        self.assertIn("config_options: used.config_options.clone()", HARNESS)
        self.assertIn("config_options,", PREWARM)

    def test_a_prewarm_spawns_under_the_switch_too(self) -> None:
        # A pre-warmed child answers the next turn, and `omp` only honours the off state at
        # spawn (`--thinking off`); its `set_config_option` acknowledges `off` without turning
        # thinking off. The warm path must therefore launch under the same switch as a cold turn.
        self.assertIn(
            "spawn_argv_for_turn(bound.binding.model.as_deref(), reasoning_off)", PREWARM
        )
        self.assertGreaterEqual(TURN.count("reasoning_disabled(&st.store)"), 2)
        self.assertIn("prewarm::warm(&bound, &conversation.id, reasoning_off)", TURN)

    def test_the_off_value_is_honest(self) -> None:
        # An agent that offers only low/high (opencode's effort for a reasoning model) is not told
        # that low means off: the function returns None and the turn runs unchanged.
        self.assertIn('"off" | "none" | "disabled" | "false" | "no"', ACP)
        self.assertIn("pub fn reasoning_setting", ACP)
        self.assertIn('.eq_ignore_ascii_case("thought_level")', ACP)


class BothAppsDrawTheHostsAnswer(unittest.TestCase):
    def test_the_client_reads_and_writes_the_route(self) -> None:
        self.assertIn("func reasoningDisabled() async throws -> Bool", PROTOCOL)
        self.assertIn("func setReasoningDisabled(_ disabled: Bool) async throws -> Bool", PROTOCOL)
        self.assertIn('bridgeGET("v1/settings/reasoning"', PROTOCOL)
        self.assertIn('bridgePUT("v1/settings/reasoning"', PROTOCOL)

    def test_the_model_exposes_it_without_a_local_copy(self) -> None:
        self.assertIn("public func reasoningDisabled() async throws -> Bool", APP_MODEL)
        self.assertIn("public func setReasoningDisabled(_ disabled: Bool) async throws -> Bool",
                      APP_MODEL)

    def test_both_settings_screens_put_it_in_chat(self) -> None:
        for name, source in (("iPhone", IOS_SETTINGS), ("Mac", MAC_SETTINGS)):
            self.assertIn("Disable reasoning", source, name)
            self.assertIn("chatDisableReasoning", source, name)
            self.assertIn("model.setReasoningDisabled", source.replace("store.model.", "model."),
                          name)
            # The switch is read when the pane appears, not remembered locally.
            self.assertIn("reasoningDisabled()", source, name)


if __name__ == "__main__":
    unittest.main()
