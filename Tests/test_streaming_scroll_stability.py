"""The transcript scroll follows HQ's native table architecture and never fights the reader."""

from __future__ import annotations

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
TABLE = (ROOT / "Apps/DuneMobile/Views/TranscriptTable.swift").read_text(encoding="utf-8")


class StreamingDoesNotScrollPerToken(unittest.TestCase):
    def test_the_streaming_handlers_use_the_coalesced_follow(self) -> None:
        for name in ("model.streamingText", "model.liveTools.count", "model.reasoningText"):
            body = SCREEN.split(f".onChange(of: {name})", 1)[1].split(".onChange(", 1)[0]
            self.assertIn("followStreaming()", body, f"{name} must coalesce")
            self.assertNotIn("scroll(animated", body, f"{name} still scrolls on every change")

    def test_one_scroll_is_in_flight_at_a_time(self) -> None:
        body = SCREEN.split("private func followStreaming()", 1)[1].split("\n    /// ", 1)[0]
        self.assertIn("followTask == nil", body)
        self.assertIn("defer { followTask = nil }", body)
        self.assertIn("Task.sleep", body)

    def test_a_scroll_that_would_not_move_is_skipped(self) -> None:
        body = SCREEN.split("private func followStreaming()", 1)[1].split("\n    /// ", 1)[0]
        self.assertIn("guard !scrollController.isAtBottomNow else { return }", body)


class TheTableMatchesHQsScrollPath(unittest.TestCase):
    def test_returning_to_cached_height_cancels_a_queued_resize(self) -> None:
        # A card can expand and collapse during the same drag.
        body = TABLE.split("private func noteRenderedHeight(", 1)[1].split("private func applyHeight(", 1)[0]
        before_skip, after_skip = body.split("guard abs((self.heightCache[key]", 1)
        self.assertIn("self.pendingHeights.removeValue(forKey: key)", before_skip)
        self.assertIn("self.pendingHeights[key] = measured", after_skip)

    def test_native_flipped_table_with_cell_reuse_and_prefetch(self) -> None:
        self.assertIn("struct TranscriptTableHost: UIViewRepresentable", TABLE)
        self.assertIn("table.transform = CGAffineTransform(scaleX: 1, y: -1)", TABLE)
        self.assertIn("func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat", TABLE)
        self.assertIn("measureHeights(newRows, in: table)", TABLE)
        self.assertIn("sizingCell.fittingHeight(for: row, width: width)", TABLE)
        self.assertIn("func fittingHeight(for row: TranscriptTableRow, width: CGFloat) -> CGFloat", TABLE)
        self.assertIn("systemLayoutSizeFitting(", TABLE)
        self.assertIn("contentConfiguration = UIHostingConfiguration", TABLE)
        self.assertIn(".minSize(width: nil, height: 0)", TABLE)
        self.assertNotIn("UIHostingController(rootView:", TABLE)
        self.assertIn("onPreferenceChange(TranscriptRowHeightKey.self, perform: onMeasuredHeight)", TABLE)
        self.assertIn("layoutMargins = .zero", TABLE)
        self.assertIn("table.contentInsetAdjustmentBehavior = .never", TABLE)
        self.assertIn("table.keyboardDismissMode = .interactive", TABLE)
        self.assertIn("table.delaysContentTouches = false", TABLE)
        self.assertIn("table.scrollsToTop = false", TABLE)
        self.assertIn("table.prefetchDataSource = context.coordinator", TABLE)
        self.assertIn("dequeueReusableCell(withIdentifier: TranscriptHostingCell.reuse", TABLE)
        self.assertIn("UIHostingConfiguration {", TABLE)
        self.assertIn(".scaleEffect(x: 1, y: -1)", TABLE)
        self.assertNotIn("contentView.transform = CGAffineTransform", TABLE)
        self.assertIn("func touchesShouldCancel(in view: UIView) -> Bool { true }", TABLE)

    def test_table_diffs_rows_and_holds_the_reading_anchor(self) -> None:
        for text in ("performBatchUpdates", "captureAnchor()", "restore(anchor)", "scrollToBottom(animated:",
                     "scrollViewDidScroll", "scrollViewDidEndDragging", "scrollViewDidEndDecelerating",
                     "parent.followsStream = following"):
            self.assertIn(text, TABLE)

    def test_no_swiftui_scrollview_or_competing_gesture_is_left(self) -> None:
        self.assertNotIn("ScrollViewReader", SCREEN)
        self.assertNotIn("LazyVStack", SCREEN)
        self.assertNotIn(".simultaneousGesture(DragGesture", SCREEN)
        self.assertNotIn("BottomDistanceKey", SCREEN)
        self.assertIn("ChatTranscriptHost(rows: chatTableRows", SCREEN)
        self.assertIn("scrollController.scrollToBottom(animated:", SCREEN)
        self.assertIn("UIScreenEdgePanGestureRecognizer", TABLE)
        self.assertIn("cancelsTouchesInView = false", TABLE)


class TheReaderWins(unittest.TestCase):
    def test_a_drag_stops_the_follow(self) -> None:
        body = TABLE.split("func scrollViewDidScroll(", 1)[1].split("func scrollViewDidEndDragging", 1)[0]
        self.assertIn("scrollView.isTracking || scrollView.isDragging || scrollView.isDecelerating", body)
        self.assertIn("parent.followsStream = following", body)

    def test_following_checks_both_the_measurement_and_the_intent(self) -> None:
        body = SCREEN.split("private func follow(animated: Bool)", 1)[1].split("\n    }", 1)[0]
        self.assertIn("followsStream", body)
        self.assertIn("isDraggingTranscript", body)

    def test_the_scroll_view_is_not_animated(self) -> None:
        call = SCREEN.split("scrollToBottomControl", 1)[1][:160]
        self.assertIn(".animation(", call, "the button's fade has to live on the button")
        self.assertNotIn(".simultaneousGesture", SCREEN)


if __name__ == "__main__":
    unittest.main()
