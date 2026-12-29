import CoreGraphics
import Foundation

/// Why a touch that starts at a point must not become a full-screen swipe-back.
public enum SwipeStartDisposition: Equatable, Sendable {
    case navigate
    case protectedRegion
    case textInput
    case edgeBand
    case horizontalControl
}

/// Pure, UIKit-free policy shared by the iOS gesture recogniser and unit tests. The recogniser
/// converts the composer's live geometry into the navigation host's coordinate space and asks this
/// policy once, at the first touch; a refused touch stays refused for its whole lifetime.
public enum ComposerGesturePolicy {
    /// The left-edge band is owned by the edge recogniser outside protected regions.
    public static let edgeBand: CGFloat = 28
    /// Extra room around the composer box for text-selection handles/loupes that begin just outside
    /// the editor frame.
    public static let selectionHandleMargin: CGFloat = 28
    /// Existing horizontal travel slop of the custom recogniser (unchanged).
    public static let horizontalTravelSlop: CGFloat = 12
    /// Vertical travel that hands a drag to the transcript scroll view.
    public static let verticalTravelSlop: CGFloat = 14

    public static func expandedProtectedRects(_ regions: [CGRect],
                                              margin: CGFloat = selectionHandleMargin) -> [CGRect] {
        regions
            .filter { $0.width > 1 && $0.height > 1 && $0.isNull == false && $0.isInfinite == false }
            .map { $0.insetBy(dx: -margin, dy: -margin) }
    }

    /// Classification happens exactly once at touch-down. `hitIsTextInput` covers the editor and
    /// any text-interaction/selection chrome found by view ancestry; regions cover the whole
    /// composer container (editor, chips, banners, model/voice/send controls, padding).
    public static func classifyStart(point: CGPoint,
                                     hostBounds: CGRect,
                                     regions: [CGRect],
                                     hitIsTextInput: Bool,
                                     hitInHorizontalScroll: Bool) -> SwipeStartDisposition {
        guard hostBounds.contains(point) else { return .protectedRegion }
        if hitIsTextInput { return .textInput }
        if expandedProtectedRects(regions).contains(where: { $0.contains(point) }) {
            return .protectedRegion
        }
        if hitInHorizontalScroll { return .horizontalControl }
        if point.x < edgeBand { return .edgeBand }
        return .navigate
    }

    /// Full-screen recogniser: refuse protected starts, the edge band and horizontal strips.
    public static func shouldRefuseFullScreenStart(point: CGPoint,
                                                   hostBounds: CGRect,
                                                   regions: [CGRect],
                                                   hitIsTextInput: Bool,
                                                   hitInHorizontalScroll: Bool) -> Bool {
        classifyStart(point: point, hostBounds: hostBounds, regions: regions,
                      hitIsTextInput: hitIsTextInput,
                      hitInHorizontalScroll: hitInHorizontalScroll) != .navigate
    }

    /// Edge recogniser delegate: touch-receive rejection for a protected start. Its normal edge
    /// ownership applies everywhere else.
    public static func shouldRejectEdgeTouch(point: CGPoint,
                                             hostBounds: CGRect,
                                             regions: [CGRect],
                                             hitIsTextInput: Bool) -> Bool {
        guard hostBounds.contains(point) else { return true }
        if hitIsTextInput { return true }
        return expandedProtectedRects(regions).contains(where: { $0.contains(point) })
    }

    /// Axis classification used once a start is accepted: a rightward horizontal drag begins the
    /// pop; vertical or leftward drags fail the recogniser for that touch.
    public enum DragAxes: Equatable, Sendable { case undecided, horizontalRight, horizontalLeft, vertical }

    public static func dragAxes(dx: CGFloat, dy: CGFloat,
                                slop: CGFloat = horizontalTravelSlop) -> DragAxes {
        if abs(dy) > verticalTravelSlop && abs(dy) >= abs(dx) { return .vertical }
        if dx < -slop && abs(dx) > abs(dy) { return .horizontalLeft }
        if dx > slop && abs(dx) > abs(dy) { return .horizontalRight }
        return .undecided
    }
}

/// Per-touch ownership latch: whatever the first touch decides is final for that touch sequence.
public struct SwipeTouchOwnership: Equatable, Sendable {
    public private(set) var allowed: Bool?
    public init() {}
    public mutating func start(isProtected: Bool) -> Bool {
        if let allowed { return allowed }
        allowed = !isProtected
        return allowed!
    }
    public mutating func reset() { allowed = nil }
}
