"""The Live Activity: a card that says a bot is working on the message, and stays there until the
owner takes it away.

This is Swift that cannot run here — ActivityKit only exists on an iOS device, and the widget is a
second process — so the contract is pinned from source, the way the rest of the cross-platform
shells are:

* **one type in two processes.** `DuneTurnAttributes` is compiled into the app *and* the
  extension. Two declarations of it would be a runtime failure, not a compile error, so the file
  exists once and neither side imports the other's module;
* **every presentation has a view.** The Dynamic Island picks a region, not us: a missing
  `compactTrailing` is a blank trailing slot, invisible in code review;
* **the coordinator rides `isStreaming`.** No hook in `AppModel`, no second notion of "a turn is
  running", and no second activity when a new turn starts on top of a showing card;
* **nothing is unguarded.** The Mac and any SDK without ActivityKit must keep compiling, and a
  phone with the feature switched off must log one reason instead of 400.

And two rules that came from the owner's screenshot of 0.1.618 — a black pill two-thirds of the
phone wide, covering the status bar, saying nothing but an icon and `1:06`:

* **a compact slot owns no width.** The island sizes itself from what `compactLeading`,
  `compactTrailing` and `minimal` *report*, so a `Spacer()`, an `.frame(maxWidth: .infinity)` or a
  `Text` measuring against the full proposal widens the pill until it sits on top of the clock and
  the battery. Every compact view is pinned to its intrinsic size, and the bot's name is shortened in
  code so that size is small. Pinning was not enough on its own: the one view that has no ideal size
  to pin is a live timer, and that is the third block below;
* **a glance answers "which bot" and "what did it say".** Compact carries the bot's name; the
  expanded island and the lock-screen card carry the first line or two of the reply, which is a
  field on `ContentState` and is flattened and capped by the type, not by each view.

And one rule from the screenshot after it — a lock-screen card that was a pale tint and no words:

* **every word travels in the state, and the state is never empty.** The card is drawn in a second
  process that can see nothing of the app's model, so a sentence written as a literal in the view,
  or a name captured once when the activity is requested, is all the card can ever say — and a card
  whose only fields are fixed at `request` time never learns anything about the turn it is showing.
  `ContentState.step` is the line the coordinator fills from `liveTools`/`activity(forBot:)`/
  `streamingText`, `update` is called when it changes, and both the initialiser and the decoder end
  at a neutral word so no caller and no older activity can put a blank line on the lock screen.

And three rules from the screenshots after that — a pill again two-thirds of the phone wide, a card
that vanished seconds after it appeared, and a blank gold panel while the turn ran:

* **no clock in this feature is a live timer.** `Text(date, style: .timer)` is the one view that
  cannot be pinned: it has to be able to render any elapsed value, so the layout hands it the width
  it proposed and `.fixedSize(horizontal:)` pins a size the text does not have. In the compact
  trailing slot that widened the island to ~82% of the screen — the mark and the name hugged at the
  leading edge of a mostly empty pill — and on the Lock Screen the same view took the row's width and
  squeezed the name and the step line to nothing, which is the blank panel. `DuneTurnElapsed`
  formats the number; a formatted string's width is its digits;
* **the card stays until the owner removes it.** `end(_:dismissalPolicy:)` is the only call that can
  take a card away, and even `.default` clears the Dynamic Island and keeps only the Lock Screen copy.
  So the coordinator has no `end(` at all: a finished turn is an update to `.done`, `staleAfter` is
  the system's own eight-hour ceiling rather than thirty minutes, and a new turn re-points the card
  that is already up. A leftover from a dead process is told the truth (retired to `Done`), not yanked;
* **the card is a fixed black panel with white ink, with words on it from the first frame.**
  `.activityBackgroundTint(Color.black)` is the owner-approved reference card in both light and dark
  appearance, and the ink is white so it stays legible on it, with amber only on the accent. The step
  line is drawn for *every* phase, not only once the reply lands.

And the rule from the owner's next ask — "add some text on the dynamic island like Working when a bot
is working, Needs you when a bot has a question for me, and Finished for when a bot has finished a
task":

* **one word, one function, three surfaces.** `ContentState.word(_:)` is the only place the three
  strings exist; the compact trailing slot, the expanded centre and the Lock Screen status line all
  draw it, so they cannot drift into three vocabularies for the same turn. The compact pill carries
  the word where it used to carry the clock — the word is what he reads without expanding it — and
  the elapsed number moved to the expanded trailing, where digits have room;
* **`needsYou` is a real state, not a punctuation test.** It is a request in
  `AppModel.pendingRequests` (the array the approval sheet draws), pushed by the coordinator's own
  subscription. A reply that ends in a question mark is still a bot working.

What a real device has to confirm (it cannot be asserted here): that the extension is embedded and
signed, that the compact pill sits inside the notch's width instead of over the status bar, that the
card reads as the fixed black panel with white ink rather than translucent glass, and that the
finished card is still there after the phone has been locked and unlocked an hour later.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXT = ROOT / "Apps" / "DuneLiveActivity"
ATTRIBUTES = (EXT / "DuneTurnAttributes.swift").read_text(encoding="utf-8")
WIDGET = (EXT / "DuneTurnLiveActivity.swift").read_text(encoding="utf-8")
PLIST_PATH = EXT / "Info.plist"
# XcodeGen writes the extension's Info.plist from project.yml on every generate, and .gitignore keeps
# it out of the tree — so it is absent in a fresh worktree and in CI. The assertions that need it fall
# back to project.yml, which is the source it is generated from.
PLIST = PLIST_PATH.read_text(encoding="utf-8") if PLIST_PATH.exists() else ""
PROJECT = (ROOT / "project.yml").read_text(encoding="utf-8")
COORDINATOR = (ROOT / "Apps" / "DuneMobile" / "Views" / "LiveActivityCoordinator.swift").read_text(encoding="utf-8")
APP_MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
# The shell that owns the coordinator. Read only to prove it does nothing else with it.
SHELL = (ROOT / "Apps" / "DuneMobile" / "DuneMobileApp.swift").read_text(encoding="utf-8")


def braced(source: str, start: int) -> str:
    """The contents of the first brace-balanced block at or after `start`."""
    open_brace = source.index("{", start)
    depth = 0
    for index in range(open_brace, len(source)):
        if source[index] == "{":
            depth += 1
        elif source[index] == "}":
            depth -= 1
            if depth == 0:
                return source[open_brace:index + 1]
    raise AssertionError("block is not closed")


def body(symbol: str, source: str = COORDINATOR) -> str:
    """The opening brace's contents of `symbol`."""
    return braced(source, source.index(symbol))


def region(name: str) -> str:
    """The view body of one Dynamic Island expanded region."""
    return braced(WIDGET, WIDGET.index(f"DynamicIslandExpandedRegion(.{name})"))


def section(heading: str) -> str:
    """One `// MARK: -` section of the widget file."""
    start = WIDGET.index(heading)
    end = WIDGET.find("// MARK: -", start + len(heading))
    return WIDGET[start:end if end != -1 else len(WIDGET)]


def compact(name: str) -> str:
    """The view body of one Dynamic Island compact presentation."""
    return braced(WIDGET, WIDGET.index(f"{name}: {{"))


def piece(declaration: str) -> str:
    """The body of one private view or enum in the widget file."""
    return braced(WIDGET, WIDGET.index(declaration))


def code(source: str) -> str:
    """A Swift source with its `//` comments stripped.

    Every guard here is about what *runs*: the file's comments name the very modifiers the guards
    forbid (`.timer`, `activityBackgroundTint`), because the reason a rule exists belongs next to the
    rule. Stripping comments is what lets both be true.
    """
    kept = []
    for line in source.splitlines():
        marker = line.find("//")
        kept.append(line if marker == -1 else line[:marker])
    return "\n".join(kept)


class TheCardIsOneTypeInTwoProcesses(unittest.TestCase):
    def test_the_attributes_are_declared_once(self) -> None:
        # The app asks for an activity and the extension draws it, so both must compile the *same*
        # `ActivityAttributes` conformance. A copy in each target type-checks and then hands the
        # extension a type it has never heard of, and the card silently never appears.
        self.assertTrue((EXT / "DuneTurnAttributes.swift").exists())
        self.assertFalse((ROOT / "Apps" / "DuneMobile" / "Views" / "DuneTurnAttributes.swift").exists())
        self.assertIn("public struct DuneTurnAttributes: ActivityAttributes", ATTRIBUTES)
        self.assertIn("public struct ContentState: Codable, Hashable, Sendable", ATTRIBUTES)

    def test_the_three_phases_are_working_needs_you_and_done(self) -> None:
        phase = body("public enum Phase: String, Codable, Hashable, Sendable", ATTRIBUTES)
        self.assertIn("case working", phase)
        self.assertIn("case needsYou", phase)
        self.assertIn("case done", phase)
        # Nothing else. A queue/error/paused state here would be state the card cannot be told
        # about without the app pushing an update for every one of them, and "needs you" is the
        # only stop the owner can actually clear from his phone.
        self.assertEqual(len(re.findall(r"\bcase \w+", phase)), 3)

    def test_elapsed_time_is_a_date_not_a_measured_number(self) -> None:
        # A stored duration freezes at whatever the app last sent, so the state carries the date the
        # turn began; a running card ticks itself with the system timer, and a finished one shows
        # the total in words ("45 s", "2 min") from the two dates.
        self.assertIn("public var startedAt: Date", ATTRIBUTES)
        label = piece("private struct DuneTurnElapsedLabel: View")
        self.assertIn("DuneTurnElapsed.total(from: state.startedAt, to: finishedAt)", label)
        self.assertIn("DuneTurnLiveTimer(startedAt: state.startedAt, tone: tone)", label)
        self.assertIn("DuneTurnElapsed.short(from: state.startedAt", label)
        timer = piece("private struct DuneTurnLiveTimer: View")
        self.assertIn("Text(timerInterval: startedAt...DuneTurnTimerSpan.end(", timer)
        self.assertIn("DuneTurnTimerSpan.widest(startedAt: startedAt, now: now)", timer)
        self.assertIn(".hidden()", timer)
        self.assertIn("Text(timerInterval: startedAt...DuneTurnTimerSpan.end(", WIDGET)
        self.assertNotIn(".timer", code(WIDGET))

    def test_the_bot_name_travels_in_the_attributes(self) -> None:
        # One turn belongs to one bot from start to finish, so the name is fixed at request time.
        self.assertIn("public var botName: String", ATTRIBUTES)
        self.assertIn("DuneTurnAttributes(botName: name,", COORDINATOR)
        self.assertIn("hostID: model?.hostName", COORDINATOR)
        self.assertIn("turnID: turn.id.uuidString", COORDINATOR)

    def test_the_extension_does_not_link_the_app(self) -> None:
        # A widget extension loads in its own process; importing the app's module or package stack
        # drags the socket client and every view in with it. The one exception is the state-word
        # table: `BotStateWord.swift` is compiled straight into the extension, and the app's copy of
        # this file imports `DuneKit` only where the module exists (the app target links it).
        for name, source in (("attributes", ATTRIBUTES), ("widget", WIDGET)):
            for forbidden in ("import DuneAppKit", "import DuneUI",
                              "import UIKit", "import AppModel"):
                self.assertNotIn(forbidden, source, f"{name} links the app: {forbidden}")
        self.assertNotIn("\nimport DuneKit\n", WIDGET)
        self.assertIn("#if canImport(DuneKit)\nimport DuneKit\n#endif", ATTRIBUTES)
        # …and the extension gets the words by compiling that one file, not by linking the package.
        project = (ROOT / "project.yml").read_text(encoding="utf-8")
        self.assertIn("- path: Sources/DuneKit/BotStateWord.swift", project)


class EveryPresentationHasAView(unittest.TestCase):
    def test_one_activity_configuration_for_the_shared_type(self) -> None:
        self.assertIn("ActivityConfiguration(for: DuneTurnAttributes.self)", WIDGET)
        self.assertIn("@main", WIDGET)
        self.assertIn(": Widget {", WIDGET)

    def test_all_four_expanded_regions_are_drawn(self) -> None:
        # The island composes these four; a missing one is a blank slot, which reads as a bug in
        # the type system rather than in the layout.
        for name in ("leading", "trailing", "center", "bottom"):
            self.assertEqual(WIDGET.count(f"DynamicIslandExpandedRegion(.{name})"), 1,
                             f"{name} is missing or drawn twice")
            self.assertGreater(len(region(name).strip()), 2, f"{name} has an empty view")

    def test_all_three_compact_presentations_are_drawn(self) -> None:
        self.assertIn("compactLeading: {", WIDGET)
        self.assertIn("compactTrailing: {", WIDGET)
        self.assertIn("minimal: {", WIDGET)
        for closure in ("compactLeading", "compactTrailing", "minimal"):
            content = braced(WIDGET, WIDGET.index(f"{closure}: {{"))
            self.assertGreater(len(content.strip()), 2, f"{closure} has an empty view")

    def test_the_lock_screen_card_is_the_content_builder(self) -> None:
        content = WIDGET[WIDGET.index("ActivityConfiguration(for:"):WIDGET.index("} dynamicIsland:")]
        self.assertIn("DuneTurnLockScreen(", content)
        # The owner-approved card is a fixed black panel in both appearances. The tint is the
        # background; the only other colour is the system action label's amber accent.
        self.assertNotIn("activityBackgroundTint(canvas)", code(WIDGET))
        self.assertIn("activityBackgroundTint(Color.black)", code(WIDGET))
        self.assertIn(".activitySystemActionForegroundColor(DuneTurnAccent.amber)", content)

    def test_the_state_picks_the_glyph_and_the_sentence(self) -> None:
        # One glyph per phase, from one function: an in-progress bubble while it works, a question
        # bubble while it is blocked on him, a tick once it is over. The words are the state's (see
        # `TheIslandSaysOneWord`); what a card draws when its `step` is missing is the same word.
        self.assertIn('"ellipsis.bubble"', WIDGET)
        self.assertIn('"questionmark.bubble"', WIDGET)
        self.assertIn('"checkmark.circle"', WIDGET)
        mark = piece("private struct DuneTurnMark: View")
        self.assertIn("static func symbol(", mark)
        self.assertIn("Image(systemName: Self.symbol(phase))", mark)
        status = piece("private struct DuneTurnStatusLine: View")
        self.assertIn("DuneTurnAttributes.ContentState.word(state.phase)", status)

    def test_a_stale_card_stops_claiming_to_work(self) -> None:
        # `staleDate` fires when the app could not update the card (killed mid-turn). The sentence
        # has to step back to what is still true rather than keep animating a turn that may be over.
        self.assertIn("isStale", WIDGET)
        self.assertIn("Updates unavailable; open to refresh.", WIDGET)


class ThePaletteIsTheAccentOnABlackCard(unittest.TestCase):
    def test_the_only_literal_colour_is_the_theme_s_accent(self) -> None:
        # `Theme.carbon`: accent #CC6543. The extension cannot import `DuneUI` (see above), so the
        # value is restated — one value, and it is an *accent*: the glyph, the keyline, the system
        # action tint and the card's working word. The card's background is the fixed black panel.
        self.assertIn("0xCC6543", WIDGET)
        found = set(re.findall(
            r"Color\(\.sRGB, red: (\d+) / 255, green: (\d+) / 255, blue: (\d+) / 255", WIDGET))
        self.assertEqual(found, {("204", "101", "67")})

    def test_the_card_is_black_with_white_ink(self) -> None:
        # The owner's reference: an opaque black card in both light and dark appearance, with white
        # words on it. There is no paper canvas, no light-on-paper ink and no translucent glass lift.
        body = code(WIDGET)
        self.assertIn("activityBackgroundTint(Color.black)", body)
        for gone in ("DuneTurnInk", "0xFAF9F5", "DuneTurnGlass",
                     "activityBackgroundTint(Color.white"):
            self.assertNotIn(gone, body, f"the card still carries {gone}")
        self.assertIn("case .card: return Color.white", piece("private enum DuneTurnTone"))

    def test_every_word_on_the_black_card_is_white(self) -> None:
        tone = piece("private enum DuneTurnTone")
        self.assertIn("case .card: return Color.white", tone)
        self.assertIn("case .card: return Color.white.opacity(0.72)", tone)
        # The island is black in both appearances too, so it shares the same white pair.
        self.assertIn("case .island: return Color.white", tone)
        self.assertIn("Color.white.opacity(0.72)", tone)
        # Centre (name + step), trailing (elapsed) and the bottom snippet: every island piece that
        # prints names the island's tone.
        island = WIDGET[WIDGET.index("} dynamicIsland:"):WIDGET.index("// MARK: - Pieces")]
        # The expanded trailing number and the bottom snippet are the two pieces in that slice that
        # take an ink of their own; the centre's status line and the compact word are asserted in
        # `TheIslandSaysOneWord`, where what they *say* is the subject.
        self.assertEqual(island.count("tone: .island"), 3)
        self.assertIn("DuneTurnElapsedLabel(state: context.state, tone: .island)", island)

    def test_no_asset_catalogue_or_remote_image_is_involved(self) -> None:
        # Live Activity snapshots get a small memory budget and no async image loading worth the
        # complexity; the card is text and SF Symbols.
        for forbidden in ('Image("', "AsyncImage", "UIImage", "Image(uiImage"):
            self.assertNotIn(forbidden, WIDGET, forbidden)


class TheCoordinatorRidesTheModelsExistingState(unittest.TestCase):
    def test_it_subscribes_to_the_published_flag(self) -> None:
        self.assertIn("@MainActor", COORDINATOR)
        self.assertIn("final class LiveActivityCoordinator: ObservableObject", COORDINATOR)
        self.assertIn("model.$liveActivityTurn", COORDINATOR)
        self.assertIn("model.$completedLiveActivityTurn", COORDINATOR)
        # A second turn is not a second transition, and a redraw is not a turn.
        self.assertIn(".removeDuplicates()", COORDINATOR)
        self.assertIn("func attach(to model: AppModel", COORDINATOR)

    def test_a_turn_begin_starts_and_a_turn_end_finishes(self) -> None:
        attach = body("func attach(to model: AppModel")
        start = attach[attach.index("model.$liveActivityTurn"):attach.index("model.$completedLiveActivityTurn")]
        self.assertIn("self.begin(turn: turn)", start)
        stop = attach[attach.index("model.$completedLiveActivityTurn"):]
        self.assertIn("self.finish(done)", stop)
        self.assertNotIn("abandonForSelectionChange", attach)
        self.assertNotIn("model.$selectedBotID", attach)

    def test_a_second_turn_requests_fresh_only_after_the_previous_ends(self) -> None:
        # The terminal path ends the card immediately and clears the handle; the next turn requests
        # one fresh card, and a duplicate begin for the same turn id is ignored.
        begin = body("private func begin(turn: LiveTurnActivity)")
        self.assertIn("if representedTurnID == turn.id, activity != nil || requestInFlight { return }", begin)
        self.assertIn("Activity.request(attributes: attributes, content: content, pushType: nil)", begin)
        self.assertEqual(COORDINATOR.count("Activity.request("), 1)
        # A new turn never repurposes a previous card; completed cards are retained by iOS.
        self.assertIn("dismissalPolicy: .default", begin)

    def test_a_card_left_by_another_process_is_ended_before_a_new_one(self) -> None:
        # After a relaunch the handle is gone but a card may still be on screen; N03 ends orphaned
        # old-scope cards promptly, and a new request waits behind that sweep.
        sweep = body("func retireLeftovers()")
        self.assertIn("Activity<DuneTurnAttributes>.activities", sweep)
        self.assertIn("phase != .done", sweep, "completed cards are preserved across launches")
        self.assertIn("await leftover.end(content, dismissalPolicy: .default)", sweep)
        self.assertIn('terminalOutcome: LiveTurnOutcome.interrupted.rawValue', sweep)
        begin = body("private func begin(turn: LiveTurnActivity)")
        self.assertNotIn("activities.first(where:", begin)
        self.assertIn("await pending?.value", begin)

    def test_it_finishes_the_card_with_the_reply_and_ends_it(self) -> None:
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("phase: .done", finish)
        self.assertIn("replySnippet: finalSnippet", finish)
        self.assertIn("step: Self.doneWords", finish)
        self.assertIn("staleDate: nil", finish)
        # Retention policy: end the terminal card with final content and `.default` dismissal.
        self.assertIn("dismissalPolicy: .default", finish)
        self.assertIn("terminalOutcome: done.outcome.rawValue", finish)
        self.assertIn("pendingTerminal = content", finish)
        self.assertIn("self.activity = nil", finish)

    def test_termination_ends_orphaned_cards(self) -> None:
        # N03: orphaned old-scope cards are ended immediately instead of lingering as Done.
        sweep = body("func retireLeftovers()")
        self.assertIn("Activity<DuneTurnAttributes>.activities", sweep)
        self.assertIn("await leftover.end(content, dismissalPolicy: .default)", sweep)
        self.assertNotIn("leftover.update(content)", sweep)
        attach = body("func attach(to model: AppModel")
        self.assertIn("retireLeftovers()", attach)

    def test_a_new_turn_waits_for_the_sweep_and_is_serialized(self) -> None:
        # All ActivityKit mutations are serialized (retire -> request -> update -> end). An old
        # progress write is refused after a terminal end or a newer turn.
        push = body("private func push(")
        self.assertIn("guard self.representedTurnID == turn, self.activity?.id == id else { return }", push)
        self.assertIn("enqueue {", push)
        begin = body("private func begin(turn: LiveTurnActivity)")
        self.assertIn("let pending = retirement", begin)
        self.assertIn("await pending?.value", begin)
        self.assertIn("Activity.request(attributes: attributes", begin)
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("guard done.id == representedTurnID else { return }", finish)
        self.assertIn("enqueue {", finish)
        progress = body("private func progress()")
        self.assertIn("push(content, to: activity)", progress)
        self.assertIn("terminalTurnID != turn", progress)
        self.assertIn("progressTask?.cancel()", progress)

    def test_the_name_is_the_represented_bot(self) -> None:
        begin = body("private func begin(turn: LiveTurnActivity)")
        self.assertIn("model?.bots.first(where: { $0.id == turn.botID })?.displayName", begin)
        self.assertIn("model?.selectedBot?.displayName", begin)

    def test_the_model_is_never_edited(self) -> None:
        # The whole point of the design: `isStreaming` is already published, so the feature observes
        # it. A hook in the model would be this feature's problem leaking into everyone else's.
        # N03 needs authoritative terminal turn identity in the model; ActivityKit itself must
        # never appear there, and the coordinator still never writes transcript/streaming flags.
        self.assertNotIn("ActivityKit", APP_MODEL)
        self.assertNotIn("Activity<", APP_MODEL)
        self.assertIn("liveActivityTurn", APP_MODEL)
        self.assertIn("completedLiveActivityTurn", APP_MODEL)
        self.assertEqual(re.findall(r"\bisStreaming\s*=\s*(?:true|false)", COORDINATOR), [])
        self.assertNotIn("model.isStreaming", COORDINATOR)


class ItDegradesInsteadOfCrashing(unittest.TestCase):
    def _activitykit_region(self) -> str:
        start = COORDINATOR.index("#if os(iOS) && canImport(ActivityKit)")
        end = COORDINATOR.index("#else", start)
        return COORDINATOR[start:end]

    def test_every_activitykit_call_sits_inside_the_guard(self) -> None:
        real = self._activitykit_region()
        for symbol in ("Activity<", "Activity.request(", "ActivityAuthorizationInfo(",
                       "ActivityContent(", "import ActivityKit"):
            self.assertIn(symbol, real, f"{symbol} should be in the guarded half")
            # …and nowhere else: the stub half must not name the framework at all.
            rest = COORDINATOR.replace(real, "")
            self.assertNotIn(symbol, rest, f"{symbol} escaped the guard")

    def test_the_api_floor_is_checked_before_asking(self) -> None:
        begin = body("private func begin(turn: LiveTurnActivity)")
        self.assertIn("guard #available(iOS 16.2, *) else", begin)
        self.assertLess(begin.index("#available(iOS 16.2, *)"),
                        begin.index("Activity.request("))

    def test_the_widget_sources_are_guarded_too(self) -> None:
        # Both files are compiled into the app as well (the attributes) or into a target that may
        # one day be added elsewhere, so an unguarded `import ActivityKit` would break the Mac.
        self.assertIn("#if os(iOS) && canImport(ActivityKit)", ATTRIBUTES)
        self.assertIn("#if os(iOS) && canImport(ActivityKit) && canImport(WidgetKit)", WIDGET)
        self.assertIn("import WidgetKit", WIDGET)
        self.assertIn("#endif", WIDGET)

    def test_every_refusal_is_explained_once(self) -> None:
        # Three distinct reasons, each one line, each written through `ClientLog` so it lands in
        # Settings → View log *and* in `log stream`.
        self.assertIn("Live Activities need iOS 16.2 or later", COORDINATOR)
        self.assertIn("Live Activities are turned off for Dunebot in Settings", COORDINATOR)
        self.assertIn("the system refused the request", COORDINATOR)
        self.assertIn("ClientLog.shared.record(", COORDINATOR)
        self.assertIn('category: "live-activity"', COORDINATOR)
        self.assertIn("logged.insert(reason).inserted", COORDINATOR)

    def test_it_does_not_print(self) -> None:
        # `ClientLog.record` already mirrors to `os.Logger`; a `print` is a second, unread line.
        self.assertNotIn("print(", COORDINATOR)

    def test_another_platform_gets_a_silent_stub(self) -> None:
        stub = COORDINATOR[COORDINATOR.index("#else"):]
        self.assertIn("final class LiveActivityCoordinator: ObservableObject", stub)
        self.assertIn("func retireLeftovers()", stub)
        self.assertIn("not available on this platform", stub)


class TheExtensionIsItsOwnBundle(unittest.TestCase):
    # Asserted against project.yml, which is what XcodeGen generates the plist from — the generated
    # file is gitignored, so a fresh worktree (and CI) has no plist to read.
    def test_it_declares_the_widgetkit_extension_point(self) -> None:
        self.assertIn("com.apple.widgetkit-extension", PROJECT)
        self.assertIn("DuneLiveActivity:", PROJECT)
        self.assertIn("type: app-extension", PROJECT)
        if PLIST:
            self.assertIn("com.apple.widgetkit-extension", PLIST)

    def test_it_shares_no_app_group(self) -> None:
        # Prefer attributes only. A group would mean an entitlement, a provisioning profile that
        # carries it, and a second place for state to live — and on this project's signing it does
        # not provision at all (which is why the share sheet was removed).
        self.assertEqual(list(EXT.glob("*.entitlements")), [])
        self.assertNotIn("application-groups", PROJECT)
        if PLIST:
            self.assertNotIn("application-groups", PLIST)

    def test_its_bundle_id_is_recorded_for_the_project_file(self) -> None:
        # An embedded extension's id must be prefixed by the app's (dev.dunebot.app.mobile), or the
        # build fails with "Embedded binary's bundle identifier is not prefixed with the parent app's".
        self.assertIn("dev.dunebot.app.mobile.liveActivity", PROJECT)
        self.assertNotIn("dev.dunebot.app.LiveActivity", PROJECT)


class TheIslandStaysSmall(unittest.TestCase):
    """Compact slots report their size; the island widens to whatever comes back."""

    def test_no_compact_slot_proposes_a_width(self) -> None:
        # These three slots are the only places that can ask for the pill's width, so none of them
        # may contain something that stretches: a `Spacer` or an infinite frame here is the whole
        # 323 pt pill, and the content that hugs the leading edge of it is what the owner saw.
        for name in ("compactLeading", "compactTrailing", "minimal"):
            content = compact(name)
            for forbidden in ("Spacer", "maxWidth", "GeometryReader",
                              "frame(width:", "frame(minWidth:", "frame(idealWidth:"):
                self.assertNotIn(forbidden, content, f"{name} proposes a width: {forbidden}")

    def test_no_compact_slot_draws_a_live_timer(self) -> None:
        # The finding behind the 323 pt pill: a bare live timer cannot be pinned, because it must be
        # able to render any elapsed value. The island and the Lock Screen use one again (HQ's
        # ticking clock) only with a hidden widest-digits twin setting the width; the compact
        # slots stay words and sizes with no timer at all.
        for name in ("compactLeading", "compactTrailing", "minimal"):
            content = compact(name)
            self.assertNotIn("DuneTurnLiveTimer", content, f"{name} grew a live timer")
            self.assertNotIn("timerInterval", content, f"{name} grew a live timer")
        timer = piece("private struct DuneTurnLiveTimer: View")
        self.assertIn("Text(timerInterval: startedAt...DuneTurnTimerSpan.end(", timer)
        self.assertIn(".hidden()", timer)
        self.assertNotIn("Spacer", timer)
        # The finished duration is words, the formatter shared with the running card's fallback.
        elapsed = piece("private enum DuneTurnElapsed")
        self.assertIn("String(format:", elapsed)
        self.assertIn("static func total(from start: Date, to end: Date)", elapsed)
        self.assertIn('return "\(whole) s"', elapsed)

    def test_every_compact_view_pins_its_intrinsic_size(self) -> None:
        # `.fixedSize()` is the modifier that stops a `Text` filling the island's proposal — and it
        # belongs on the *region's* outermost view, not only inside the piece it draws: a `Group`
        # with a branch is not a size, and a slot cannot see through one.
        self.assertIn(".fixedSize()", compact("minimal"))
        self.assertIn(".fixedSize()", compact("compactTrailing"))
        self.assertIn(".fixedSize()", compact("compactLeading"))
        lead = piece("private struct DuneTurnCompactLead: View")
        self.assertIn(".fixedSize()", lead)
        self.assertNotIn("Spacer", lead)
        label = piece("private struct DuneTurnElapsedLabel: View")
        self.assertIn(".fixedSize(horizontal: true, vertical: false)", label)
        self.assertIn(".monospacedDigit()", label)

    def test_compact_leading_names_the_bot(self) -> None:
        # A glance has to answer "which bot"; the screenshot answered nothing.
        self.assertIn("DuneTurnCompactLead(", compact("compactLeading"))
        self.assertIn("botName", compact("compactLeading"))
        lead = piece("private struct DuneTurnCompactLead: View")
        self.assertIn("DuneTurnNames.compact(botName)", lead)

    def test_the_name_is_short_before_it_is_drawn(self) -> None:
        # Truncating in code, not with `lineLimit`: a `Text` still reports the whole string's width
        # to the layout before it truncates what it draws, which is how the pill got wide.
        names = piece("private enum DuneTurnNames")
        self.assertIn("static let compactLimit = 8", names)
        self.assertIn("prefix(compactLimit)", names)
        self.assertIn('"\u2026"', names)
        self.assertIn("whereSeparator: \\.isWhitespace", names)

    def test_compact_trailing_is_the_status_word_and_nothing_else(self) -> None:
        # The trailing slot holds one word and nothing that can grow: no name, no snippet, no stack
        # that could take the proposal — and no number, because the word is what he asked to read
        # without expanding the pill.
        content = compact("compactTrailing")
        self.assertIn("DuneTurnWord(phase: context.state.phase)", content)
        self.assertNotIn("botName", content)
        self.assertNotIn("replySnippet", content)
        self.assertNotIn("HStack", content)
        self.assertNotIn("VStack", content)

    def test_the_expanded_island_cannot_stretch_either(self) -> None:
        # The expanded island is the system's to size, but a spacer or an infinite frame in it is
        # still a view whose only job is to take room the card does not need.
        island = WIDGET[WIDGET.index("} dynamicIsland:"):WIDGET.index("// MARK: - Pieces")]
        self.assertNotIn("Spacer", island)
        self.assertNotIn("maxWidth", code(island))

    def test_the_bot_face_is_drawn_in_every_island_presentation(self) -> None:
        # The owner's report: the Live Activity showed no bot avatars. The card and the expanded
        # island already drew one; the compact pill and the minimal slot drew a generic glyph, which
        # is the surface he sees without expanding. Every presentation now goes through the same
        # `DuneTurnAvatar`, which falls back to the phase's mark only for a bot with no face.
        self.assertIn("DuneTurnCompactLead(", compact("compactLeading"))
        self.assertIn("face: context.state.face ?? context.attributes.face",
                      compact("compactLeading"))
        self.assertIn("DuneTurnAvatar(", compact("minimal"))
        self.assertIn("DuneTurnAvatar(", region("leading"))
        lead = piece("private struct DuneTurnCompactLead: View")
        self.assertIn("DuneTurnAvatar(state: state, face: face", lead)
        self.assertNotIn("DuneTurnMark(phase: phase, size: 13)", lead)

    def test_the_face_travels_in_the_state_and_the_card_prefers_it(self) -> None:
        # Attributes are immutable after `request`, and the app keeps one card across turns — so a
        # face stamped only there could never reach an adopted card. The state carries it too.
        self.assertIn("public var face: Face?", ATTRIBUTES)
        self.assertRegex(ATTRIBUTES,
                         r"case phase, startedAt, finishedAt, replySnippet, requestSnippet, "
                         r"taskStep, taskTotal,\s+step, recent, steps, botState, face")
        self.assertIn("context.state.face ?? context.attributes.face", WIDGET)

    def test_the_coordinator_restates_the_face_on_updates(self) -> None:
        # begin (request), progress (each step), and finish (the done card) all send the face, so an
        # avatar that loads after the card was requested still reaches it.
        self.assertGreaterEqual(COORDINATOR.count("face: face(for:"), 3)

    def test_the_expanded_island_balances_its_content(self) -> None:
        # Left: the mark. Centre: the bot and the step. Trailing: the elapsed number. Bottom: the
        # reply, once there is one. Three pieces of content, one at each edge, and nothing that
        # asks the island to be wider than the three of them.
        self.assertIn("DuneTurnExpandedCenter(state: context.state", region("center"))
        self.assertIn("DuneTurnElapsedLabel(state: context.state, tone: .island)", region("trailing"))
        for name in ("leading", "center", "trailing"):
            self.assertNotIn("Spacer", region(name))
            self.assertNotIn("maxWidth", region(name))


class TheLiveTrailShowsTheToolCalls(unittest.TestCase):
    """HQ's shape for a working card: the call running now, the two before it and how many ran."""

    def test_the_state_carries_the_trail_tolerantly(self) -> None:
        self.assertIn("public var recent: [String]", ATTRIBUTES)
        self.assertIn("public var steps: Int", ATTRIBUTES)
        self.assertIn("public static let recentLimit = 2", ATTRIBUTES)
        init = ATTRIBUTES[ATTRIBUTES.index("public init(phase: Phase"):ATTRIBUTES.index("// Decoded by hand")]
        self.assertIn("recent: [String] = []", init)
        self.assertIn("steps: Int = 0", init)
        self.assertIn("self.recent = Self.trimmedRecent(recent)", init)
        self.assertIn("self.steps = max(0, steps)", init)
        decoder = ATTRIBUTES[ATTRIBUTES.index("public init(from decoder: Decoder) throws"):]
        decoder = decoder[:decoder.index("/// What the card calls a bot")]
        self.assertIn("forKey: .recent", decoder)
        self.assertIn("forKey: .steps", decoder)

    def test_the_trail_moves_the_running_call_into_recent(self) -> None:
        trail = ATTRIBUTES[ATTRIBUTES.index("public struct DuneStepTrail"):ATTRIBUTES.index("public struct DuneTurnAttributes")]
        self.assertIn("public mutating func follow(_ words: String?)", trail)
        self.assertIn("recent.insert(old, at: 0)", trail)
        self.assertIn("if next != nil { steps += 1 }", trail)
        self.assertIn("public func settled() -> DuneStepTrail", trail)
        self.assertIn("String(line.prefix(wordsLimit - 1))", trail)
        self.assertIn("public static func running(_ words: String) -> String", trail)

    def test_the_coordinator_follows_the_real_tool_phrases(self) -> None:
        step = body("private func stepLine()", COORDINATOR)
        self.assertIn("DuneStepTrail.running(tool.phrase)", step)
        helper = body("private func runningStepWords()", COORDINATOR)
        self.assertIn("tool.phrase", helper)
        begin = body("private func begin(turn: LiveTurnActivity)")
        self.assertIn("trail = DuneStepTrail()", begin)
        self.assertIn("trail.follow(runningStepWords())", begin)
        self.assertIn("recent: trail.recent,", begin)
        self.assertIn("steps: trail.steps,", begin)
        progress = body("private func progress()")
        self.assertIn("trail.follow(runningStepWords())", progress)
        self.assertIn("trail.follow(nil)", progress)
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("let settled = trail.settled()", finish)
        self.assertIn("recent: settled.recent,", finish)
        self.assertIn("steps: settled.steps,", finish)

    def test_both_card_and_expanded_island_draw_the_trail_and_count(self) -> None:
        card = piece("private struct DuneTurnLockScreen: View")
        self.assertIn("DuneTurnTrail(state: state, tone: .card)", card)
        self.assertIn("DuneTurnTrail(state: context.state, tone: .island)", region("bottom"))
        trail = piece("private struct DuneTurnTrail: View")
        self.assertIn("DuneStepTrail.finished(words)", trail)
        self.assertIn("DuneStepTrail.count(state.steps)", trail)
        self.assertIn('Image(systemName: "checkmark")', trail)
        status = piece("private struct DuneTurnCardStatus: View")
        self.assertIn("state.stepsText", status)
        self.assertIn('Text("· \\(count)")', status)

    def test_the_running_timer_ticks_but_never_in_a_compact_slot(self) -> None:
        label = piece("private struct DuneTurnElapsedLabel: View")
        self.assertIn("DuneTurnLiveTimer(startedAt: state.startedAt, tone: tone)", label)
        timer = piece("private struct DuneTurnLiveTimer: View")
        self.assertIn("DuneTurnTimerSpan.widest(startedAt: startedAt, now: now)", timer)
        self.assertIn("Text(timerInterval: startedAt...DuneTurnTimerSpan.end(", timer)
        self.assertIn(".hidden()", timer)
        for name in ("compactLeading", "compactTrailing", "minimal"):
            self.assertNotIn("timerInterval", compact(name))
            self.assertNotIn("DuneTurnLiveTimer", compact(name))
        elapsed = piece("private enum DuneTurnElapsed")
        self.assertIn("static func total(from start: Date, to end: Date)", elapsed)
        self.assertIn('return "\\(minutes) min"', elapsed)


class TheReplyHasItsOwnField(unittest.TestCase):
    def test_the_state_carries_the_snippet(self) -> None:
        self.assertIn("public var replySnippet: String", ATTRIBUTES)
        self.assertIn("public static let snippetLimit = 120", ATTRIBUTES)

    def test_the_type_enforces_the_cap_and_the_single_line(self) -> None:
        # One place decides what a card may show: the field's own initialiser. A view-side cap would
        # be a second rule that drifts, and the state travels to *two* processes.
        init = ATTRIBUTES[ATTRIBUTES.index("public init(phase: Phase"):ATTRIBUTES.index("// Decoded by hand")]
        self.assertIn('replySnippet: String = ""', init)
        self.assertIn("self.replySnippet = Self.clipped(replySnippet)", init)
        clip = body("public static func clipped", ATTRIBUTES)
        # Splitting on whitespace and re-joining is what strips the newlines a markdown reply is
        # full of, and what folds a code block's indentation.
        self.assertIn("whereSeparator: \\.isWhitespace", clip)
        self.assertIn('joined(separator: " ")', clip)
        self.assertIn("prefix(snippetLimit)", clip)

    def test_an_activity_from_the_previous_build_still_decodes(self) -> None:
        # 0.1.618 requested cards with no `replySnippet` key. A synthesised decoder would throw and
        # drop a card the owner is looking at; a missing key is an empty snippet.
        self.assertIn("decodeIfPresent(String.self, forKey: .replySnippet)", ATTRIBUTES)

    def test_the_card_draws_it_only_when_there_is_one(self) -> None:
        snippet = piece("private struct DuneTurnSnippet: View")
        self.assertIn("state.replySnippet", snippet)
        self.assertIn("phase == .done", snippet)
        self.assertIn("lineLimit(2)", snippet)
        self.assertIn("truncationMode(.tail)", snippet)
        # Nothing is invented when the string is empty: no placeholder line.
        self.assertNotIn("Working", snippet)

    def test_both_surfaces_show_it(self) -> None:
        self.assertIn("DuneTurnSnippet(state: context.state, tone: .island)",
                      region("bottom"))
        self.assertIn("DuneTurnSnippet(state: state, tone: .card)",
                      piece("private struct DuneTurnLockScreen: View"))


class TheCoordinatorHandsTheReplyOver(unittest.TestCase):
    def test_the_snippet_is_passed_when_the_card_finishes(self) -> None:
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("replySnippet: finalSnippet", finish)
        # Handed to the same end that carries the terminal state, and before it: the snippet is
        # built from the stream the model has already cleared, so it has to be read here.
        self.assertLess(finish.index("let finalSnippet = replySnippet(for: done)"),
                        finish.index("await card.end(content, dismissalPolicy: .default)"))

    def test_the_reply_is_read_while_it_streams(self) -> None:
        # `finish` runs after the model has emptied `streamingText`, so the words have to be copied
        # as they arrive or the card has nothing to show.
        self.assertIn("model.liveTurn.$streamingText", COORDINATOR)
        self.assertIn("replyTail", COORDINATOR)
        self.assertIn("String(text.suffix(Self.replyTailLimit))", COORDINATOR)

    def test_it_never_invents_a_sentence(self) -> None:
        helper = body("private func replySnippet(for done: CompletedLiveTurn? = nil)")
        self.assertIn('return ""', helper)
        # The only two sources: the streamed tail, and the transcript's last assistant row.
        self.assertIn("if !replyTail.isEmpty { return replyTail }", helper)
        self.assertIn("done?.text", helper)
        self.assertIn("$0.role == .assistant", helper)
        self.assertNotIn("Replied", helper)

    def test_the_name_is_short_before_it_is_drawn_here_too(self) -> None:
        # The island's own shortening is a display rule; the coordinator still sends the real name.
        self.assertIn("DuneTurnAttributes(botName: name", COORDINATOR)


class TheCardIsABlackPanelWithWordsOnIt(unittest.TestCase):
    """The owner-approved card: a fixed black panel, white ink, and words from the first frame.

    The card keeps the reference design — `.activityBackgroundTint(Color.black)` with white words —
    while the two regressions that once made it unreadable stay pinned: no `DuneTurnInk` paper
    palette, and no live `Text(_, style: .timer)` taking the row. The step line is drawn for every
    phase so the panel is never blank while the turn runs.
    """

    def test_the_working_card_draws_the_step_line(self) -> None:
        card = piece("private struct DuneTurnLockScreen: View")
        self.assertRegex(
            card,
            r"DuneTurnCardStatus\(state: state,\s+botName: botName,\s+isStale: isStale\)")
        # Unconditionally: nothing in the card's body branches on the phase, so the sentence saying
        # what the bot is doing is drawn from the first second of the turn, not only at `Done`.
        self.assertNotIn("phase == .done", card)
        self.assertNotIn("if state.", card)

    def test_the_step_line_keeps_its_height_and_its_width(self) -> None:
        status = piece("private struct DuneTurnStatusLine: View")
        # Vertical fixed size: the row can never be compressed to a height of nothing.
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", status)
        card = piece("private struct DuneTurnLockScreen: View")
        # …and the column of words outranks the trailing number for width.
        self.assertIn(".layoutPriority(1)", card)
        self.assertLess(card.index(".layoutPriority(1)"), card.index("Spacer(minLength: 8)"))

    def test_no_light_paper_ink(self) -> None:
        body = code(WIDGET)
        for gone in ("DuneTurnInk", "0xFAF9F5"):
            self.assertNotIn(gone, body, f"the card still paints {gone}")
        # The fixed black card is the approved background; nothing paints a light canvas under it.
        self.assertIn("activityBackgroundTint(Color.black)", body)
        self.assertNotIn("activityBackgroundTint(canvas)", body)
        # Amber survives only where it is an accent: the mark and the status symbol.
        self.assertIn("foregroundStyle(DuneTurnAccent.amber)", WIDGET)

    def test_the_expanded_island_says_what_the_bot_is_doing_too(self) -> None:
        center = piece("private struct DuneTurnExpandedCenter: View")
        self.assertIn("DuneTurnStatusLine(state: state,", center)
        self.assertIn("leadsWithWord: false", center)


class ItEndsWhenTheTurnTerminates(unittest.TestCase):
    """N03 supersedes the old never-end policy: terminal success, cancellation and failure end the
    card immediately; active approvals and transport failures never do."""

    def test_terminal_paths_end_with_default_retention(self) -> None:
        self.assertEqual(COORDINATOR.count("dismissalPolicy: .immediate"), 0)
        self.assertGreaterEqual(COORDINATOR.count("dismissalPolicy: .default"), 4,
                                "leftover reconcile, superseded card, request-race terminal, terminal end")
        self.assertIn("await card.end(content, dismissalPolicy: .default)", COORDINATOR)
        self.assertIn("await leftover.end(content, dismissalPolicy: .default)", COORDINATOR)
        self.assertIn("await requested.end(terminal, dismissalPolicy: .default)", COORDINATOR)

    def test_finish_ends_only_the_card_it_captured(self) -> None:
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("let id = card.id", finish)
        self.assertIn("guard let self, self.activity?.id != id else { return }", finish)
        self.assertIn("await card.end(content, dismissalPolicy: .default)", finish)
        self.assertIn("guard done.id == representedTurnID else { return }", finish)

    def test_the_stale_date_is_the_systems_own_ceiling(self) -> None:
        found = re.search(r"static let staleAfter: TimeInterval = ([0-9 *]+)", COORDINATOR)
        if found is None:
            self.fail("staleAfter is gone, so nothing bounds a dead card")
        expression = found.group(1).strip()
        # nosemgrep: python.lang.security.audit.eval-detected.eval-detected
        value = eval(expression, {"__builtins__": {}})
        self.assertGreater(value, 0)
        self.assertLessEqual(value, 5 * 60)

    def test_a_finished_card_is_retained_on_the_lock_screen(self) -> None:
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("ActivityContent(state: state, staleDate: nil)", finish)
        self.assertIn("dismissalPolicy: .default", finish)
        self.assertNotIn("dismissalPolicy: .immediate", COORDINATOR)

    def test_model_emits_terminal_only_from_authoritative_paths(self) -> None:
        for token in ("endLiveActivityTurn(.completed, replyText: finalText)",
                      "endLiveActivityTurn(.failed)", "endLiveActivityTurn(.cancelled)"):
            self.assertIn(token, APP_MODEL)
        reset = APP_MODEL[APP_MODEL.index("private func resetForBotSwitch() {"):]
        reset = reset[:reset.index("\n    }")]
        self.assertIn("liveActivityTurn = nil", reset)
        self.assertNotIn("endLiveActivityTurn", reset,
                         "selection reset clears silently; it must not claim a terminal outcome")

    def test_active_approval_and_quiet_stream_do_not_end(self) -> None:
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        for forbidden in ("pendingRequests", "hasPendingRequests"):
            self.assertNotIn(forbidden, finish)
        self.assertIn("hasPendingRequests ? .needsYou : .working", COORDINATOR)

    def test_no_scene_or_background_path_touches_the_card(self) -> None:
        text = code(COORDINATOR)
        for forbidden in ("scenePhase", "didEnterBackground", "willResignActive",
                          "didBecomeActive", "onDisappear", "reconnect", "suspend"):
            self.assertNotIn(forbidden, text, f"the card is touched on {forbidden}")

    def test_the_shell_only_ever_attaches_it(self) -> None:
        self.assertEqual(re.findall(r"liveActivity\.\w+", SHELL), ["liveActivity.attach"])

    def test_a_turn_that_never_started_never_creates_one(self) -> None:
        self.assertIn("guard ActivityAuthorizationInfo().areActivitiesEnabled else", COORDINATOR)
        self.assertIn("note(\"no card: Live Activities are turned off for Dunebot in Settings\")", COORDINATOR)
        self.assertEqual(COORDINATOR.count("Activity.request("), 1)


class TheCardAlwaysSaysWhatItIsDoing(unittest.TestCase):
    """The card that was a pale tint and no words: the state had nothing in it to draw.

    Everything the extension can print has to arrive in the activity the app hands the system —
    the widget is a second process with no bot list, no transcript and no stream, so a sentence
    written in the view is the same sentence for every turn, and a name captured once at `request`
    time is the only thing the card will ever say about *this* bot. The card therefore carries a
    `step` (what the bot is doing, in the app's own words), the coordinator pushes it when the turn
    moves, and both the initialiser and the decoder end at a neutral word — the floor that makes a
    blank capsule impossible, including for an activity requested by an older build.
    """

    def test_the_state_carries_the_step_and_its_cap(self) -> None:
        self.assertIn("public var step: String", ATTRIBUTES)
        self.assertIn("public static let stepLimit = 48", ATTRIBUTES)

    def test_the_state_pushed_at_start_is_never_empty(self) -> None:
        begin = body("private func begin(turn: LiveTurnActivity)")
        # Read before the request, and handed to it: the first frame iOS draws is this state, and a
        # turn whose first token is slow would otherwise be a wordless card for its whole run.
        self.assertIn("let startStep = normalisedStep(for: startPhase)", begin)
        self.assertLess(begin.index("let startStep"), begin.index("Activity.request("))
        # One state for every path — the request, the re-point of a live card, and the adoption of
        # one left by another process — so no branch can push a wordless frame.
        self.assertEqual(begin.count("step: startStep"), 1)
        self.assertIn("let content = ActivityContent(state: state,", begin)
        # …and the type cannot be handed an empty one: `stepLine` ends at the neutral word.
        init = ATTRIBUTES[ATTRIBUTES.index("public init(phase: Phase"):ATTRIBUTES.index("/// The step, flattened")]
        self.assertIn("self.step = Self.stepLine(step, phase: phase)", init)
        step_line = body("public static func stepLine", ATTRIBUTES)
        self.assertIn("guard !flat.isEmpty else { return Self.neutral(phase) }", step_line)
        self.assertIn("prefix(stepLimit)", step_line)

    def test_the_neutral_word_for_each_phase(self) -> None:
        # The floor under the step line is the phase word itself, so an old card with no `step`
        # says the same thing the pill does rather than a second vocabulary.
        neutral = body("public static func neutral", ATTRIBUTES)
        self.assertIn("word(phase)", neutral)
        words = body("public static func word", ATTRIBUTES)
        self.assertIn("case .working: return BotStateWord.working.label", words)
        self.assertIn("case .needsYou: return BotStateWord.waiting.label", words)
        self.assertIn("case .done: return BotStateWord.done.label", words)

    def test_an_older_card_gets_the_same_floor(self) -> None:
        # 0.1.638's activities have no `step` key. A missing key must decode to the neutral word,
        # not to a blank line and not to a thrown decoder that drops the card being looked at.
        decoder = ATTRIBUTES[ATTRIBUTES.index("public init(from decoder: Decoder) throws"):]
        decoder = decoder[:decoder.index("/// What the card calls a bot")]
        self.assertIn("decodeIfPresent(String.self, forKey: .step)", decoder)
        self.assertIn("phase: phase", decoder)
        self.assertIn("case phase, startedAt, finishedAt, replySnippet, requestSnippet, taskStep, taskTotal,",
                      ATTRIBUTES)
        self.assertIn("step, recent, steps, botState, face", ATTRIBUTES)

    def test_the_name_line_can_never_be_blank(self) -> None:
        # The name is the other half of "which bot": `Bot.displayName` always resolves, but the card
        # must not depend on that, because a blank name line is indistinguishable from no card.
        self.assertIn('public static let fallbackName = "Dunebot"', ATTRIBUTES)
        self.assertIn("self.botName = Self.displayName(botName)", ATTRIBUTES)
        display = body("public static func displayName", ATTRIBUTES)
        self.assertIn("return flat.isEmpty ? fallbackName : flat", display)

    def test_the_lock_screen_prints_the_step(self) -> None:
        # The complaint was the lock screen, so the layout that failed is the one pinned: the card
        # draws the card-status badge, and the badge is the state's step when there is one.
        card = piece("private struct DuneTurnLockScreen: View")
        self.assertRegex(card,
                         r"DuneTurnCardStatus\(state: state,\s+botName: botName,\s+isStale: isStale\)")
        card_status = piece("private struct DuneTurnCardStatus: View")
        self.assertIn("if !isStale, state.step != word {", card_status)
        self.assertIn(r'Text("· \(state.step)")', card_status)
        # The island's shared status line still draws the step in full, word first.
        self.assertIn("Text(line)", piece("private struct DuneTurnStatusLine: View"))
        status = piece("private struct DuneTurnStatusLine: View")
        self.assertIn("let step = state.step", status)
        # The word leads the line, the step follows it: "Needs you · Running read_file".
        self.assertIn(r'"\(word) · \(doing)"', status)
        self.assertIn('let doing = (step.isEmpty || step == word) ? "" : step', status)

    def test_the_end_state_has_words_with_or_without_a_reply(self) -> None:
        finish = body("private func finish(_ done: CompletedLiveTurn)")
        self.assertIn("step: Self.doneWords", finish)
        # The snippet stays the second line, and stays optional: a cancelled turn has no reply to
        # quote, so the card says "Finished" and the elapsed time rather than inventing words.
        self.assertIn("replySnippet: finalSnippet,", finish)
        # One spelling of the word: the coordinator asks the state for it rather than keeping a
        # literal that could drift from the pill's.
        self.assertIn("static var doneWords: String { DuneTurnAttributes.ContentState.word(.done) }",
                      COORDINATOR)
        self.assertNotIn('doneWords = "', COORDINATOR)

    def test_progress_is_pushed_while_the_turn_runs(self) -> None:
        # The path the feature was missing: `begin` wrote the state once and nothing refreshed it,
        # so the lock screen held the frame from `request` until the turn ended.
        attach = body("func attach(to model: AppModel")
        for source in ("model.liveToolStore.settledChanges", "model.liveTurn.$streamingText", "model.liveTurn.$reasoningText"):
            self.assertIn(source, attach)
        self.assertIn("self.progress()", attach)
        progress = body("private func progress()")
        self.assertIn("push(content, to: activity)", progress)
        self.assertIn("let phase = currentPhase()", progress)
        self.assertIn("phase: phase,", progress)
        # Normalised before it is compared, so a token that does not change the line is not an
        # update — otherwise a streaming reply costs one activity write per token.
        self.assertIn("let step = normalisedStep(for: phase)", progress)
        self.assertIn("guard newState != lastDesiredState else { return }", progress)
        self.assertIn("progressTask?.cancel()", progress)
        self.assertIn("Self.progressCoalesceNanoseconds", progress)

    def test_the_step_is_the_apps_own_vocabulary(self) -> None:
        # Same words every surface reads: the tracker's activity word, and the tool that is out.
        step = body("private func stepLine()")
        self.assertIn("model.liveTools.last(where: { $0.isRunning })", step)
        self.assertIn("model.activity(forBot: $0)", step)
        self.assertIn("model.streamingText", step)
        self.assertIn("return activity.label", step)
        self.assertIn("return BotAvatarActivity.waiting.label", step)
        # No second vocabulary survived on the card: these phrases used to be spelled here.
        for literal in ('"Thinking it through"', '"On your message"', '"Waiting on you"',
                        '"Stopped with an error"'):
            self.assertNotIn(literal, step)

    def test_the_widget_draws_the_type_the_coordinator_starts(self) -> None:
        # One attributes type in two processes: the widget's configuration and every `Activity<>`
        # the coordinator holds must name the same struct, and no second `ActivityAttributes`
        # conformance may exist anywhere in the tree to drift from it.
        conformances = [
            path for path in sorted(ROOT.glob("Apps/**/*.swift")) + sorted(ROOT.glob("Sources/**/*.swift"))
            if ": ActivityAttributes" in path.read_text(encoding="utf-8")
        ]
        self.assertEqual([path.name for path in conformances], ["DuneTurnAttributes.swift"])
        self.assertIn("ActivityConfiguration(for: DuneTurnAttributes.self)", WIDGET)
        self.assertEqual(set(re.findall(r"Activity<(\w+)>", COORDINATOR)), {"DuneTurnAttributes"})
        self.assertIn("DuneTurnAttributes(botName: name", COORDINATOR)


if __name__ == "__main__":
    unittest.main()


class TheExpandedIslandReadsAsOneLine(unittest.TestCase):
    """The owner: the name and the status "would look better side by side" — stacked, the shorter line
    hung off the name's left edge and read as misalignment rather than as a subtitle."""

    def test_name_and_status_share_a_line(self) -> None:
        center = piece("private struct DuneTurnExpandedCenter: View")
        body = center[center.index("var body"):]
        self.assertIn("HStack(alignment: .firstTextBaseline, spacing: 6)", body)
        self.assertNotIn("VStack(alignment: .leading, spacing: 1)", body,
                         "stacking the two lines is what looked misaligned")
        self.assertLess(body.index("Text(botName)"), body.index("DuneTurnStatusLine("),
                        "the name reads first, then what the bot is doing")

    def test_the_line_cannot_be_compressed_away(self) -> None:
        center = piece("private struct DuneTurnExpandedCenter: View")
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", center)
        self.assertIn(".layoutPriority(1)", center)


class TheIslandSaysOneWord(unittest.TestCase):
    """The owner: "add some text on the dynamic island like Working when a bot is working, Needs you
    when a bot has a question for me, and Finished for when a bot has finished a task" — one short
    status word, readable in the compact pill *without* expanding it.

    The word is a function of the phase and nothing else (`ContentState.word(_:)`), and all three
    layouts draw that function: the compact trailing slot, the expanded centre beside the name, and
    the Lock Screen status line. Three views writing three literals is how one turn comes to read
    "Done" on the card and "Finished" in the pill.

    `needsYou` is not a guess about a reply that ends in a question mark. It is a request sitting in
    `AppModel.pendingRequests` — the same array the approval sheet is drawn from — so the word only
    appears when the host is actually blocked on him.
    """

    def test_the_three_words_are_the_state_words(self) -> None:
        words = body("public static func word", ATTRIBUTES)
        found = dict(re.findall(r"case \.(\w+): return BotStateWord\.(\w+)\.label", words))
        self.assertEqual(found, {"working": "working", "needsYou": "waiting", "done": "done"})
        # Every phase has a word, so the switch cannot fall through to nothing when a fourth state
        # is ever added without one.
        self.assertEqual(len(re.findall(r"case \.\w+: return BotStateWord\.\w+\.label", words)), 3)

    def test_the_widget_never_spells_a_word_itself(self) -> None:
        # The three strings live in the attributes type. A literal in a view is the second
        # vocabulary, and the surfaces then disagree about the same turn.
        rendered = code(WIDGET)
        for phrase in ("Working", "Needs you", "Finished"):
            self.assertNotIn(f'"{phrase}"', rendered, f"the widget spells {phrase} itself")
        # …and every presentation asks for it by phase.
        self.assertGreaterEqual(rendered.count("DuneTurnAttributes.ContentState.word("), 3)
        self.assertIn("DuneTurnWord(phase: context.state.phase)", compact("compactTrailing"))
        self.assertIn("DuneTurnWord(phase: state.phase)",
                      piece("private struct DuneTurnExpandedCenter: View"))
        self.assertIn("DuneTurnAttributes.ContentState.word(state.phase)",
                      piece("private struct DuneTurnStatusLine: View"))

    def test_the_compact_pill_says_the_word_instead_of_the_clock(self) -> None:
        # The important one: the word has to be readable without expanding the pill, so it takes the
        # compact *trailing* slot and the number moves to the expanded trailing.
        trailing = compact("compactTrailing")
        self.assertIn("DuneTurnWord(phase: context.state.phase)", trailing)
        self.assertNotIn("Elapsed", trailing, "the timer still owns the compact slot")
        self.assertIn(".fixedSize()", trailing)
        # The leading slot keeps the mark and the bot's name.
        self.assertIn("DuneTurnCompactLead(", compact("compactLeading"))

    def test_the_timer_moved_rather_than_disappearing(self) -> None:
        # The elpased number is still drawn — in the expanded trailing, where the digits have room
        # to grow every minute without widening the pill.
        self.assertIn("DuneTurnElapsedLabel(state: context.state, tone: .island)",
                      region("trailing"))
        self.assertIn("DuneTurnElapsedLabel(state: state, tone: .card)",
                      piece("private struct DuneTurnLockScreen: View"))
        self.assertIn("DuneTurnElapsed.short(from: state.startedAt", WIDGET)
        # …and it is still not a live timer, which is what the compact slot could not pin.
        self.assertNotIn(".timer", code(WIDGET))

    def test_the_compact_pill_got_no_wider(self) -> None:
        # The word is shorter than the timer it replaced, and nothing in either compact slot may
        # propose a width: the island sizes itself from what the slots report.
        trailing = compact("compactTrailing")
        for forbidden in ("Spacer", "maxWidth", "GeometryReader", "frame(width:"):
            self.assertNotIn(forbidden, trailing, forbidden)
        # One word, one line, pinned: nothing that can take the island's proposal. The pill's width
        # is now two intrinsic texts and the margins — the timer that widened it to 82% of the
        # screen was the *live* one, and a live timer is nowhere in this feature.
        word = piece("private struct DuneTurnWord: View")
        self.assertIn(".font(.caption2)", word)
        self.assertIn(".lineLimit(1)", word)
        self.assertIn(".fixedSize()", word)

    def test_the_expanded_centre_reads_name_then_word_then_step(self) -> None:
        center = piece("private struct DuneTurnExpandedCenter: View")
        text = center[center.index("var body"):]
        self.assertIn("HStack(alignment: .firstTextBaseline, spacing: 6)", text)
        self.assertLess(text.index("Text(botName)"), text.index("DuneTurnWord("),
                        "the name reads first")
        self.assertLess(text.index("DuneTurnWord("), text.index("DuneTurnStatusLine("),
                        "then the word, then what it is doing")
        # The word is drawn beside the name, so the status line is asked for the step alone: one
        # row cannot say "Needs you" twice.
        self.assertIn("leadsWithWord: false", text)
        # …and a finished turn, whose step *is* the word, does not draw the line at all: the row
        # would otherwise read "Finished Finished".
        self.assertIn("if state.step != word {", text)
        # One line, still no new region and no spacer.
        self.assertNotIn("VStack", text)
        self.assertNotIn("Spacer", text)
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", center)

    def test_the_lock_screen_line_leads_with_the_word(self) -> None:
        status = piece("private struct DuneTurnStatusLine: View")
        self.assertIn("var leadsWithWord: Bool = true", status)
        self.assertIn('"\\(word) · \\(doing)"', status)
        # …and the step still follows it, so the card says "Needs you · Running read_file".
        self.assertIn("let doing = (step.isEmpty || step == word) ? \"\" : step", status)
        # Drawn for every phase: nothing in the card branches on it.
        card = piece("private struct DuneTurnLockScreen: View")
        self.assertNotIn("phase ==", card)
        self.assertRegex(card,
                         r"DuneTurnCardStatus\(state: state,\s+botName: botName,\s+isStale: isStale\)")
        # The card-status badge leads with the word and appends the step after it.
        card_status = piece("private struct DuneTurnCardStatus: View")
        self.assertLess(card_status.index("Text(word)"),
                        card_status.index(r'Text("· \(state.step)")'))

    def test_the_new_phase_travels_in_both_directions(self) -> None:
        # Encoding is the synthesised one, so the raw value *is* the wire form: `needsYou` has to be
        # a `String` case of the enum for `update` to hand the extension something it can decode.
        self.assertIn("public enum Phase: String, Codable, Hashable, Sendable", ATTRIBUTES)
        self.assertIn("case needsYou", body("public enum Phase: String, Codable, Hashable, Sendable",
                                            ATTRIBUTES))
        # Decoding is hand-written and goes through the tolerant mapper — the phase key is read as a
        # string, not as the enum, so an unknown value cannot throw and drop the card.
        decoder = ATTRIBUTES[ATTRIBUTES.index("public init(from decoder: Decoder) throws"):]
        decoder = decoder[:decoder.index("/// What the card calls a bot")]
        self.assertIn("decodeIfPresent(String.self, forKey: .phase)", decoder)
        self.assertIn("let phase = Self.phase(from: rawPhase)", decoder)
        self.assertNotIn("decode(Phase.self", decoder)

    def test_an_unknown_phase_decodes_as_working(self) -> None:
        # An activity written by an older build, or one a later build gives a fourth state, must
        # still draw: the card says "Working" rather than vanishing or throwing.
        mapper = body("public static func phase(from raw: String?)", ATTRIBUTES)
        self.assertIn("guard let raw, let phase = Phase(rawValue: raw) else { return .working }",
                      mapper)
        self.assertIn("return phase", mapper)
        # The same tolerance covers a missing key.
        self.assertIn("forKey: .phase", ATTRIBUTES)

    def test_the_word_comes_from_the_real_approval_signal(self) -> None:
        # The signal: `AppModel.pendingRequests` — published, and already scoped to the conversation
        # on screen by the model's own `.request` handler. It is the array `MobileApprovalSheet`
        # draws, so an entry is a run that cannot continue until he answers.
        self.assertIn("@Published public private(set) var pendingRequests: [ServerRequest] = []",
                      APP_MODEL)
        self.assertIn("public var hasPendingRequests: Bool { !pendingRequests.isEmpty }", APP_MODEL)
        phase = body("private func currentPhase()", COORDINATOR)
        self.assertIn("model.hasPendingRequests ? .needsYou : .working", phase)
        # Subscribed, or the card would never be told: its own sink, because `CombineLatest4` is as
        # wide as Combine goes.
        attach = body("func attach(to model: AppModel", COORDINATOR)
        self.assertIn("model.$pendingRequests", attach)
        pending = attach.split("model.$pendingRequests", 1)[1].split(".sink", 1)[0]
        self.assertIn(".receive(on: DispatchQueue.main)", pending)
        self.assertIn("self.progress()", attach)
        # Not invented from the text: no trailing-question-mark test, no reply sniffing.
        rendered = code(COORDINATOR)
        for forbidden in ('hasSuffix("?")', "contains(\"?\")", "endsWith", "replyTail.hasSuffix"):
            self.assertNotIn(forbidden, rendered, forbidden)
        phase_body = phase
        self.assertNotIn("streamingText", phase_body)
        self.assertNotIn("replyTail", phase_body)

    def test_the_step_says_what_he_is_being_asked_for(self) -> None:
        # Under the word, the step names the stop — and the stop's word is the state's own:
        # "Waiting for you", exactly what the roster badge says. The method is on the request
        # itself (`fixtures/approval.ndjson`), so nothing is guessed.
        step = body("private func stepLine()", COORDINATOR)
        self.assertIn("model.hasPendingRequests", step)
        self.assertIn("BotAvatarActivity.waiting.label", step)
        # The request outranks the pose: while the host waits, "Running read_file" is not what the
        # turn is doing.
        self.assertLess(step.index("model.hasPendingRequests"),
                        step.index("model.liveTools.last"))
        # …and a failed turn outranks even the waiting request.
        self.assertLess(step.index("activity == .blocked"),
                        step.index("model.hasPendingRequests"))

    def test_each_phase_has_its_own_glyph_and_none_is_an_error(self) -> None:
        mark = piece("private struct DuneTurnMark: View")
        symbols = dict(re.findall(r"case \.(\w+): return \"([^\"]+)\"", mark))
        self.assertEqual(symbols, {"working": "ellipsis.bubble",
                                   "needsYou": "questionmark.bubble",
                                   "done": "checkmark.circle"})
        # `needsYou` must read as attention, not failure: amber, and no red anywhere.
        self.assertIn(".foregroundStyle(DuneTurnAccent.amber)", mark)
        self.assertNotIn("Color.red", code(WIDGET))
        self.assertNotIn(".foregroundStyle(.red)", code(WIDGET))
        # The status line's symbol agrees with the mark.
        status = piece("private struct DuneTurnStatusLine: View")
        self.assertIn('case .needsYou: return "questionmark.circle.fill"', status)
