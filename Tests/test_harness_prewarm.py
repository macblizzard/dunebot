"""The pre-warm: the host opens the session before the owner types.

The first message of a conversation was slow for one reason — nothing had opened the ACP session
yet, so the turn paid `spawn` + `initialize` + `session/new` before the model was asked anything
(measured: 12.65 s to the first frame, against 1.68 s for the second message, which reuses the warm
pool). `duned` grew `POST /v1/bots/{bot}/prewarm` to open that session early, and this file is the
app-side and daemon-side contract for it, read out of the sources because Swift does not build on
this box:

* the route exists, is behind the device gate, and refuses rather than queueing behind a turn;
* the daemon's pre-warm opens a child and a session and **never prompts** — it is not a turn;
* both shells ask for it when a conversation is opened and when the app comes back to the
  foreground with a bot selected, and the call is fire-and-forget;
* a refusal or an unreachable host is a line in the device's log, never an error on screen;
* the web app's conversation page does not wait for it, and the roster warms exactly one bot.

A capability wired in one place and not another is a red test, not a silent divergence.
"""

from __future__ import annotations

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

MAIN_RS = ROOT / "duned" / "src" / "main.rs"
TURN_RS = ROOT / "duned" / "src" / "harness_turn.rs"
PREWARM_RS = ROOT / "duned" / "src" / "harness" / "prewarm.rs"
HARNESS_RS = ROOT / "duned" / "src" / "harness" / "mod.rs"
WARM_RS = ROOT / "duned" / "src" / "harness" / "warm.rs"
ROSTER_RS = ROOT / "duned" / "src" / "bots_index.rs"
WEB_RS = ROOT / "duned" / "src" / "web" / "mod.rs"
DOC = ROOT / "docs" / "HARNESS.md"

POINTER_SWIFT = ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift"
CLIENT_SWIFT = ROOT / "Sources" / "DuneKit" / "GatewayClient.swift"
ACTOR_SWIFT = ROOT / "Sources" / "DuneKit" / "GatewayClientActor.swift"
MODEL_SWIFT = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
PHONE_LIST = ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift"
MAC_ROOT = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift"

SOURCES = {
    "main.rs": MAIN_RS,
    "harness_turn.rs": TURN_RS,
    "prewarm.rs": PREWARM_RS,
    "harness/mod.rs": HARNESS_RS,
    "bots_index.rs": ROSTER_RS,
    "web/mod.rs": WEB_RS,
    "EndlessSessionPointer.swift": POINTER_SWIFT,
    "GatewayClient.swift": CLIENT_SWIFT,
    "GatewayClientActor.swift": ACTOR_SWIFT,
    "AppModel.swift": MODEL_SWIFT,
    "BotListScreen.swift": PHONE_LIST,
    "WorkspaceRoot.swift": MAC_ROOT,
}


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


def block(text: str, start: str, end: str) -> str:
    """The source between two markers, both found by `str.find`.

    An empty string means a marker moved — the caller's assertion should fail on it rather than the
    helper inventing a block.
    """
    at = text.find(start)
    if at < 0:
        return ""
    stop = text.find(end, at + len(start))
    return text[at:] if stop < 0 else text[at:stop]


def before(text: str, first: str, second: str) -> bool:
    a, b = text.find(first), text.find(second)
    return 0 <= a < b


class EverySourceIsThere(unittest.TestCase):
    def test_the_files_this_contract_reads_exist(self) -> None:
        for name, path in SOURCES.items():
            with self.subTest(source=name):
                self.assertTrue(path.is_file(), f"{name} is gone ({path})")
        self.assertTrue(DOC.is_file())


class TheRouteIsOnTheDaemonsOwnSurface(unittest.TestCase):
    def test_the_route_is_registered_on_the_v1_router(self) -> None:
        main = read(MAIN_RS)
        self.assertTrue(
            '.route("/v1/bots/{profile}/prewarm", post(harness_turn::prewarm_bot))' in main,
            "the pre-warm route is not on the /v1 router",
        )

    def test_it_is_behind_the_same_gate_as_the_rest_of_v1(self) -> None:
        handler = block(read(TURN_RS), "pub async fn prewarm_bot(", "/// Warm one bot without waiting")
        self.assertTrue(handler, "`prewarm_bot` is gone")
        # The device gate before anything else is read: a caller that cannot read the roster cannot
        # make the host spawn a process either.
        self.assertTrue("require_device(&st, &headers)?" in handler,
                        "the route is not behind the device gate")
        self.assertTrue(
            handler.find("require_device(&st, &headers)?") < handler.find("binding::has_binding_file"),
            "the route must authenticate before it touches a bot",
        )

    def test_it_refuses_while_a_turn_runs_instead_of_queueing(self) -> None:
        handler = block(read(TURN_RS), "pub async fn prewarm_bot(", "/// Warm one bot without waiting")
        self.assertTrue('"turn_running"' in handler, "a running turn is not refused")
        self.assertTrue("StatusCode::CONFLICT" in handler)
        # Refused, and answered under a ceiling: a wedged driver must not hang the app.
        self.assertTrue("harness::prewarm::ceiling()" in handler, "no ceiling over the wait")
        self.assertTrue("StatusCode::GATEWAY_TIMEOUT" in handler)

    def test_the_daemon_warms_and_does_not_prompt(self) -> None:
        """A pre-warm is the opening of a turn, not a turn: no `session/prompt`, no words."""
        code = read(PREWARM_RS).split("#[cfg(test)]", 1)[0]
        self.assertTrue("session_new(" in code, "the pre-warm opens no session")
        self.assertTrue("client.initialize(" in code, "the pre-warm does not initialize the child")
        self.assertTrue("session_prompt" not in code,
                        "a pre-warm must never prompt the model")
        self.assertTrue("append_harness_message" not in code,
                        "a pre-warm writes no transcript row")

    def test_it_is_idempotent_and_one_per_window(self) -> None:
        code = read(PREWARM_RS).split("#[cfg(test)]", 1)[0]
        # Already warm: answered without spawning, the parked entry is left for the turn, and the
        # answer names the session that is already open (`peek` alone cannot say which one it is).
        self.assertTrue("pool.parked_session(&bound.bot_id, bound.driver.id)" in code,
                        "a second call cannot tell it is already warm, or which session it is")
        self.assertTrue("report.session = session" in code,
                        "`already_warm` answers with no session, which reads like a fresh one")
        self.assertTrue("Outcome::AlreadyWarm" in code)
        # A repeat inside the retry window spawns nothing either — and that window is the daemon's
        # own, short, per bot, deliberately not the pool's idle window (a fifteen-minute idle window
        # would stop a swept child being re-opened).
        self.assertTrue("within_window(&bound.bot_id, RETRY_WINDOW)" in code,
                        "nothing bounds a repeat inside the retry window")
        self.assertTrue("Outcome::RecentlyWarmed" in code)

    def test_the_window_is_the_pools_own(self) -> None:
        """One clock: a pre-warm that outlived `DUNE_HARNESS_WARM_IDLE` would fill a pool that
        closes the entry on the next tick."""
        self.assertTrue("pub fn idle_window()" in read(WARM_RS),
                        "the pool's window is no longer public")
        # The pre-warm asks the pool for its window rather than reading the env var itself.
        prewarm = read(PREWARM_RS)
        self.assertTrue("pool.idle().is_zero()" in prewarm, "pooling-off is not answered")
        self.assertTrue("pub const RETRY_WINDOW" in prewarm,
                        "the throttle has no clock of its own")
        self.assertTrue("within_window(&bound.bot_id, RETRY_WINDOW)" in prewarm,
                        "the throttle is read against the pool's idle window, which is far too long")


class TheTurnFallsBackWhenAWarmSessionExpired(unittest.TestCase):
    def test_the_attempt_can_be_forced_cold(self) -> None:
        harness = read(HARNESS_RS)
        self.assertTrue("async fn run_turn_attempt(" in harness, "the attempt seam is gone")
        self.assertTrue("use_warm: bool" in harness)
        self.assertTrue(
            "run_turn_attempt(bot, prompt, attached, engine_home, ctx, emit, approver, false)"
            in harness,
            "the cold retry is not forced cold",
        )

    def test_only_a_silent_warm_turn_is_retried(self) -> None:
        harness = read(HARNESS_RS)
        retry = block(harness, "let stale = timing.session_reuse", "if !stale {")
        self.assertTrue(retry, "the retry condition is gone")
        for guard in ("timing.session_reuse", "timing.first_text.is_none()",
                      "!ctx.cancel.cancelled()"):
            with self.subTest(guard=guard):
                self.assertTrue(guard in retry,
                                f"`{guard}` is missing: a turn could be replayed after it answered")
        self.assertTrue('"harness_refused"' in retry)

    def test_the_retry_is_a_log_line_not_an_app_event(self) -> None:
        harness = read(HARNESS_RS)
        retry = block(harness, "let stale = timing.session_reuse", "run_turn_attempt(bot, prompt")
        self.assertTrue("eprintln!" in retry, "the retry must say so on the daemon's log")
        self.assertTrue("emit(" not in retry,
                        "the app must see one turn, not a failure and a retry")


class TheAppsAskForItWhenAConversationIsOpened(unittest.TestCase):
    def test_the_open_asks_for_it(self) -> None:
        model = read(MODEL_SWIFT)
        opened = block(model, "public func beginOpen(_ botID: String) -> Bool {",
                       "/// Ask the host to open this bot's harness **before** the owner types.")
        self.assertTrue(opened, "`beginOpen` is gone")
        self.assertTrue("prewarmConversation(botID)" in opened,
                        "opening a conversation does not warm it")

    def test_the_call_is_harness_only(self) -> None:
        """An engine bot has no child: the route would 404 and the call would be wasted."""
        model = read(MODEL_SWIFT)
        warm = block(model, "public func prewarmConversation(_ botID: String)",
                     "/// The app came back to the foreground")
        self.assertTrue(warm, "`prewarmConversation` is gone")
        self.assertTrue("guard harnessOwns(botID) else { return }" in warm,
                        "the warm is not limited to the harness path")

    def test_the_client_builds_the_route_it_names(self) -> None:
        pointer = read(POINTER_SWIFT)
        self.assertTrue("func prewarm(profile: String) async throws" in pointer,
                        "the pointer store does not declare the route")
        # The real implementation, not the extension's no-op (which comes first in the file).
        call = block(
            pointer,
            "public func prewarm(profile: String) async throws {\n"
            "        let name = try Self.pathComponent(profile)",
            "\n    }",
        )
        self.assertTrue(call, "the store never implements `prewarm`")
        self.assertTrue('bridgePOST("v1/bots/\\(name)/prewarm"' in call,
                        "the store does not call the route it declares")
        self.assertTrue("timeout: 45" in call,
                        "a child boot does not fit the ordinary read timeout")

    def test_the_gateway_client_passes_it_through(self) -> None:
        self.assertTrue("func prewarmBot(_ profile: String) async throws" in read(CLIENT_SWIFT))
        actor = block(read(ACTOR_SWIFT), "public func prewarmBot(_ profile: String)", "\n    }")
        self.assertTrue("sessionPointer.prewarm(profile: profile)" in actor,
                        "the actor never reaches the bridge with it")


class BothShellsAskOnForeground(unittest.TestCase):
    def test_the_phone_warms_on_coming_back(self) -> None:
        phone = read(PHONE_LIST)
        self.assertTrue("prewarmSelectedConversation()" in phone,
                        "the phone never warms on foreground")
        self.assertTrue(
            before(phone, 'phase == .active', "prewarmSelectedConversation()"),
            "the warm is not inside the active-phase branch",
        )

    def test_the_mac_warms_on_coming_back(self) -> None:
        mac = read(MAC_ROOT)
        self.assertTrue("prewarmSelectedConversation()" in mac,
                        "the Mac never warms on foreground")
        self.assertTrue(
            before(mac, 'phase == .active', "prewarmSelectedConversation()"),
            "the warm is not inside the active-phase branch",
        )

    def test_the_foreground_warm_names_the_selected_bot(self) -> None:
        model = read(MODEL_SWIFT)
        warm = block(model, "public func prewarmSelectedConversation()", "\n    }\n")
        self.assertTrue("guard let botID = selectedBotID else { return }" in warm)
        self.assertTrue("prewarmConversation(botID)" in warm)


class AFailureIsLogOnly(unittest.TestCase):
    def test_nothing_awaits_the_warm(self) -> None:
        """A tap must not wait for a process boot."""
        for name, path in SOURCES.items():
            if not name.endswith(".swift"):
                continue
            with self.subTest(source=name):
                text = read(path)
                self.assertTrue("await prewarmConversation" not in text)
                self.assertTrue("await prewarmSelectedConversation" not in text)

    def test_the_warm_catches_and_logs(self) -> None:
        model = read(MODEL_SWIFT)
        warm = block(model, "public func prewarmConversation(_ botID: String)",
                     "/// The app came back to the foreground")
        self.assertTrue("do {" in warm)
        self.assertTrue("} catch {" in warm)
        self.assertTrue("ClientLog.note(" in warm, "a refusal must reach the log")
        # …and only the log: a hint the host declined is not an error on the screen the owner just
        # opened, and it must not be mistaken for a send failure.
        for surface in ("lastSendError", "openFailure", "toast", "alert("):
            with self.subTest(surface=surface):
                self.assertTrue(surface not in warm, f"a pre-warm must not touch `{surface}`")
        self.assertTrue("throw " not in warm, "the warm never throws at its callers")

    def test_the_daemons_hint_is_swallowed(self) -> None:
        background = block(read(TURN_RS), "pub(crate) fn prewarm_in_background(",
                           "/// `POST /v1/bots/{bot}/messages/{turn_id}/cancel`")
        self.assertTrue(background, "`prewarm_in_background` is gone")
        self.assertTrue("tokio::spawn" in background,
                        "the roster and the web page must not wait")
        # A failure is one log line: no `?`, no unwrap, nothing a page or a roster read can hit.
        self.assertTrue('Err(e) => eprintln!("duned prewarm bot={bot} failed' in background)
        self.assertTrue("unwrap()" not in background)
        self.assertTrue("?" not in background.split("tokio::spawn", 1)[1],
                        "the spawned warm must not surface an error to its caller")


class TheWebPageDoesNotWait(unittest.TestCase):
    def test_the_conversation_page_spawns_it(self) -> None:
        web = read(WEB_RS)
        page = block(web, "async fn conversation(", "/// The paperclip beside the composer")
        self.assertTrue(page, "the conversation page is gone")
        self.assertTrue("crate::harness_turn::prewarm_in_background(&web.app, &bot)" in page,
                        "the web conversation page does not warm")
        # Not awaited: `prewarm_in_background` is synchronous on purpose (it spawns), so a page
        # render can never sit behind an agent boot.
        self.assertTrue("await crate::harness_turn::prewarm_in_background" not in page,
                        "the page awaits the warm")
        # Spawned before the markup is built, so the render is not on the other side of a boot.
        self.assertTrue(before(page, "prewarm_in_background", "Html(shell("),
                        "the warm is not asked for before the page is drawn")


class TheRosterWarmsExactlyOneBot(unittest.TestCase):
    def test_the_first_read_warms_the_last_bot_once(self) -> None:
        roster = read(ROSTER_RS)
        self.assertTrue("fn first_roster_prewarm(st: &AppState) -> Option<String>" in roster)
        once = block(roster, "fn first_roster_prewarm(", "/// `GET /v1/bots`")
        self.assertTrue("static ONCE: AtomicBool" in once,
                        "the roster could warm on every read")
        self.assertTrue("ONCE.swap(true, Ordering::SeqCst)" in once)
        self.assertTrue("st.store.harness_last_bot()" in once, "one bot: the one last used")

    def test_the_roster_does_not_sweep_the_whole_list(self) -> None:
        list_bots = block(read(ROSTER_RS), "pub async fn list_bots(", "fn first_roster_prewarm(")
        self.assertTrue(list_bots, "`list_bots` is gone")
        self.assertEqual(list_bots.count("prewarm_in_background"), 1,
                         "the roster must warm one bot, not every bot")
        self.assertTrue(".map(|bot| crate::harness_turn::prewarm" not in list_bots)


class TheDocSaysWhatItIs(unittest.TestCase):
    def test_the_paragraph_names_the_route_the_numbers_and_the_rules(self) -> None:
        doc = read(DOC)
        # The measured numbers moved when the cold start was fixed: a warm parked session sends the
        # prompt in 0 ms and the model's own first frame is 1.5-5.5 s (with up to 36 s of silent
        # reasoning behind it when the context is large).
        for fragment in ("POST /v1/bots/{bot}/prewarm", "to_prompt_ms", "first_token_ms",
                         "DUNE_HARNESS_WARM_IDLE", "recently_warmed", "409 turn_running"):
            with self.subTest(fragment=fragment):
                self.assertTrue(fragment in doc,
                                f"docs/HARNESS.md no longer says {fragment!r}")


if __name__ == "__main__":
    unittest.main()
