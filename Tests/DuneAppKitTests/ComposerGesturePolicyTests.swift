#if canImport(Combine)
import XCTest
import CoreGraphics
import DuneKit

final class ComposerGesturePolicyTests: XCTestCase {
    private let host = CGRect(x: 0, y: 0, width: 390, height: 844)
    private let composer = CGRect(x: 12, y: 700, width: 366, height: 110)

    func test_touch_inside_composer_region_is_protected_including_padding_and_handle_margin() {
        let classification = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 200, y: 760), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: false)
        XCTAssertEqual(classification, .protectedRegion)
        // Just above the composer box, inside the selection-handle margin.
        let handle = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 200, y: 680), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: false)
        XCTAssertEqual(handle, .protectedRegion)
        // Beyond the margin, ordinary transcript starts navigate.
        let transcript = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 200, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: false)
        XCTAssertEqual(transcript, .navigate)
    }

    func test_text_input_hit_protects_even_outside_the_registered_rect() {
        let text = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 200, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: true, hitInHorizontalScroll: false)
        XCTAssertEqual(text, .textInput)
        XCTAssertTrue(ComposerGesturePolicy.shouldRefuseFullScreenStart(
            point: CGPoint(x: 200, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: true, hitInHorizontalScroll: false))
        XCTAssertTrue(ComposerGesturePolicy.shouldRejectEdgeTouch(
            point: CGPoint(x: 10, y: 760), hostBounds: host, regions: [composer],
            hitIsTextInput: false))
    }

    func test_edge_band_outside_composer_stays_edge_owned_and_transcript_is_full_screen() {
        let edge = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 10, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: false)
        XCTAssertEqual(edge, .edgeBand)
        XCTAssertTrue(ComposerGesturePolicy.shouldRefuseFullScreenStart(
            point: CGPoint(x: 10, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: false))
        XCTAssertFalse(ComposerGesturePolicy.shouldRejectEdgeTouch(
            point: CGPoint(x: 10, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: false))
        let transcript = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 200, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: false)
        XCTAssertEqual(transcript, .navigate)
    }

    func test_horizontal_control_owns_its_drag() {
        let horizontal = ComposerGesturePolicy.classifyStart(
            point: CGPoint(x: 200, y: 300), hostBounds: host, regions: [composer],
            hitIsTextInput: false, hitInHorizontalScroll: true)
        XCTAssertEqual(horizontal, .horizontalControl)
    }

    func test_touch_ownership_is_decided_once_at_first_touch() {
        var ownership = SwipeTouchOwnership()
        XCTAssertFalse(ownership.start(isProtected: true), "composer touch is rejected at touch-down")
        // Dragging the same touch outside the composer later cannot change the decision.
        XCTAssertFalse(ownership.start(isProtected: false))
        XCTAssertEqual(ownership.allowed, false)
        ownership.reset()
        XCTAssertTrue(ownership.start(isProtected: false))
        XCTAssertTrue(ownership.start(isProtected: true), "accepted touch keeps its ownership too")
    }

    func test_drag_axes_do_not_confuse_vertical_selection_drag_with_navigation() {
        XCTAssertEqual(ComposerGesturePolicy.dragAxes(dx: 40, dy: 2), .horizontalRight)
        XCTAssertEqual(ComposerGesturePolicy.dragAxes(dx: -40, dy: 2), .horizontalLeft)
        XCTAssertEqual(ComposerGesturePolicy.dragAxes(dx: 4, dy: 18), .vertical)
        XCTAssertEqual(ComposerGesturePolicy.dragAxes(dx: 6, dy: 4), .undecided)
    }
}
#endif
