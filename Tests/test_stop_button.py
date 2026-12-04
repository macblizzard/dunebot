"""Stop ends the turn for every harness, on every client.

The owner's complaint was concrete: "the stop button almost doesn't do anything". The daemon's
answer is a bot-addressed route and a process-group ladder; this file is the guard that neither
half drifts back:

* `POST /v1/bots/{bot}/stop` exists, and the pre-Stop `…/messages/{turn_id}/cancel` still does;
* the kill path is a **process group** signal (`process_group(0)` at spawn, `killpg`, SIGTERM →
  five seconds → SIGKILL), not a `kill(pid)` that leaves the harness's children running;
* every turn is registered with the hub where Stop reads it, including the web app's turn;
* the Mac/iPhone client and the web composer both call the bot-addressed route, and the model's
  Stop no longer refuses when it has no turn id;
* the driver table has no per-driver stop branch: four ACP entries, one ladder.

If one of these is removed the button silently goes back to doing nothing, so every one is a red
test rather than a comment.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
TURN = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
HARNESS = (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8")
ACP = (ROOT / "duned" / "src" / "harness" / "acp.rs").read_text(encoding="utf-8")
WEB = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
WEB_TURN = (ROOT / "duned" / "src" / "web" / "turn.rs").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
ROUTE_TABLE = (ROOT / "Sources" / "DuneKit" / "HostRoute.swift").read_text(encoding="utf-8")


def strip_comments(source: str) -> str:
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


class TheRouteIsAddressedToTheBot(unittest.TestCase):
    def test_the_stop_route_exists_and_the_old_one_is_kept(self) -> None:
        self.assertIn('"/v1/bots/{profile}/stop"', MAIN)
        self.assertIn("post(harness_turn::stop_turn)", MAIN)
        self.assertIn('"/v1/bots/{profile}/messages/{turn_id}/cancel"', MAIN)
        self.assertIn("post(harness_turn::cancel_turn)", MAIN)

    def test_idle_is_a_200_with_a_sentence_not_a_404(self) -> None:
        # The route must never manufacture a 404 for "nothing was running".
        stop = TURN.split("pub async fn stop_turn(", 1)[1].split("pub async fn cancel_turn(", 1)[0]
        self.assertIn('"no_running_turn"', TURN)
        self.assertNotIn("NOT_FOUND", stop, "an idle bot is not a not-found")

    def test_the_old_cancel_route_goes_through_the_same_ladder(self) -> None:
        cancel = TURN.split("pub async fn cancel_turn(", 1)[1].split("async fn stop_reply(", 1)[0]
        self.assertIn("stop_reply(&bot, Some(&turn_id))", cancel)
        self.assertNotIn("StatusCode::NOT_FOUND", cancel)


class TheKillPathIsAProcessGroup(unittest.TestCase):
    def test_the_child_is_its_own_process_group(self) -> None:
        self.assertIn("command.process_group(0)", ACP)

    def test_the_ladder_signals_the_group_and_escalates(self) -> None:
        for symbol in ("libc::killpg", "libc::SIGTERM", "libc::SIGKILL"):
            self.assertIn(symbol, ACP)
        self.assertIn("async fn kill_tree(", ACP)
        self.assertIn("pub async fn kill_group(", ACP)

    def test_the_handle_holds_the_pid_a_stop_shoots(self) -> None:
        self.assertIn("pub struct TurnHandle", HARNESS)
        self.assertIn("pub async fn stop(&self, grace: Duration) -> StopReport", HARNESS)
        self.assertIn("session_cancel(&live.session)", HARNESS)

    def test_every_turn_registers_the_handle_in_the_hub(self) -> None:
        self.assertIn("handle: harness::TurnHandle", TURN)  # RunningTurn
        self.assertIn("turn.handle = handle.clone()", TURN)  # a queued turn that takes the slot
        self.assertIn("handle: claimed.handle", TURN)  # post_message and a room/routine turn
        self.assertIn("handle: input.handle.clone()", TURN)  # TurnContext
        # The web app's turn claims the same hub entry.
        self.assertIn("crate::harness_turn::claim_web(", WEB_TURN)
        self.assertIn("crate::harness_turn::release_slot(&bot)", WEB_TURN)


class EveryClientPressesIt(unittest.TestCase):
    def test_the_mac_and_phone_client_call_the_bot_route(self) -> None:
        self.assertIn('case .cancel: return "POST /v1/bots/{bot}/stop"', ROUTE_TABLE)
        self.assertIn('tail: ["stop"]', CLIENT)
        self.assertIn("public func stop(bot: String) async throws -> Bool", CLIENT)
        interrupt = MODEL.split("public func interrupt() async {", 1)[1].split(
            "// MARK: Sessions (macOS workspace additions)", 1)[0]
        self.assertIn("events.stop(bot: bot)", interrupt)
        self.assertNotIn("guard let turn = await events.turnID(for: bot) else {", interrupt,
                         "Stop must not depend on a turn id")
        self.assertIn('announceNote("Stopping…")', interrupt)

    def test_the_web_composer_has_a_stop_button_and_a_route(self) -> None:
        self.assertIn('"/app/bots/{bot}/stop"', WEB)
        self.assertIn("post(stop_turn)", WEB)
        self.assertIn('form id="stop-form"', WEB)
        self.assertIn("web.turns.stop(&bot)", WEB)

    def test_the_web_turn_carries_the_hub_switch_and_handle(self) -> None:
        self.assertIn("cancel: turn.cancel.clone()", WEB_TURN)
        self.assertIn("handle: turn.handle.clone()", WEB_TURN)


class OneLadderForEveryDriver(unittest.TestCase):
    def test_the_hub_stop_does_not_name_a_driver(self) -> None:
        stop = TURN.split("async fn stop(&self, bot: &str, expect: Option<&str>)", 1)[1].split(
            "\n    }\n", 1)[0]
        code = strip_comments(stop)
        for driver in ("opencode", "omp", "codex", "dsh"):
            self.assertIsNone(re.search(rf"\b{driver}\b", code),
                              f"the stop path must not branch on `{driver}`")

    def test_the_driver_table_is_the_four_acp_entries(self) -> None:
        drivers = (ROOT / "duned" / "src" / "harness" / "drivers.rs").read_text(encoding="utf-8")
        self.assertIn("pub const DRIVERS: &[Driver] = &[OPENCODE, OMP, CODEX, DSH];", drivers)
        # All four reach the agent over ACP stdio, which is what one `AcpClient` ladder covers.
        self.assertIn("pub enum Acp {", drivers)


if __name__ == "__main__":
    unittest.main()
