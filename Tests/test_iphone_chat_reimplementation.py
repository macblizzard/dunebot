"""Source and contract guards for the fresh 0.1.834 iPhone chat presentation.

The UI cannot be compiled on the Linux guard runner, so these pin the structural contracts the
Swift model tests exercise and that the active screen actually uses the new presentation rather
than the old row-slicing path.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


MODEL = read("Sources/DuneKit/ChatRowLayout.swift")
POLICY = read("Sources/DuneKit/ChatTranscriptPolicy.swift")
ROWMODEL = read("Apps/DuneMobile/Chat/ChatRowModel.swift")
ROWVIEW = read("Apps/DuneMobile/Chat/ChatRowView.swift")
TABLE = read("Apps/DuneMobile/Chat/ChatTranscriptController.swift")
PRESENTATION = read("Apps/DuneMobile/Chat/ChatPresentation.swift")
TEXT = read("Apps/DuneMobile/Chat/ChatTextLayout.swift")
SCREEN = read("Apps/DuneMobile/Views/ConversationScreen.swift")
SWIFT_TESTS = read("Tests/DuneKitTests/ChatReimplementationTests.swift")


class TheNewPresentationIsActive(unittest.TestCase):
    def test_the_active_screen_uses_the_new_controller_row_model_and_chrome(self) -> None:
        for text in ("ChatTranscriptHost(rows: chatTableRows",
                     "ChatRowModelBuilder.build(transcriptRows: grouped",
                     "ChatHeaderChrome {",
                     "ChatComposerChrome(onHeightChange:",
                     "ChatJumpBand {"):
            self.assertIn(text, SCREEN, text)
        # The old self-sizing row composition and metadata row are not what the screen draws.
        self.assertNotIn("TranscriptTableHost(", SCREEN)
        self.assertNotIn("MobileTranscriptRow(", SCREEN)
        self.assertNotIn("TranscriptTableRow(", SCREEN)

    def test_the_header_and_composer_carry_soft_material_fades(self) -> None:
        for text in ("final class ChatFadeUIView", "UIBlurEffect(style: .systemThinMaterial)",
                     "blurHost.layer.mask = blurMask", "UIAccessibility.isReduceTransparencyEnabled",
                     "feather: CGFloat = ChatLayout.topFadeFeather",
                     "ChatHeaderChrome", "ChatComposerChrome", "ChatFadeBackdrop"):
            self.assertIn(text, PRESENTATION, text)
        self.assertIn("ChatLayout.bottomFadeHeight", PRESENTATION)

    def test_the_composer_and_jump_button_have_clear_bounds(self) -> None:
        self.assertIn('accessibilityIdentifier("conversationScrollToBottom")', PRESENTATION)
        self.assertIn("ChatLayout.jumpBandHeight", PRESENTATION)
        self.assertIn("transcriptBottomInset", SCREEN)
        self.assertIn("ChatChromeGeometry.transcriptBottomInset", SCREEN)
        self.assertIn(".padding(.bottom, composerHeight + 2)", SCREEN)
        self.assertNotIn("padding(.bottom, composerHeight + 12)", SCREEN)


class RunGroupingAndGapsArePinned(unittest.TestCase):
    def test_the_gap_constants_and_run_break(self) -> None:
        for pattern in (r"runGap: CGFloat = 4",
                        r"speakerChangeGap: CGFloat = 14",
                        r"turnGap: CGFloat = 6",
                        r"runBreakInterval: TimeInterval = 300",
                        r"bubblePaddingH: CGFloat = 14",
                        r"bubblePaddingV: CGFloat = 8",
                        r"bubbleRadius: CGFloat = 18"):
            self.assertRegex(MODEL, pattern)
        self.assertIn("public static func applyRunsAndGaps", MODEL)
        self.assertIn("public static func canJoin", MODEL)
        self.assertIn("!previous.hasReaction, !next.hasReaction", MODEL)
        self.assertIn("previous.breaksRun", MODEL)
        self.assertIn("delta <= ChatLayout.runBreakInterval", MODEL)

    def test_joined_corners_follow_the_run(self) -> None:
        body = MODEL.split("public static func run(continuesPrevious:", 1)[1].split("}", 1)[0]
        self.assertIn("topLeading: continuesPrevious ? joined", body)
        self.assertIn("bottomTrailing: continuesNext ? joined", body)


class InBubbleTimestampReservation(unittest.TestCase):
    def test_timestamp_insets_and_reserved_band(self) -> None:
        self.assertRegex(MODEL, r"timestampTrailing: CGFloat = 12")
        self.assertRegex(MODEL, r"timestampBottom: CGFloat = 7")
        bubble = MODEL.split("public static func bubble(contentSize:", 1)[1]
        self.assertIn("timestampSize.width + ChatLayout.timestampTrailing", bubble)
        self.assertIn("timestampY = ChatLayout.bubblePaddingV + contentHeight\n"
                      "                + ChatLayout.timestampContentGap", bubble)
        self.assertIn("bubbleHeight = timestampY + timestampSize.height + ChatLayout.timestampBottom", bubble)
        self.assertIn("x: bubbleWidth - ChatLayout.timestampTrailing - timestampSize.width", bubble)

    def test_the_row_view_draws_the_stamp_inside_the_bubble(self) -> None:
        self.assertIn("if let stampFrame, let at = entry.at", ROWVIEW)
        self.assertIn("Text(MessageTime.label(for: at))", ROWVIEW)
        self.assertIn("offset(x: stampFrame.x, y: stampFrame.y)", ROWVIEW)
        self.assertNotIn("metadataRow", ROWVIEW)
        self.assertIn("timestampFrame: base.timestampFrame", ROWMODEL)


class FixedMeasuredHeightsAndTextKit(unittest.TestCase):
    def test_table_uses_precomputed_fixed_heights_with_no_self_sizing(self) -> None:
        self.assertIn("table.estimatedRowHeight = 0", TABLE)
        self.assertIn("table.rowHeight = 0", TABLE)
        self.assertIn("func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat", TABLE)
        self.assertIn("heightTable[row.id] ?? row.height", TABLE)
        for forbidden in ("UIHostingConfiguration", "systemLayoutSizeFitting", "fittingHeight",
                          "TranscriptRowHeightKey", "onPreferenceChange(TranscriptRowHeightKey",
                          "sizeThatFits("):
            self.assertNotIn(forbidden, TABLE, forbidden)

    def test_textkit_is_the_shared_drawing_contract(self) -> None:
        for text in ("NSLayoutManager()", "NSTextContainer(size:", "ensureLayout(for: container)",
                     "usedRect(for: container)", "ceil(used.height)"):
            self.assertIn(text, TEXT, text)
        self.assertIn("ChatRowTextMetrics.measureMarkdown", ROWMODEL)

    def test_row_height_includes_the_gap_once(self) -> None:
        self.assertIn("height: ceil(gap + bubble.size.height)", MODEL)
        self.assertIn("height: ceil(max(0, gap) + visual)", MODEL)


class AnchorCardGrowthAndStreamingFollow(unittest.TestCase):
    def test_anchor_capture_restore_and_prepend(self) -> None:
        for text in ("public static func capture(rows: [ChatRowHeight],",
                     "public static func restore(_ anchor: ChatAnchor?,",
                     "public enum ChatRowDiff",
                     "case prepended(count: Int)",
                     "ChatTranscriptAnchorKeeper.restore(",
                     "captureAnchor()",
                     "restore(anchor)"):
            self.assertIn(text, POLICY + TABLE, text)

    def test_card_growth_updates_only_that_height_and_holds_anchor(self) -> None:
        self.assertIn("public mutating func updateHeight(rowID: String, to height: CGFloat)", POLICY)
        self.assertIn("ChatCardMetrics.height(for: state", ROWMODEL)
        self.assertIn("onCardState(rowID, state)", ROWVIEW)
        self.assertIn("updateHeightCache(newRows)", TABLE)
        self.assertIn("restore(anchor)", TABLE)
        self.assertIn("pendingRows", TABLE)

    def test_streaming_follow_coalesces_and_carries_live_growth(self) -> None:
        for text in ("public struct ChatStreamingFollower",
                     "case carry(offset: CGFloat, growth: CGFloat)",
                     "case follow(offset: CGFloat)",
                     "followInFlight",
                     "carryLiveEnd(growth:",
                     "followStreaming()"):
            self.assertIn(text, POLICY + TABLE + SCREEN, text)
        self.assertIn("guard !scrollController.isAtBottomNow else { return }", SCREEN)


class RegressionCoverageExistsInSwift(unittest.TestCase):
    def test_swift_tests_cover_every_requested_regression(self) -> None:
        for name in (
            "testSameSpeakerRunUsesJoinedCornersAndFourPointGap",
            "testSpeakerChangeUsesFourteenPointGap",
            "testRunBreaksAfterThreeHundredSecondsAndUsesOrdinaryTurnGap",
            "testTimestampIsInsideBubbleBottomTrailingWithExactInsetsAndReservedSpace",
            "testTranscriptBottomInsetClearsComposerHomeIndicatorAndJumpBand",
            "testJumpButtonSitsAboveComposerInItsOwnClearBandAndNeverOverlapsIt",
            "testFixedHeightTableMeasuresOnceAndOnlyInvalidatesChangedLayout",
            "testPrependHistoryRetainsTheVisibleRow",
            "testCardGrowthUpdatesOnlyThatRowAndHoldsTheAnchor",
            "testStreamingAtTheLiveEndCarriesGrowthWithoutRestartingGlide",
            "testStreamingDoesNotYankAReaderWhoScrolledAway",
        ):
            self.assertIn(f"func {name}()", SWIFT_TESTS, name)


class RepositoryHygiene(unittest.TestCase):
    def test_changelog_names_the_release(self) -> None:
        changelog = read("CHANGELOG.md")
        self.assertIn("## 0.1.834", changelog)
        before = changelog.split("## 0.1.834", 1)[0]
        self.assertEqual(before.strip(), "# Changelog")



if __name__ == "__main__":
    unittest.main()
