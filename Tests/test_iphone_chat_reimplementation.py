"""Source and contract guards for the fresh 0.1.838 iPhone chat presentation.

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
VIEW_TABLE = read("Apps/DuneMobile/Views/TranscriptTable.swift")
PRESENTATION = read("Apps/DuneMobile/Chat/ChatPresentation.swift")
TEXT = read("Apps/DuneMobile/Chat/ChatTextLayout.swift")
SCREEN = read("Apps/DuneMobile/Views/ConversationScreen.swift")
SWIFT_TESTS = read("Tests/DuneKitTests/ChatReimplementationTests.swift")
APP_MODEL = read("Sources/DuneAppKit/AppModel.swift")


class TheNewPresentationIsActive(unittest.TestCase):
    def test_the_active_screen_uses_the_new_controller_row_model_and_chrome(self) -> None:
        for text in ("ChatTranscriptHost(rows: chatTableRows",
                     "ChatRowModelBuilder.build(transcriptRows: grouped",
                     "ChatComposerChrome(onHeightChange:",
                     "ChatJumpBand {"):
            self.assertIn(text, SCREEN, text)
        header = SCREEN.split("private var floatingTop: some View", 1)[1].split("private var pill", 1)[0]
        self.assertNotIn("ChatHeaderChrome", header)
        self.assertNotIn("ChatFadeBackdrop", header)
        # The old self-sizing row composition and metadata row are not what the screen draws.
        self.assertNotIn("TranscriptTableHost(", SCREEN)
        self.assertNotIn("MobileTranscriptRow(", SCREEN)
        self.assertNotIn("TranscriptTableRow(", SCREEN)

    def test_exactly_one_top_fade_lives_in_the_table_stand_in(self) -> None:
        self.assertEqual(VIEW_TABLE.count("final class TranscriptEdgeStandIn: UIView"), 1)
        self.assertEqual(VIEW_TABLE.count("private let standIn = TranscriptEdgeStandIn()"), 1)
        self.assertEqual(TABLE.count("private let standIn = TranscriptEdgeStandIn()"), 1)
        self.assertIn("addSubview(standIn)", VIEW_TABLE)
        self.assertIn("addSubview(standIn)", TABLE)
        for forbidden in ("ChatFadeUIView", "ChatFadeBackdrop", "ChatHeaderChrome",
                          "CAGradientLayer", "UIVisualEffectView", "UIBlurEffect",
                          "topGlassHeight", "safeAreaInsets.top",
                          "frame(in: .global).minY", "ChatFadeEdge",
                          "topFadeFeather", "bottomFadeHeight", "bottomFadeStart",
                          "composerFadeHeight", "case bottom", "LinearGradient",
                          "+ 220", "-220"):
            self.assertNotIn(forbidden, PRESENTATION, forbidden)
        for text in ("ChatComposerChrome", "ChatJumpBand"):
            self.assertIn(text, PRESENTATION, text)

    def test_the_table_stand_in_carries_the_top_glass_material(self) -> None:
        for text in ("final class TranscriptEdgeStandIn: UIView",
                     "UIVisualEffectView(effect: UIBlurEffect(style: .systemThinMaterial))",
                     "blurHost.backgroundColor = .clear", "backgroundColor = .clear",
                     "blurMask.colors = [UIColor.black.cgColor, UIColor.black.cgColor,",
                     "blurMask.locations = [0, 0.42, 0.72, 1]",
                     "wash.locations = [0, 0.7, 1]",
                     "wash.isHidden = !solid",
                     "UIAccessibility.isDarkerSystemColorsEnabled",
                     "UIAccessibility.darkerSystemColorsStatusDidChangeNotification",
                     "page.withAlphaComponent(0.85)",
                     "resolvedColor(with: traitCollection)",
                     "blurHost.layer.mask = blurMask",
                     "UIAccessibility.isReduceTransparencyEnabled",
                     "UIAccessibility.reduceTransparencyStatusDidChangeNotification",
                     "traitCollectionDidChange", "blurHost.layer.mask = solid ? nil : blurMask"):
            self.assertIn(text, VIEW_TABLE, text)

    def test_the_table_fade_covers_status_bar_and_full_header_band(self) -> None:
        for source in (VIEW_TABLE, TABLE):
            self.assertIn("safeAreaInsets.top", source)
            self.assertIn("height: min(safeTop, bounds.height)", source)
            self.assertIn("let headerBand = min(bounds.height, safeTop + 92)", source)
            self.assertIn("standIn.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)", source)
            self.assertNotIn("topEdgeHeight", source)
            self.assertNotIn("+ safeTop, bounds.height", source)
            self.assertNotIn("edgeHost.bottomEdgeEffect.style", source)
            self.assertIn("edgeHost.bottomEdgeEffect.isHidden = true", source)
            self.assertIn("edgeHost.topEdgeEffect.isHidden = true", source)
            self.assertNotIn("bottomFade", source)

    def test_the_composer_has_no_fade_and_the_jump_band_is_transparent(self) -> None:
        composer = PRESENTATION.split("struct ChatComposerChrome", 1)[1].split("struct ChatJumpBand", 1)[0]
        self.assertNotIn("ChatFadeBackdrop", composer)
        self.assertNotIn("frame(height:", composer)
        self.assertIn("onHeightChange(geo.size.height)", composer)
        jump = PRESENTATION.split("struct ChatJumpBand", 1)[1]
        self.assertIn("Color.clear", jump)
        self.assertIn("ChatLayout.jumpBandHeight", jump)
        self.assertNotIn("LinearGradient", jump)
        self.assertNotIn("Tokens.canvas", jump)
        self.assertNotIn("bottomFade", jump)

    def test_the_layout_geometry_has_only_the_top_safe_area_band(self) -> None:
        self.assertIn("public static func topGlassBandHeight(safeTop: CGFloat)", MODEL)
        self.assertIn("max(0, safeTop)", MODEL)
        for forbidden in ("topFadeFeather", "bottomFadeHeight", "composerFadeHeight",
                          "topFadeHeight"):
            self.assertNotIn(forbidden, MODEL, forbidden)
        self.assertNotIn("bottomFade", TABLE + VIEW_TABLE + SCREEN + PRESENTATION)
        self.assertNotIn("bottomEdgeEffect.style", TABLE + VIEW_TABLE)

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
        self.assertIn("offset(x: stampFrame.x - bubbleFrame.x,\n                                y: stampFrame.y - bubbleFrame.y)", ROWVIEW)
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


class ExpandedMessageLayoutInvalidation(unittest.TestCase):
    def test_message_layout_fingerprint_tracks_expanded_body_state(self) -> None:
        fingerprints = [
            line for line in ROWMODEL.splitlines()
            if "let layoutFp = " in line and "|message|" in line
        ]
        self.assertEqual(len(fingerprints), 1, "expected one message layout fingerprint")
        self.assertIn("config.expandedBodies.contains(entry.id)", fingerprints[0])
        self.assertIn("config.collapsedCommentary.contains(entry.id)", fingerprints[0])


class TimestampMeasurementAndRenderingMatch(unittest.TestCase):
    def test_timestamp_measurement_font_matches_the_monospaced_draw_font(self) -> None:
        font = TEXT.split("static var timestampFont: UIFont {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("UIFont.monospacedSystemFont(ofSize: 10, weight: .regular)", font)
        self.assertNotIn("monospacedDigitSystemFont", font)

    def test_timestamp_is_single_line_fixed_size_before_its_trailing_frame(self) -> None:
        stamp = ROWVIEW.split("if let stampFrame, let at = entry.at", 1)[1]
        stamp = stamp.split(".allowsHitTesting(false)", 1)[0] + ".allowsHitTesting(false)"
        self.assertIn(".font(.system(size: 10, design: .monospaced))", stamp)
        self.assertIn(".lineLimit(1)", stamp)
        self.assertIn(".fixedSize(horizontal: true, vertical: true)", stamp)
        self.assertIn('accessibilityLabel("Sent \\(MessageTime.label(for: at))")', stamp)
        self.assertIn("alignment: .trailing", stamp)
        self.assertIn(".allowsHitTesting(false)", stamp)
        frame = stamp.index(".frame(width: stampFrame.width")
        self.assertLess(stamp.index(".lineLimit(1)"), frame)
        self.assertLess(stamp.index(".fixedSize(horizontal: true, vertical: true)"), frame)


class UserProseAndBubbleActionsShareTheMeasuredContract(unittest.TestCase):
    def test_user_prose_uses_the_measured_textkit_renderer(self) -> None:
        clamp = ROWVIEW.split("struct ChatClampedText: View", 1)[1].split("// MARK: - Tool card", 1)[0]
        self.assertEqual(
            clamp.count("MobileSelectableText(attributed: MobileProse.plain(text), allowsSelection: false)"),
            2,
            "user whole and expanded prose must draw through the exact measured TextKit renderer",
        )
        self.assertIn(
            "MobileSelectableText(attributed: MobileProse.plain(preview.text), allowsSelection: false)",
            clamp,
            "the owner's collapsed long preview must use the same TextKit attributes it was measured with",
        )
        self.assertIn("ChatRowTextMetrics.measurePlain(preview", ROWMODEL)
        self.assertIn('actionRow("Select"', ROWVIEW)
        self.assertIn('MobileSelectableText(attributed: MobileProse.plain(entry.text), allowsSelection: true)',
                      ROWVIEW)

    def test_assistant_preview_uses_the_measured_textkit_plain_path(self) -> None:
        clamp = ROWVIEW.split("struct ChatClampedText: View", 1)[1].split("// MARK: - Tool card", 1)[0]
        self.assertIn(
            "MobileSelectableText(attributed: MobileProse.plain(preview.text, color: Tokens.textMuted, size: TypeScale.chatBody), allowsSelection: false)",
            clamp,
            "the assistant's collapsed long preview must draw through the same measured TextKit plain path",
        )
        self.assertNotIn("Text(preview.text)", clamp)
        self.assertNotIn(".textSelection(.enabled)", clamp)
        assistant_prose = ROWMODEL.split("private static func assistantProseSize(", 1)[1].split("\n    }", 1)[0]
        self.assertIn(
            "ChatRowTextMetrics.measurePlain(preview, width: width)",
            assistant_prose,
            "the assistant preview's height must be measured with the same TextKit plain path it draws with",
        )
        bubble_doc = MODEL.split("public enum ChatBubbleGeometry", 1)[1].split("public static func bubble(", 1)[0]
        self.assertIn("preferred width", bubble_doc)
        self.assertNotIn("maximum content width", bubble_doc)
        self.assertIn('actionRow("Select"', ROWVIEW)

    def test_message_content_is_measured_at_the_preferred_width_used_to_draw_it(self) -> None:
        self.assertIn("public static func fittingContentSize(", MODEL)
        self.assertIn("measure: (CGFloat) -> ChatSize", MODEL)
        self.assertIn("ChatBubbleGeometry.fittingContentSize(", ROWMODEL)
        fit = MODEL.split("public static func fittingContentSize(", 1)[1].split("\n    }", 1)[0]
        self.assertIn("measure(maxContentWidth)", fit)
        self.assertIn("measure(preferredContentWidth)", fit)
        self.assertIn("timestampSize", fit)
        self.assertIn("contentFrame.width", fit)

    def test_one_bubble_sized_surface_carries_the_simultaneous_long_press(self) -> None:
        bubble = ROWVIEW.split("private func bubbleMessage(", 1)[1].split("private func unevenRounded(", 1)[0]
        self.assertNotIn(".onLongPressGesture", bubble)
        self.assertIn(".frame(width: bubbleFrame.width, height: bubbleFrame.height", bubble)
        self.assertIn(".simultaneousGesture(", bubble)
        self.assertIn("LongPressGesture(minimumDuration: 0.35)", bubble)
        self.assertIn("raiseActions(entry)", bubble)
        self.assertIn(".allowsHitTesting(false)", bubble)
        self.assertLess(bubble.index("bubbleContent(entry)"), bubble.index(".simultaneousGesture("))
        self.assertNotIn(".simultaneousGesture(", ROWVIEW.split("if let reaction {", 1)[1].split("private func unevenRounded", 1)[0])


class RegressionCoverageExistsInSwift(unittest.TestCase):
    def test_swift_tests_cover_every_requested_regression(self) -> None:
        for name in (
            "testSameSpeakerRunUsesJoinedCornersAndFourPointGap",
            "testSpeakerChangeUsesFourteenPointGap",
            "testRunBreaksAfterThreeHundredSecondsAndUsesOrdinaryTurnGap",
            "testTimestampIsInsideBubbleBottomTrailingWithExactInsetsAndReservedSpace",
            "testTranscriptBottomInsetClearsComposerHomeIndicatorAndJumpBand",
            "testTopGlassBandIsSafeAreaHeightAndEndsAtHeaderTop",
            "testJumpButtonSitsAboveComposerInItsOwnClearBandAndNeverOverlapsIt",
            "testFixedHeightTableMeasuresOnceAndOnlyInvalidatesChangedLayout",
            "testPrependHistoryRetainsTheVisibleRow",
            "testCardGrowthUpdatesOnlyThatRowAndHoldsTheAnchor",
            "testStreamingAtTheLiveEndCarriesGrowthWithoutRestartingGlide",
            "testStreamingDoesNotYankAReaderWhoScrolledAway",
            "testPreferredWidthPassRemeasuresAndReservesTheExtraWrappedLine",
            "testTimestampExpansionKeepsThePreferredWidthHeightConservative",
            "testMinimumBubbleWidthExpansionKeepsThePreferredWidthHeightConservative",
        ):
            self.assertIn(f"func {name}()", SWIFT_TESTS, name)


class RunningLiveToolsAreOnlyTheRunningOnes(unittest.TestCase):
    def test_the_model_exposes_only_running_live_tool_ids(self) -> None:
        self.assertIn(
            "public var runningLiveToolIDs: Set<String> { liveToolStore.runningRowIDs }",
            APP_MODEL,
        )

    def test_the_iphone_conversation_uses_the_running_ids_for_its_cards(self) -> None:
        self.assertIn("running: runningToolIDs", SCREEN)
        body = SCREEN.split("private var runningToolIDs: Set<String> {", 1)[1].split("}", 1)[0]
        self.assertIn("model.runningLiveToolIDs", body)
        self.assertNotIn("visibleLiveToolEntries", body)

    def test_the_iphone_row_view_uses_running_ids_for_both_tool_card_paths(self) -> None:
        self.assertNotIn("visibleLiveToolEntries", ROWVIEW)
        self.assertEqual(ROWVIEW.count("runningToolIDs.contains(entry.id)"), 2)
        self.assertIn(
            "isRunning: run.isRunning && runningToolIDs.contains(entry.id)",
            ROWVIEW,
        )


class CrashSafeTranscriptUpdates(unittest.TestCase):
    def test_the_active_controller_never_mixes_batch_reloads_with_inserts_or_deletes(self) -> None:
        batch = TABLE.split("performBatchUpdates({", 1)[1].split("}, completion:", 1)[0]
        self.assertNotIn("reloadRows", batch)
        self.assertIn("deleteRows", batch)
        self.assertIn("insertRows", batch)

    def test_changed_common_rows_use_a_full_reload_instead_of_a_mixed_batch(self) -> None:
        ids_differ = TABLE.split("let oldCommon = oldIDs.filter { newSet.contains($0) }", 1)[1]
        branch = ids_differ.split("let deletes = oldIDs.enumerated()", 1)[0]
        self.assertIn("commonChanged", branch)
        self.assertIn("fingerprint", branch)
        self.assertIn("layoutFingerprint", branch)
        self.assertIn("abs(before.height - after.height) > 0.5", branch)
        self.assertIn("table.reloadData()", branch)
        self.assertIn("table.layoutIfNeeded()", branch)
        self.assertIn("if old.isEmpty && new.isEmpty", TABLE)


class RepositoryHygiene(unittest.TestCase):
    def test_changelog_names_the_release(self) -> None:
        changelog = read("CHANGELOG.md")
        self.assertIn("## 0.1.849", changelog)
        self.assertIn("## 0.1.848", changelog)
        self.assertIn("## 0.1.847", changelog)
        self.assertIn("## 0.1.842", changelog)
        # Newest entry first, directly under the title; history stays below it.
        self.assertTrue(changelog.startswith("# Changelog\n\n## 0.1.858"),
                        "the newest changelog section must sit directly under the title")



if __name__ == "__main__":
    unittest.main()
