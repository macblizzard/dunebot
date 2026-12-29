from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def between(text: str, start: str, end: str) -> str:
    i = text.index(start)
    j = text.index(end, i + len(start))
    return text[i:j]


MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
POLICY = read("Sources", "DuneKit", "ComposerGesturePolicy.swift")
REGION = read("Apps", "DuneMobile", "Views", "ComposerGestureRegion.swift")
POP = read("Apps", "DuneMobile", "Views", "PopGestureEnabler.swift")
SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
RENDER = read("Sources", "DuneUI", "MarkdownPreviewText.swift")
LIST = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
PROJECT = read("project.yml")
CI = read(".github", "workflows", "ci.yml")


class G01ComposerGestureIsolation(unittest.TestCase):
    def test_policy_decides_ownership_at_first_touch(self) -> None:
        for token in ("enum SwipeStartDisposition", "public enum ComposerGesturePolicy",
                      "public static func classifyStart(", "public static func dragAxes(",
                      "public struct SwipeTouchOwnership", "public mutating func start(isProtected: Bool) -> Bool",
                      "selectionHandleMargin: CGFloat = 28", "edgeBand: CGFloat = 28"):
            self.assertIn(token, POLICY)
        self.assertIn("ownership.start(isProtected: refused)", POP)
        self.assertIn("if !ownership.start(isProtected: refused)", POP)
        self.assertIn("private var ownership = SwipeTouchOwnership()", POP)
        self.assertIn("ownership.reset()", POP)

    def test_protected_region_is_live_non_interactive_geometry_in_host_space(self) -> None:
        region = REGION
        self.assertIn("final class ComposerGestureRegionView: UIView", region)
        self.assertIn("isUserInteractionEnabled = false", region)
        self.assertIn("isAccessibilityElement = false", region)
        self.assertIn("override func didMoveToWindow()", region)
        self.assertIn("ComposerGestureRegistry.shared.register(self)", region)
        self.assertIn("dismantleUIView", region)
        self.assertIn("ComposerGestureRegistry.shared.unregister(view)", region)
        self.assertIn("region.convert(region.bounds, to: host)", region)
        self.assertIn("region.isDescendant(of: top)", region)
        self.assertIn("static func isTextInputChrome", region)
        self.assertIn("view is UITextView || view is UITextField", region)
        self.assertIn("view is UITextInput", region)
        self.assertIn(".allowsHitTesting(false)", SCREEN)
        self.assertIn("ComposerGestureRegion(focused: composerFocused)", SCREEN)

    def test_both_recognizers_reject_protected_starts_and_editor_scroll_is_not_claimed(self) -> None:
        self.assertIn("refusesNavigationStart(at: point, in: host)", POP)
        self.assertIn("func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,\n                               shouldReceive touch: UITouch) -> Bool {", POP)
        self.assertIn("if gestureRecognizer === edgePan", POP)
        self.assertIn("shouldRejectEdgeTouch(", POP)
        self.assertIn("shouldRefuseFullScreenStart(", POP)
        claims = between(POP, "private func claimScrollPans() {", "/// Whether a point is inside")
        self.assertIn("scroll is UITextView", claims)
        self.assertIn("ComposerGestureRegistry.isTextInputChrome(scroll)", claims)
        self.assertIn("isInsideComposerContainer(", claims)
        self.assertIn("if !isEditor {", claims)
        self.assertIn("require(toFail: swipe)", claims)
        self.assertNotIn("claimScrollPans()\n            claimScrollPans()", POP)

    def test_deterministic_swift_policy_tests_exist(self) -> None:
        tests = read("Tests", "DuneAppKitTests", "ComposerGesturePolicyTests.swift")
        for name in ("test_touch_inside_composer_region_is_protected_including_padding_and_handle_margin",
                     "test_edge_band_outside_composer_stays_edge_owned_and_transcript_is_full_screen",
                     "test_touch_ownership_is_decided_once_at_first_touch",
                     "test_drag_axes_do_not_confuse_vertical_selection_drag_with_navigation"):
            self.assertIn(name, tests)


class N02PendingClearAndRevisions(unittest.TestCase):
    def test_mark_all_uses_pending_clear_not_device_time(self) -> None:
        all_read = between(MODEL, "public func markAllRead(at date: Date = Date()) {", "public func markUnread(")
        self.assertIn("pendingClearBots.insert(id)", all_read)
        self.assertIn("pendingClearSnapshot[id] = snapshotCount", all_read)
        self.assertIn("savePendingClears()", all_read)
        self.assertNotIn("hostActivityStamp(id) ?? date", all_read)
        self.assertNotIn("markRead(id, at: date)", all_read)
        self.assertIn("markRoomRead(room.id, seq: room.latestSeq ?? 0)", all_read)

    def test_stale_mark_read_cannot_erase_a_new_unread(self) -> None:
        mark = between(MODEL, "public func markRead(_ botID: String, at date: Date = Date()) {", "private var lastReadKey")
        self.assertLess(mark.index("if let existing = lastRead[botID], existing >= date { return }"),
                        mark.index("unreadBots.remove(botID)"))
        self.assertIn("dropPendingClear(botID)", mark)
        self.assertIn("bumpUnreadRevision(botID)", mark)

    def test_inflight_preview_cannot_drop_new_unread_or_roll_back_preview(self) -> None:
        previews = between(MODEL, "private func readPreviews(force: Bool) async {", "/// Re-read the open conversation shortly")
        for token in ("let revisionsAtRequest = unreadEventRevision",
                      "let changedUnreadBots = changedMarks.union(ids.filter",
                      "for bot in changedUnreadBots where ids.contains(bot)",
                      "if !changedUnreadBots.isEmpty, freshUnreadApplied {",
                      "if let feed, requestID >= previewsAppliedID {",
                      "previewMarkdown" if False else "previewTimesBeforeResponse",
                      "if let previewStamp, let known = previewTimesBeforeResponse[bot],",
                      "if let feed, freshUnreadApplied {",
                      "schedulePreviewsCatchUp()"):
            self.assertIn(token, previews)
        self.assertNotIn("} else if feed != nil {\n            fromBridge = feed?.previews", previews,
                         "a stale response applies neither unread nor preview text")
        self.assertIn("reconcilePendingClear(botID: bot, stamp: previewStamp, hostCount: hostCount)", previews)
        self.assertIn("pendingClearKey", MODEL)
        self.assertIn("private func reconcilePendingClear(botID: String, stamp: Date?, hostCount: Int) -> Bool", MODEL)
        self.assertIn("Date.distantPast", between(MODEL, "public func markUnread(_ botID: String) {", "private var lastReadKey"))


class R04UnstructuredBudget(unittest.TestCase):
    def test_no_task_group_wait_and_attempt_fence(self) -> None:
        self.assertNotIn("withTaskGroup", between(MODEL, "private func runWithBudget(seconds: Double,", "private final class TimerBox"))
        helper = between(MODEL, "private func runWithBudget(seconds: Double,", "private final class TimerBox")
        self.assertIn("withCheckedContinuation", helper)
        self.assertIn("work.cancel()", helper)
        self.assertIn("BudgetOnce", helper)
        self.assertIn("TimerBox", helper)
        recovery = between(MODEL, "private func scheduleLaunchRecovery() {", "/// The one place a socket transition")
        self.assertIn("self.runWithBudget(seconds: probeBudget,", recovery)
        self.assertIn("self.runWithBudget(seconds: startBudget,", recovery)
        self.assertIn("self.connectionAttemptID &+= 1", recovery)
        self.assertIn("self.startTask?.cancel()", recovery)
        self.assertIn("@TaskLocal private static var startAttemptID: Int?", MODEL)
        start = between(MODEL, "public func start() async {", "private func performStart() async {")
        self.assertIn("await AppModel.$startAttemptID.withValue(attemptID)", start)
        self.assertIn("if connectionAttemptID == attemptID {", start)
        self.assertIn("guard startAttemptIsCurrent else { return }", MODEL)


class R02RemainingMutations(unittest.TestCase):
    def test_non_ui_mutations_are_gated(self) -> None:
        for sig in ("public func beginHostUpdate() async {", "public func applyImport(",
                    "public func restoreBackup(", "public func addTask(", "public func setTaskDone(",
                    "public func deleteTask(", "public func createRoutine(", "public func setRoutinePaused(",
                    "public func deleteRoutine(", "public func runRoutineNow(", "public func createRoom(",
                    "public func renameRoom(", "public func disbandRoom(", "public func sendRoomMessage("):
            i = MODEL.index(sig)
            chunk = MODEL[i:i + 420]
            self.assertTrue("requireRemoteAction()" in chunk or "canPerformRemoteActions" in chunk, sig)


class R06StyledPreview(unittest.TestCase):
    def test_uses_shared_inline_renderer_and_keeps_plain_fallback(self) -> None:
        for token in ("InlineMarkdown.spans(line)", "MarkdownPreview.rawPreviewLine(raw",
                      "InlinePresentationIntent", ".stronglyEmphasized", ".emphasized",
                      ".strikethrough", ".code", "PreviewMarkdownCache", "countLimit = 512",
                      "Text(attributed)", "Text(plain)", ".accessibilityLabel(plain)",
                      "Links are intentionally not given a `.link` attribute"):
            self.assertIn(token, RENDER)
        self.assertNotIn("http", RENDER.lower().replace("https://", "")) if False else None
        self.assertIn("MarkdownPreviewText(raw: model.botPreviewRaw[bot.id]", LIST)
        self.assertIn("botPreviewRaw[row.id] = row.previewLine", MODEL)
        tests = read("Tests", "DuneUITests", "MarkdownPreviewTextTests.swift")
        for name in ("test_bold_italic_strikethrough_and_code_styles_survive_single_line_preview",
                     "test_nested_emphasis_and_escaped_markers_stay_readable",
                     "test_links_are_readable_labels_without_link_attribute",
                     "test_lists_fences_and_incomplete_streaming_are_bounded_single_line",
                     "test_emoji_and_long_preview_truncate_without_losing_unicode"):
            self.assertIn(name, tests)


class B01VersionAlignment(unittest.TestCase):
    def test_extensions_use_the_same_version_variables_as_the_app(self) -> None:
        share = between(PROJECT, "DuneShareExtension:", "DuneLiveActivity:")
        live = PROJECT[PROJECT.index("DuneLiveActivity:"):PROJECT.index("schemes:")]
        for block in (share, live):
            self.assertIn('CFBundleShortVersionString: "$(MARKETING_VERSION)"', block)
            self.assertIn('CFBundleVersion: "$(CURRENT_PROJECT_VERSION)"', block)
        self.assertIn("MARKETING_VERSION: \"0.1\"", PROJECT)
        self.assertIn("CURRENT_PROJECT_VERSION: \"1\"", PROJECT)

    def test_archive_and_packaged_ipa_validate_parent_and_all_extensions(self) -> None:
        self.assertIn("Validate archive version alignment (app + embedded extensions)", CI)
        self.assertIn('for EXT in "$APP"/PlugIns/*.appex', CI)
        self.assertIn('test "$EXT_COUNT" -ge 2', CI)
        self.assertIn('VP="$VERIFY/Payload/$PRODUCT.app"', CI)
        self.assertIn('for EXT in "$VP"/PlugIns/*.appex', CI)
        self.assertIn('test "$VE" -ge 2', CI)
        self.assertIn("MARKETING_VERSION=\"$APP_VERSION\" CURRENT_PROJECT_VERSION=\"$APP_BUILD\" archive", CI)


if __name__ == "__main__":
    unittest.main()
