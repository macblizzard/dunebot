import XCTest
@testable import DuneKit

final class ChatReimplementationTests: XCTestCase {

    // MARK: Run grouping and gaps

    func testSameSpeakerRunUsesJoinedCornersAndFourPointGap() {
        let t0 = Date(timeIntervalSince1970: 1_000)
        let members = [
            ChatRunMember(speaker: "assistant", at: t0),
            ChatRunMember(speaker: "assistant", at: t0.addingTimeInterval(30)),
            ChatRunMember(speaker: "assistant", at: t0.addingTimeInterval(60))
        ]
        let placed = ChatRowBuilder.applyRunsAndGaps(members)
        XCTAssertEqual(placed.map(\.gap), [0, ChatLayout.runGap, ChatLayout.runGap])
        XCTAssertTrue(placed[0].continuesNext)
        XCTAssertTrue(placed[1].continuesPrevious)
        XCTAssertTrue(placed[1].continuesNext)
        XCTAssertTrue(placed[2].continuesPrevious)
        XCTAssertFalse(placed[2].continuesNext)
        XCTAssertEqual(placed[1].breakReason, nil)
    }

    func testSpeakerChangeUsesFourteenPointGap() {
        let members = [
            ChatRunMember(speaker: "user"),
            ChatRunMember(speaker: "assistant")
        ]
        let placed = ChatRowBuilder.applyRunsAndGaps(members)
        XCTAssertEqual(placed[1].gap, ChatLayout.speakerChangeGap)
        XCTAssertEqual(placed[1].gap, 14)
        XCTAssertFalse(placed[1].continuesPrevious)
        XCTAssertEqual(placed[1].breakReason, .speakerChange)
    }

    func testRunBreaksAfterThreeHundredSecondsAndUsesOrdinaryTurnGap() {
        let t0 = Date(timeIntervalSince1970: 2_000)
        let within = ChatRowBuilder.applyRunsAndGaps([
            ChatRunMember(speaker: "assistant", at: t0),
            ChatRunMember(speaker: "assistant", at: t0.addingTimeInterval(300))
        ])
        XCTAssertEqual(within[1].gap, ChatLayout.runGap)
        XCTAssertTrue(within[1].continuesPrevious)

        let after = ChatRowBuilder.applyRunsAndGaps([
            ChatRunMember(speaker: "assistant", at: t0),
            ChatRunMember(speaker: "assistant", at: t0.addingTimeInterval(301))
        ])
        XCTAssertEqual(after[1].gap, ChatLayout.turnGap)
        XCTAssertEqual(after[1].gap, 6)
        XCTAssertFalse(after[1].continuesPrevious)
        XCTAssertEqual(after[1].breakReason, .timeout)
    }

    func testReactionAndChromeBreakTheRun() {
        let t0 = Date(timeIntervalSince1970: 3_000)
        let reaction = ChatRowBuilder.applyRunsAndGaps([
            ChatRunMember(speaker: "user", at: t0, hasReaction: true),
            ChatRunMember(speaker: "user", at: t0.addingTimeInterval(5))
        ])
        XCTAssertEqual(reaction[1].gap, ChatLayout.turnGap)
        XCTAssertFalse(reaction[1].continuesPrevious)
        XCTAssertEqual(reaction[1].breakReason, .reaction)

        let chrome = ChatRowBuilder.applyRunsAndGaps([
            ChatRunMember(speaker: "assistant", at: t0),
            ChatRunMember(speaker: "assistant", at: t0.addingTimeInterval(5), breaksRun: true)
        ])
        XCTAssertEqual(chrome[1].gap, ChatLayout.turnGap)
        XCTAssertFalse(chrome[1].continuesPrevious)
        XCTAssertEqual(chrome[1].breakReason, .chrome)
    }

    func testJoinedCornersOnlyReduceTheSideFacingTheRun() {
        let start = ChatBubbleCorners.run(continuesPrevious: false, continuesNext: true)
        XCTAssertEqual(start.topLeading, ChatLayout.bubbleRadius)
        XCTAssertEqual(start.topTrailing, ChatLayout.bubbleRadius)
        XCTAssertEqual(start.bottomLeading, ChatLayout.joinedRadius)
        XCTAssertEqual(start.bottomTrailing, ChatLayout.joinedRadius)

        let middle = ChatBubbleCorners.run(continuesPrevious: true, continuesNext: true)
        XCTAssertEqual(middle.topLeading, ChatLayout.joinedRadius)
        XCTAssertEqual(middle.bottomTrailing, ChatLayout.joinedRadius)
    }

    // MARK: Bubble geometry and timestamp reservation

    func testTimestampIsInsideBubbleBottomTrailingWithExactInsetsAndReservedSpace() {
        let rowWidth: CGFloat = 393
        let stamp = ChatSize(width: 34, height: 12)
        let layout = ChatRowBuilder.bubbleRow(
            id: "m1",
            gap: ChatLayout.runGap,
            rowWidth: rowWidth,
            isUser: false,
            contentSize: ChatSize(width: 220, height: 66),
            timestampSize: stamp,
            continuesPrevious: false,
            continuesNext: false
        )
        let bubble = try! XCTUnwrap(layout.bubble)
        let stampFrame = try! XCTUnwrap(bubble.timestampFrame)
        let content = bubble.contentFrame

        XCTAssertEqual(bubble.size.width - stampFrame.maxX,
                       ChatLayout.timestampTrailing, accuracy: 0.001)
        XCTAssertEqual(bubble.size.height - stampFrame.maxY,
                       ChatLayout.timestampBottom, accuracy: 0.001)
        XCTAssertEqual(stampFrame.width, stamp.width, accuracy: 0.001)
        XCTAssertEqual(stampFrame.height, stamp.height, accuracy: 0.001)
        XCTAssertGreaterThanOrEqual(stampFrame.minY, content.maxY + ChatLayout.timestampContentGap - 0.001,
                                    "the timestamp band must be reserved below the text")
        XCTAssertFalse(content.intersects(stampFrame))

        let rowStamp = try! XCTUnwrap(layout.timestampFrame)
        let rowBubble = try! XCTUnwrap(layout.bubbleFrame)
        XCTAssertTrue(rowBubble.contains(ChatPoint(x: rowStamp.midX, y: rowStamp.midY)))
        XCTAssertEqual(layout.height, ceil(ChatLayout.runGap + bubble.size.height), accuracy: 0.001)
        XCTAssertEqual(ChatLayout.bubblePaddingH, 14)
        XCTAssertEqual(ChatLayout.bubblePaddingV, 8)
        XCTAssertEqual(ChatLayout.bubbleRadius, 18)
    }

    func testTimestampAlsoWidensANarrowBubbleRatherThanClipping() {
        let layout = ChatBubbleGeometry.bubble(
            contentSize: ChatSize(width: 12, height: 20),
            timestampSize: ChatSize(width: 48, height: 13),
            rowWidth: 393,
            isUser: true,
            continuesPrevious: false,
            continuesNext: false
        )
        let stamp = try! XCTUnwrap(layout.timestampFrame)
        XCTAssertGreaterThanOrEqual(layout.size.width - ChatLayout.timestampTrailing,
                                    stamp.maxX)
        XCTAssertLessThanOrEqual(layout.size.width, 393 - 32)
    }

    func testWideTimestampLabelExpandsBubbleAndStaysInReservedTrailingBand() {
        let stamp = ChatSize(width: 96, height: 13)
        let layout = ChatBubbleGeometry.bubble(
            contentSize: ChatSize(width: 12, height: 20),
            timestampSize: stamp,
            rowWidth: 393,
            isUser: true,
            continuesPrevious: false,
            continuesNext: false
        )
        let stampFrame = try! XCTUnwrap(layout.timestampFrame)
        XCTAssertEqual(layout.size.width, 122, accuracy: 0.001,
                       "a wide label must widen the bubble to its reserved band")
        XCTAssertEqual(stampFrame.width, 96, accuracy: 0.001)
        XCTAssertEqual(layout.size.width - stampFrame.maxX,
                       ChatLayout.timestampTrailing, accuracy: 0.001)
        XCTAssertLessThanOrEqual(stampFrame.maxX,
                                 layout.size.width - ChatLayout.timestampTrailing + 0.001)
        XCTAssertGreaterThanOrEqual(stampFrame.minX, ChatLayout.bubblePaddingH - 0.001)
        XCTAssertFalse(layout.contentFrame.intersects(stampFrame))
    }

    func testWithoutTimestampThereIsNoReservedBand() {
        let layout = ChatBubbleGeometry.bubble(
            contentSize: ChatSize(width: 100, height: 40),
            timestampSize: nil,
            rowWidth: 393,
            isUser: false,
            continuesPrevious: false,
            continuesNext: false
        )
        XCTAssertNil(layout.timestampFrame)
        XCTAssertEqual(layout.size.height,
                       ChatLayout.bubblePaddingV * 2 + 40, accuracy: 0.001)
    }

    // MARK: Preferred-width content measurement

    func testPreferredWidthPassRemeasuresAndReservesTheExtraWrappedLine() {
        var widths: [CGFloat] = []
        let size = ChatBubbleGeometry.fittingContentSize(
            rowWidth: 393,
            isUser: true,
            timestampSize: nil,
            measure: { width in
                widths.append(width)
                // At the maximum probe width the paragraph fits on one line but reports a
                // narrower preferred width; measuring at that width adds one wrapped line.
                if width > 220 { return ChatSize(width: 200, height: 22) }
                return ChatSize(width: 200, height: 44)
            })
        let maxContent = (393 - ChatLayout.gutter * 2) * ChatLayout.userBubbleFraction
            - ChatLayout.bubblePaddingH * 2
        XCTAssertEqual(widths.count, 2)
        XCTAssertEqual(widths[0], maxContent, accuracy: 0.001)
        XCTAssertEqual(widths[1], 200, accuracy: 0.001)
        XCTAssertEqual(size.width, 200, accuracy: 0.001)
        XCTAssertEqual(size.height, 44, accuracy: 0.001)
    }

    func testTimestampExpansionKeepsThePreferredWidthHeightConservative() {
        var widths: [CGFloat] = []
        let stamp = ChatSize(width: 100, height: 12)
        let size = ChatBubbleGeometry.fittingContentSize(
            rowWidth: 393,
            isUser: true,
            timestampSize: stamp,
            measure: { width in
                widths.append(width)
                // The preferred prose width is 20; the timestamp expands the final content
                // frame to 98, and the height from the narrower preferred pass stays safe.
                if width > 100 { return ChatSize(width: 20, height: 22) }
                return ChatSize(width: 20, height: 44)
            })
        XCTAssertEqual(widths.count, 2)
        XCTAssertEqual(widths[1], 20, accuracy: 0.001)
        XCTAssertEqual(size.width, 98, accuracy: 0.001)
        XCTAssertEqual(size.height, 44, accuracy: 0.001)
    }

    func testMinimumBubbleWidthExpansionKeepsThePreferredWidthHeightConservative() {
        var widths: [CGFloat] = []
        let size = ChatBubbleGeometry.fittingContentSize(
            rowWidth: 393,
            isUser: true,
            timestampSize: nil,
            measure: { width in
                widths.append(width)
                if width > 100 { return ChatSize(width: 8, height: 22) }
                return ChatSize(width: 8, height: 44)
            })
        XCTAssertEqual(widths.count, 2)
        XCTAssertEqual(widths[1], 8, accuracy: 0.001)
        XCTAssertEqual(size.width, 16, accuracy: 0.001)
        XCTAssertEqual(size.height, 44, accuracy: 0.001)
    }

    // MARK: Composer and jump clearance

    func testTranscriptBottomInsetClearsComposerHomeIndicatorAndJumpBand() {
        let plain = ChatChromeGeometry.transcriptBottomInset(
            composerHeight: 120, safeBottom: 34, jumpVisible: false)
        XCTAssertEqual(plain, 120 + ChatLayout.composerGap + 34, accuracy: 0.001)

        let withJump = ChatChromeGeometry.transcriptBottomInset(
            composerHeight: 120, safeBottom: 34, jumpVisible: true)
        XCTAssertEqual(withJump, plain + ChatLayout.jumpBandHeight, accuracy: 0.001)
        XCTAssertGreaterThanOrEqual(withJump, 120 + 34 + 38)
    }

    func testJumpButtonSitsAboveComposerInItsOwnClearBandAndNeverOverlapsIt() {
        let viewport = ChatRect(x: 0, y: 0, width: 393, height: 852)
        let composerHeight: CGFloat = 120
        let safeBottom: CGFloat = 34
        let frame = ChatChromeGeometry.jumpButtonFrame(
            viewportWidth: viewport.width,
            viewportHeight: viewport.height,
            composerHeight: composerHeight,
            safeBottom: safeBottom)
        let band = ChatChromeGeometry.jumpClearBand(
            viewportWidth: viewport.width,
            viewportHeight: viewport.height,
            composerHeight: composerHeight,
            safeBottom: safeBottom)

        let composerTop = viewport.height - safeBottom - ChatLayout.composerGap - composerHeight
        XCTAssertLessThanOrEqual(frame.maxY + ChatLayout.jumpButtonGap, composerTop + 0.001)
        XCTAssertTrue(band.contains(ChatPoint(x: frame.midX, y: frame.midY)))
        XCTAssertEqual(frame.midX, viewport.width / 2, accuracy: 0.001)
        XCTAssertEqual(frame.width, ChatLayout.jumpButtonDiameter, accuracy: 0.001)
        XCTAssertEqual(frame.height, ChatLayout.jumpButtonDiameter, accuracy: 0.001)

        let composer = ChatRect(x: 0, y: composerTop, width: viewport.width,
                                height: composerHeight + safeBottom)
        XCTAssertFalse(frame.intersects(composer))
        XCTAssertLessThanOrEqual(band.minY, frame.minY)
        XCTAssertGreaterThanOrEqual(band.maxY, frame.maxY)
    }

    func testTopGlassBandIsSafeAreaHeightAndEndsAtHeaderTop() {
        XCTAssertEqual(ChatChromeGeometry.topGlassBandHeight(safeTop: 59), 59, accuracy: 0.001)
        XCTAssertEqual(ChatChromeGeometry.topGlassBandHeight(safeTop: -4), 0, accuracy: 0.001)
        XCTAssertEqual(ChatChromeGeometry.headerBackdropHeight(safeTop: 59, headerHeight: 48), 123, accuracy: 0.001)
        XCTAssertEqual(ChatChromeGeometry.headerBackdropHeight(safeTop: -10, headerHeight: -4, tail: -9), 0, accuracy: 0.001)
        XCTAssertEqual(ChatChromeGeometry.headerBackdropHeight(safeTop: 0, headerHeight: 120, tail: 60),
                       148, accuracy: 0.001, "tail is bounded to 12…28 pt")
        XCTAssertEqual(ChatChromeGeometry.headerBackdropHeight(safeTop: 0, headerHeight: 90, tail: 12),
                       102, accuracy: 0.001, "expanded search/chips extend coverage with the measured header")
        XCTAssertEqual(ChatChromeGeometry.headerBackdropMode(reduceTransparency: false, increaseContrast: false), .blur)
        XCTAssertEqual(ChatChromeGeometry.headerBackdropMode(reduceTransparency: false, increaseContrast: true), .blurWithContrastVeil)
        XCTAssertEqual(ChatChromeGeometry.headerBackdropMode(reduceTransparency: true, increaseContrast: true), .solidFallback)
        let withJump = ChatChromeGeometry.transcriptBottomInset(
            composerHeight: 60, safeBottom: 34, jumpVisible: true)
        XCTAssertEqual(withJump,
                       60 + ChatLayout.composerGap + 34 + ChatLayout.jumpBandHeight,
                       accuracy: 0.001)
    }

    // MARK: Fixed measured heights

    func testFixedHeightTableMeasuresOnceAndOnlyInvalidatesChangedLayout() {
        var table = ChatFixedHeightTable()
        let rows = [
            ChatMeasuredRow(id: "a", layoutFingerprint: "a1", height: 40),
            ChatMeasuredRow(id: "b", layoutFingerprint: "b1", height: 120)
        ]
        var measured: [String] = []
        let changed = table.ensure(rows) { row in
            measured.append(row.id)
            return row.height
        }
        XCTAssertTrue(changed)
        XCTAssertEqual(measured, ["a", "b"])
        XCTAssertEqual(table["a"] ?? -1, 40)
        XCTAssertEqual(table["b"] ?? -1, 120)

        // Same fingerprints: no new measurement, heights never drift.
        measured.removeAll()
        let second = table.ensure(rows) { row in
            measured.append(row.id)
            return row.height + 999
        }
        XCTAssertFalse(second)
        XCTAssertTrue(measured.isEmpty)
        XCTAssertEqual(table["a"] ?? -1, 40)
        XCTAssertEqual(table["b"] ?? -1, 120)

        // A layout change on one row measures only that row.
        let edited = [
            ChatMeasuredRow(id: "a", layoutFingerprint: "a1", height: 40),
            ChatMeasuredRow(id: "b", layoutFingerprint: "b2", height: 150)
        ]
        let third = table.ensure(edited) { row in
            measured.append(row.id)
            return row.height
        }
        XCTAssertTrue(third)
        XCTAssertEqual(measured, ["b"])
        XCTAssertEqual(table["b"] ?? -1, 150)
        XCTAssertEqual(table.heights.map(\.id), ["a", "b"])
    }

    func testExpandedMessageFingerprintInvalidatesCachedHeight() {
        var table = ChatFixedHeightTable()
        let collapsed = [
            ChatMeasuredRow(id: "message", layoutFingerprint: "message|expanded=false", height: 80)
        ]
        XCTAssertTrue(table.ensure(collapsed) { $0.height })
        XCTAssertEqual(table["message"] ?? -1, 80)

        let expanded = [
            ChatMeasuredRow(id: "message", layoutFingerprint: "message|expanded=true", height: 240)
        ]
        var measured: [String] = []
        let changed = table.ensure(expanded) { row in
            measured.append(row.id)
            return row.height
        }
        XCTAssertTrue(changed)
        XCTAssertEqual(measured, ["message"])
        XCTAssertEqual(table["message"] ?? -1, 240)
    }

    func testMeasuredRowHeightIncludesGapExactlyOnce() {
        let row = ChatRowBuilder.bubbleRow(
            id: "m",
            gap: ChatLayout.speakerChangeGap,
            rowWidth: 393,
            isUser: false,
            contentSize: ChatSize(width: 200, height: 44),
            timestampSize: ChatSize(width: 32, height: 12),
            continuesPrevious: false,
            continuesNext: false)
        XCTAssertEqual(row.height, ceil(row.gap + row.contentHeight), accuracy: 0.001)
        XCTAssertEqual(row.contentFrame?.minY ?? -1, row.gap + ChatLayout.bubblePaddingV)
        XCTAssertEqual(row.bubbleFrame?.minY ?? -1, row.gap)
    }

    // MARK: Anchor retention and prepend

    func testPrependHistoryRetainsTheVisibleRow() {
        let old = [
            ChatRowHeight(id: "newest", height: 80),
            ChatRowHeight(id: "anchor", height: 100),
            ChatRowHeight(id: "older", height: 60)
        ]
        let offset: CGFloat = -20
        let anchor = ChatTranscriptAnchorKeeper.capture(
            rows: old, visibleRowIDs: ["anchor", "older"], contentOffsetY: offset)
        XCTAssertEqual(anchor?.rowID, "anchor")

        let new = old + [
            ChatRowHeight(id: "history-1", height: 70),
            ChatRowHeight(id: "history-2", height: 90)
        ]
        let restored = ChatTranscriptAnchorKeeper.restore(
            anchor, rows: new, topInset: 120, bottomInset: 80, viewportHeight: 200)
        XCTAssertEqual(restored ?? .nan, offset, accuracy: 0.001)
        XCTAssertEqual(ChatTranscriptAnchorKeeper.rowOrigins(new)[1], 80)
    }

    func testAnchorRestoresWhenFallbackRowSurvives() {
        let old = [
            ChatRowHeight(id: "gone", height: 50),
            ChatRowHeight(id: "survivor", height: 70)
        ]
        let anchor = ChatTranscriptAnchorKeeper.capture(
            rows: old, visibleRowIDs: ["gone", "survivor"], contentOffsetY: -10)
        let new = [ChatRowHeight(id: "survivor", height: 70)]
        let restored = ChatTranscriptAnchorKeeper.restore(
            anchor, rows: new, topInset: 200, bottomInset: 60, viewportHeight: 100)
        XCTAssertEqual(restored ?? .nan, -60, accuracy: 0.001)
    }

    func testRowDiffDistinguishesPrependAppendAndReplacement() {
        XCTAssertEqual(ChatRowDiff.detect(old: ["a", "b"], new: ["a", "b"]), .unchanged)
        XCTAssertEqual(ChatRowDiff.detect(old: ["a", "b"], new: ["a", "b", "c"]), .appended(count: 1))
        XCTAssertEqual(ChatRowDiff.detect(old: ["a", "b"], new: ["z", "a", "b"]), .prepended(count: 1))
        XCTAssertEqual(ChatRowDiff.detect(old: ["a", "b"], new: ["a", "z"]), .replaced)
    }

    // MARK: Card growth

    func testCardGrowthUpdatesOnlyThatRowAndHoldsTheAnchor() {
        var heights = ChatFixedHeightTable()
        let oldRows = [
            ChatMeasuredRow(id: "card", layoutFingerprint: "card-loading", height: 40),
            ChatMeasuredRow(id: "message", layoutFingerprint: "message", height: 90)
        ]
        heights.ensure(oldRows) { $0.height }
        let oldGeometry = heights.heights
        let anchor = ChatTranscriptAnchorKeeper.capture(
            rows: oldGeometry, visibleRowIDs: ["message"], contentOffsetY: -10)

        // The card finishes loading and grows in place.
        XCTAssertTrue(heights.updateHeight(rowID: "card", to: 220))
        XCTAssertFalse(heights.updateHeight(rowID: "card", to: 220))
        XCTAssertEqual(heights["card"] ?? -1, 220)
        XCTAssertEqual(heights["message"] ?? -1, 90)
        let newGeometry = heights.heights
        let restored = ChatTranscriptAnchorKeeper.restore(
            anchor, rows: newGeometry, topInset: 100, bottomInset: 60, viewportHeight: 100)
        // card is above/older than message in this ordering; its growth must move the anchor offset
        // by exactly the growth so the message stays where the reader saw it.
        XCTAssertEqual(restored ?? .nan, -10 + 180, accuracy: 0.001)
    }

    func testCardGrowthOffsetHoldsVisibleRow() {
        let old = [
            ChatRowHeight(id: "newest", height: 60),
            ChatRowHeight(id: "card", height: 40),
            ChatRowHeight(id: "message", height: 90)
        ]
        let new = [
            ChatRowHeight(id: "newest", height: 60),
            ChatRowHeight(id: "card", height: 180),
            ChatRowHeight(id: "message", height: 90)
        ]
        let moved = ChatTranscriptAnchorKeeper.offset(
            afterGrowing: "card", to: 180,
            oldRows: old, newRows: new,
            visibleRowIDs: ["card", "message"],
            contentOffsetY: -20,
            topInset: 100, bottomInset: 60, viewportHeight: 200)
        XCTAssertEqual(moved ?? .nan, -20 + 140, accuracy: 0.001)
    }

    // MARK: Streaming follow

    func testStreamingAtTheLiveEndCarriesGrowthWithoutRestartingGlide() {
        var follower = ChatStreamingFollower(followsEnd: true)
        // First content arrives at the bottom: pinned, no scroll request.
        let first = follower.contentChanged(contentHeight: 800, contentOffset: -120,
                                            topInset: 120, userInteracting: false)
        XCTAssertEqual(first, .carry(offset: -120, growth: 0))
        // A chunk grows the table: carry the growth at the same bottom offset.
        let second = follower.contentChanged(contentHeight: 840, contentOffset: -120,
                                             topInset: 120, userInteracting: false)
        XCTAssertEqual(second, .carry(offset: -120, growth: 40))
        // While an animated follow is in flight, no second follow is queued.
        follower.followLanded(at: 840)
        let away = follower.contentChanged(contentHeight: 900, contentOffset: -40,
                                           topInset: 120, userInteracting: false)
        XCTAssertEqual(away, .follow(offset: -120))
        let duringGlide = follower.contentChanged(contentHeight: 940, contentOffset: -40,
                                                  topInset: 120, userInteracting: false)
        XCTAssertEqual(duringGlide, .none)
    }

    func testStreamingDoesNotYankAReaderWhoScrolledAway() {
        var follower = ChatStreamingFollower(followsEnd: true)
        follower.userScrolled(atBottom: false)
        let decision = follower.contentChanged(contentHeight: 1_000, contentOffset: -50,
                                               topInset: 120, userInteracting: false)
        XCTAssertEqual(decision, .hold(offset: -50))
        follower.setFollowsEnd(true)
        let back = follower.contentChanged(contentHeight: 1_040, contentOffset: -50,
                                           topInset: 120, userInteracting: false)
        XCTAssertEqual(back, .follow(offset: -120))
    }

    func testDraggingKeepsTheReaderInControl() {
        var follower = ChatStreamingFollower(followsEnd: true)
        let decision = follower.contentChanged(contentHeight: 800, contentOffset: -50,
                                               topInset: 120, userInteracting: true)
        XCTAssertEqual(decision, .hold(offset: -50))
    }
    // MARK: Upright native transcript geometry

    func testUprightShortAndLongChatsLandAtNewest() {
        let longTop = ChatUprightGeometry.topInset(header: 120, bottom: 100,
                                                   contentHeight: 900, viewportHeight: 500)
        XCTAssertEqual(longTop, 120)
        XCTAssertEqual(ChatUprightGeometry.endOffset(contentHeight: 900, viewportHeight: 500,
                                                       topInset: longTop, bottomInset: 100), 500)
        let shortTop = ChatUprightGeometry.topInset(header: 120, bottom: 100,
                                                    contentHeight: 150, viewportHeight: 500)
        XCTAssertEqual(shortTop, 250)
        XCTAssertEqual(ChatUprightGeometry.endOffset(contentHeight: 150, viewportHeight: 500,
                                                       topInset: shortTop, bottomInset: 100), -250)
    }

    func testUprightOffsetReflectionIsReversibleAcrossPrepend() {
        let oldOffset = ChatUprightGeometry.reflectedOffset(240, contentHeight: 900,
                                                            viewportHeight: 500)
        XCTAssertEqual(oldOffset, 160)
        XCTAssertEqual(ChatUprightGeometry.reflectedOffset(oldOffset, contentHeight: 900,
                                                            viewportHeight: 500), 240)
        // Earlier history adds 100 points above the viewport: preserve its visual position.
        XCTAssertEqual(ChatUprightGeometry.reflectedOffset(oldOffset, contentHeight: 1000,
                                                            viewportHeight: 500), 340)
        // The native live end remains -bottomInset in the reflected policy.
        XCTAssertEqual(ChatUprightGeometry.reflectedOffset(600, contentHeight: 1000,
                                                            viewportHeight: 500), -100)
    }
}
