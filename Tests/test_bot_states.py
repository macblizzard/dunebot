"""One vocabulary: the bot states and the one word each of them prints.

The enum and the tracker are Swift, so this file reads the sources and pins the four things a
copy can silently get wrong:

* **the case set.** `idle, thinking, reading, writing, running, searching, analysing, working,
  computer, waiting, blocked, done`, in that order, and no `error` case left anywhere — a surface
  that still switches on the old name is a surface that can no longer be reached;
* **the words.** `BotStateWord` is the only place the strings exist, and every surface asks
  it: the roster badge, the pet, and the Live Activity's phase word. The words say what the bot is
  *doing* (`Writing`, `Running code`, `Searching`, `Analysing`), and the mapping that earns them is
  `BotAvatarActivity.toolWords`, by tool name;
* **`done`.** Derived from *when* a turn ended, held for four seconds, then `idle`; a new turn
  clears the hold;
* **`blocked`.** Derived from a host error for that bot, cleared by the first event of the next
  turn, and ranked above a pending request.

The behavioural half lives in `Tests/DuneKitTests/BotActivityTrackerTests.swift` (it drives the
events and asserts the face); this file is the contract that the same behaviour stays wired.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
KIT = ROOT / "Sources" / "DuneKit"
UI = ROOT / "Sources" / "DuneUI"
ACTIVITY = (KIT / "BotAvatarActivity.swift").read_text(encoding="utf-8")
WORDS = (KIT / "BotStateWord.swift").read_text(encoding="utf-8")
TRACKER = (KIT / "BotActivityTracker.swift").read_text(encoding="utf-8")
APP_MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
BADGE = (UI / "BotStateBadge.swift").read_text(encoding="utf-8")
COORDINATOR = (ROOT / "Apps" / "DuneMobile" / "Views" / "LiveActivityCoordinator.swift").read_text(encoding="utf-8")
ATTRIBUTES = (ROOT / "Apps" / "DuneLiveActivity" / "DuneTurnAttributes.swift").read_text(encoding="utf-8")
WIDGET = (ROOT / "Apps" / "DuneLiveActivity" / "DuneTurnLiveActivity.swift").read_text(encoding="utf-8")
SIDEBAR = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "SidebarBotList.swift").read_text(encoding="utf-8")
LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")
PET = (ROOT / "Apps" / "DuneMac" / "Pets" / "PetView.swift").read_text(encoding="utf-8")
SWIFT_TESTS = (ROOT / "Tests" / "DuneKitTests" / "BotActivityTrackerTests.swift").read_text(encoding="utf-8")

STATES = ["idle", "thinking", "reading", "writing", "running", "searching", "analysing",
          "working", "computer", "waiting", "blocked", "done"]
LABELS = {
    "idle": "Idle",
    "thinking": "Thinking",
    "reading": "Reading",
    "writing": "Writing",
    "running": "Running code",
    "searching": "Searching",
    "analysing": "Analysing",
    "working": "Working",
    "computer": "Using the computer",
    "waiting": "Waiting for you",
    "blocked": "Blocked",
    "done": "Done",
}

# Every surface that prints a bot's state. None of these may spell one of the eight words itself.
SURFACES = {
    "activity": ACTIVITY,
    "words": WORDS,
    "tracker": TRACKER,
    "badge": BADGE,
    "coordinator": COORDINATOR,
    "attributes": ATTRIBUTES,
    "widget": WIDGET,
    "sidebar": SIDEBAR,
    "list": LIST,
    "pet": PET,
}


def body(symbol: str, source: str = TRACKER) -> str:
    """The opening brace's contents of `symbol`, by brace balance."""
    start = source.index(symbol)
    open_brace = source.index("{", start)
    depth = 0
    for index in range(open_brace, len(source)):
        if source[index] == "{":
            depth += 1
        elif source[index] == "}":
            depth -= 1
            if depth == 0:
                return source[open_brace:index + 1]
    raise AssertionError(f"{symbol} is not closed")


def code(source: str) -> str:
    """Source with whole-line comments removed: a doc may name a word, code may not spell it."""
    return "\n".join(line for line in source.splitlines()
                     if not line.lstrip().startswith("//"))


def cases(source: str) -> list[str]:
    """The `case` declarations of an enum at one indent, in source order."""
    return re.findall(r"^    case (\w+)$", source, re.M)


class TheStatesAreExactlyThese(unittest.TestCase):
    def test_the_case_list_is_the_shared_one_in_order(self) -> None:
        self.assertEqual(cases(ACTIVITY), STATES)

    def test_the_shape_callers_compile_against_is_kept(self) -> None:
        self.assertIn("public enum BotAvatarActivity: String, CaseIterable, Hashable, Sendable", ACTIVITY)

    def test_error_is_gone(self) -> None:
        # `error` never became a state; a failed run is `blocked`. `writing` is back, but as a *word*
        # for a bot with a pen in its hand, not the reference's retired pose.
        self.assertNotIn("case error", ACTIVITY)
        # …and nothing in the app still names it as a member: that would not compile, and the point
        # of the guard is to fail here, before a Mac does.
        for path in sorted(ROOT.glob("Sources/**/*.swift")) + sorted(ROOT.glob("Apps/**/*.swift")):
            source = path.read_text(encoding="utf-8")
            for old in ("BotAvatarActivity.error", "activity == .error", "activity != .error"):
                self.assertNotIn(old, source, f"{path.name} still uses the old error state")

    def test_a_write_tool_says_writing(self) -> None:
        # The reference's writing set survives byte for byte; only the word it picks changed.
        self.assertIn('public static let writingTools: Set<String> = ["write_file"]', ACTIVITY)
        from_block = body("public static func from", ACTIVITY)
        self.assertIn("if writingTools.contains(tool) { return .writing }", from_block)
        self.assertIn("if composing { return .writing }", from_block)

    def test_a_failed_run_is_blocked(self) -> None:
        from_block = body("public static func from", ACTIVITY)
        self.assertIn('if status == "failed" { return .blocked }', from_block)


class TheWordComesFromWhatTheToolIsDoing(unittest.TestCase):
    """`Writing`, `Running code`, `Searching`, `Analysing` — earned by a name, or not claimed."""

    @staticmethod
    def tools() -> dict[str, str]:
        """The `toolWords` table, name → case, read off the source."""
        table = re.search(r"public static let toolWords: \[String: BotAvatarActivity\] = \[(.*?)\n    \]",
                          ACTIVITY, re.S)
        assert table is not None, "the toolWords table is gone"
        return dict(re.findall(r'"([a-z_]+)": \.(\w+),', table.group(1)))

    def test_a_write_tool_maps_to_writing(self) -> None:
        found = self.tools()
        for name in ("edit_file", "patch", "apply_patch"):
            self.assertEqual(found.get(name), "writing", name)

    def test_a_shell_maps_to_running_code(self) -> None:
        # `shell` is the reference's own computer tool as well, so the running set is asked first.
        self.assertIn('public static let runningTools: Set<String> = ["shell"]', ACTIVITY)
        from_block = body("public static func from", ACTIVITY)
        self.assertIn("if runningTools.contains(tool) { return .running }", from_block)
        self.assertLess(from_block.index("runningTools.contains(tool)"),
                        from_block.index("computerTools.contains(tool)"),
                        "a shell would say 'Using the computer' again")

    def test_a_list_or_grep_maps_to_reading_and_a_web_search_to_searching(self) -> None:
        found = self.tools()
        for name in ("grep", "glob", "list_files", "search_files"):
            self.assertEqual(found.get(name), "reading", name)
        for name in ("web_search", "browse"):
            self.assertEqual(found.get(name), "searching", name)

    def test_an_unknown_tool_is_plain_working(self) -> None:
        # The one shrug in the ladder, and it must stay the last answer in the tool block: a wrong
        # word is worse than a plain one.
        from_block = body("public static func from", ACTIVITY)
        tools = from_block[from_block.index("if let tool = toolNames.last"):]
        tools = tools[:tools.index("if composing")]
        self.assertIn("return .working", tools)
        self.assertTrue(tools.rstrip().endswith("return .working\n        }"), tools)

    def test_no_tool_and_no_composing_is_analysing(self) -> None:
        from_block = body("public static func from", ACTIVITY)
        ladder = from_block[from_block.index("if composing"):]
        self.assertIn("if thinking { return .thinking }", ladder)
        self.assertTrue(ladder.rstrip().endswith("return .analysing\n    }"), ladder)


class TheWordsLiveInOneFunction(unittest.TestCase):
    def test_the_word_table_has_one_row_per_state(self) -> None:
        self.assertEqual(cases(WORDS), STATES)
        found = dict(re.findall(r"case \.(\w+): return \"([^\"]+)\"", WORDS))
        self.assertEqual(found, LABELS)

    def test_every_state_has_exactly_one_word(self) -> None:
        # A state missing from the table prints its own raw value, which is an internal name; two
        # states sharing a word makes the roster lie about which one is which.
        self.assertEqual(sorted(LABELS), sorted(cases(WORDS)))
        self.assertEqual(sorted(LABELS), sorted(cases(ACTIVITY)))
        self.assertEqual(len(set(LABELS.values())), len(STATES), "two states print the same word")

    def test_the_activity_delegates_instead_of_restating(self) -> None:
        label = body("public var label", ACTIVITY)
        self.assertIn("BotStateWord(rawValue: rawValue)?.label", label)
        self.assertNotIn('"', label, "the activity spells a word itself")

    def test_no_surface_spells_a_word_itself(self) -> None:
        # `BotStateWord.swift` is the one file allowed to contain them; every other surface asks
        # for `label`. "Done" is the dangerous one — it is also a sheet button — which is why the
        # check is per surface rather than a blanket grep of the tree.
        for name, source in SURFACES.items():
            if name == "words":
                continue
            for state, word in LABELS.items():
                self.assertNotIn(f'"{word}"', code(source),
                                 f"{name} spells {state} as {word!r} itself")

    def test_the_badge_is_the_word_and_nothing_else(self) -> None:
        self.assertIn("Text(activity.label)", BADGE)
        self.assertIn("if activity == .idle", BADGE)

    def test_the_roster_and_the_pet_read_the_badge(self) -> None:
        self.assertIn("BotStateBadge(activity:", SIDEBAR)
        self.assertIn("BotStateBadge(activity:", LIST)
        self.assertIn("BotStateBadge(activity: pet.activity", PET)
        # The pet takes the tracker's answer rather than deriving one of its own.
        self.assertIn("pet.model.setActivity(store.activity(for: botID))",
                      (ROOT / "Apps" / "DuneMac" / "Pets" / "DesktopPetController.swift").read_text(encoding="utf-8"))


class DoneIsHeldThenFallsToIdle(unittest.TestCase):
    def test_the_hold_is_four_seconds(self) -> None:
        self.assertIn("public static let doneHold: TimeInterval = 4", TRACKER)

    def test_both_ways_a_turn_ends_stamp_the_clock(self) -> None:
        settled = body("public mutating func settled")
        self.assertIn("state.finishedAt = clock()", settled)
        streaming = body("public mutating func setStreaming")
        self.assertIn("state.finishedAt = clock()", streaming)
        self.assertIn('state.status = "completed"', streaming)

    def test_the_face_reads_the_hold_before_the_ladder(self) -> None:
        activity = body("public func activity(for botID: BotID)")
        self.assertIn("if !state.background,", activity)
        self.assertIn("clock().timeIntervalSince(finished) < Self.doneHold", activity)
        self.assertIn("return .done", activity)
        # Blocked first, then done, then the ladder.
        self.assertLess(activity.index("state.blocked"), activity.index("state.finishedAt"))
        self.assertLess(activity.index("state.finishedAt"), activity.index("BotAvatarActivity.from("))

    def test_a_new_turn_clears_the_hold(self) -> None:
        for symbol in ("public mutating func setStreaming", "public mutating func toolStarted",
                       "public mutating func setComposing", "public mutating func setStatus"):
            self.assertIn("state.finishedAt = nil", body(symbol), symbol)

    def test_the_hold_expires_on_screen(self) -> None:
        expiry = body("public mutating func expireDone")
        self.assertIn("state.finishedAt = nil", expiry)
        hold = body("private func holdDone", APP_MODEL)
        self.assertIn("Task.sleep(for: .seconds(BotActivityTracker.doneHold))", hold)
        self.assertIn("self.botActivityTracker.expireDone(for: botID)", hold)
        self.assertIn("holdDone(for: bot)", body("private func syncActivityWithRunState", APP_MODEL))


class BlockedClearsOnANewTurn(unittest.TestCase):
    def test_a_host_error_blocks_the_bot(self) -> None:
        apply_block = body("public mutating func apply")
        self.assertIn("case .error:", apply_block)
        self.assertIn("hostFailed(botID: botID)", apply_block)
        failed = body("public mutating func hostFailed")
        self.assertIn("state.blocked = true", failed)
        self.assertIn("state.openCalls = []", failed, "the stopped tool must not stay on the face")

    def test_blocked_outranks_a_request_and_a_tool(self) -> None:
        activity = body("public func activity(for botID: BotID)")
        self.assertIn("if state.blocked { return .blocked }", activity)
        # Nothing else may precede it — not the request fold, not the ladder.
        self.assertEqual(min([activity.index("if state.blocked"),
                              activity.index("state.finishedAt"),
                              activity.index("BotAvatarActivity.from(")]),
                         activity.index("if state.blocked"))

    def test_the_next_turn_takes_it_off(self) -> None:
        # The next turn's own work clears it. `setStreaming` is deliberately not in this list: the
        # model re-asserts it on every event, including the one that reported the failure.
        for symbol, needle in (("public mutating func toolStarted", "state.blocked = false"),
                               ("public mutating func setComposing", "state.blocked = false"),
                               ("public mutating func setStatus", "state.blocked = false"),
                               ("public mutating func setWaitingOnUser", "state.blocked = false")):
            self.assertIn(needle, body(symbol), symbol)
        self.assertNotIn("state.blocked = false", body("public mutating func setStreaming"))

    def test_the_model_attributes_an_error_to_its_own_bot(self) -> None:
        track = body("private func trackActivity", APP_MODEL)
        self.assertIn(".error(let session, _, _):", track)
        self.assertIn("updateActivity(for: bot) { $0.apply(event, bot: bot) }", track)
        # …and no longer files it under "not a bot's state". `.botMessage` is in this list for the
        # same reason a reaction is: a bot-to-bot exchange is a transcript row that arrived as an
        # event, not work in flight, so it must not move the face.
        self.assertIn("case .ready, .state, .requestCancelled, .contextUsage, .turnUsage, .sessionUpdated,",
                      track)
        self.assertIn(".reactionUpdated, .botMessage, .unknown:", " ".join(track.split()))

    def test_the_swift_behavioural_half_is_named(self) -> None:
        for name in ("testAFailureOutranksARequest",
                     "testABlockedBotClearsOnTheNextTurn",
                     "testAFinishedTurnIsDoneThenIdle"):
            self.assertIn(f"func {name}(", SWIFT_TESTS, name)


class TheLiveActivitySaysTheSameWords(unittest.TestCase):
    def test_the_phase_word_is_the_state_word(self) -> None:
        word = body("public static func word", ATTRIBUTES)
        self.assertIn("case .working: return BotStateWord.working.label", word)
        self.assertIn("case .needsYou: return BotStateWord.waiting.label", word)
        self.assertIn("case .done: return BotStateWord.done.label", word)
        self.assertNotIn('return "', word, "the phase spells a word itself")

    def test_the_step_line_asks_the_activity(self) -> None:
        step = body("private func stepLine()", COORDINATOR)
        self.assertIn("return activity.label", step)
        self.assertIn("BotAvatarActivity.waiting.label", step)
        # The stop outranks the tool, and a failure outranks the stop.
        self.assertLess(step.index("activity == .blocked"), step.index("model.hasPendingRequests"))
        self.assertLess(step.index("model.hasPendingRequests"), step.index("model.liveTools.last"))

    def test_the_old_second_vocabulary_is_gone(self) -> None:
        for source in (COORDINATOR, ATTRIBUTES, WIDGET):
            rendered = code(source)
            self.assertNotIn('"Needs you"', rendered)
            self.assertNotIn('"Finished"', rendered)
            self.assertNotIn('"Waiting on you"', rendered)


if __name__ == "__main__":
    unittest.main()


def test_the_working_row_says_what_the_bot_is_doing() -> None:
    """The row under a running bot used to cycle kaomoji moods; it states the work now."""
    source = (ROOT / "Sources" / "DuneUI" / "WorkingStatus.swift").read_text(encoding="utf-8")
    # The kaomoji are the tell: those eight phrases were the whole vocabulary before.
    for face in ("◉_◉", "(´･_･`)", "(¬‿¬)", "(・_・;)", "(￣▽￣)ノ"):
        assert face not in source, f"the row still draws the kaomoji {face}"
    assert "BotStateWord(rawValue: activity.rawValue)" in source, (
        "the row keeps its own word list instead of the one table"
    )
    assert "static func phrase(for activity: BotAvatarActivity)" in source


def test_no_state_row_rotates_a_phrase() -> None:
    source = (ROOT / "Sources" / "DuneUI" / "WorkingStatus.swift").read_text(encoding="utf-8")
    assert "Timer.publish" not in source, "a status that changes on a timer is decoration again"
