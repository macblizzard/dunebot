import SwiftUI
import DuneKit
#if os(iOS)
import UIKit
#endif
#if os(iOS)

/// A non-interactive geometry marker placed behind the composer container. It never receives
/// touches (`isUserInteractionEnabled = false`, `.allowsHitTesting(false)`); the gesture enabler
/// reads its live frame in the navigation host's coordinate space at touch-down, so keyboard
/// changes, composer growth, attachment chips, rotation, Dynamic Type and rebuilding the view
/// cannot leave a stale exclusion rectangle behind.
public final class ComposerGestureRegionView: UIView {
    weak var registeredOwningController: UIViewController?
    var composerFocused = false

    public override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        isOpaque = false
        backgroundColor = .clear
        isAccessibilityElement = false
        accessibilityElementsHidden = true
    }

    public required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { ComposerGestureRegistry.shared.register(self) }
    }

    public var owningViewController: UIViewController? {
        var responder: UIResponder? = self
        while let current = responder {
            if let controller = current as? UIViewController { return controller }
            responder = current.next
        }
        return nil
    }
}

@MainActor
public final class ComposerGestureRegistry {
    public static let shared = ComposerGestureRegistry()
    private final class WeakBox {
        weak var view: ComposerGestureRegionView?
        init(_ view: ComposerGestureRegionView) { self.view = view }
    }
    private var boxes: [WeakBox] = []

    public func register(_ view: ComposerGestureRegionView) {
        prune()
        if boxes.contains(where: { $0.view === view }) { return }
        boxes.append(WeakBox(view))
    }

    public func unregister(_ view: ComposerGestureRegionView) {
        boxes.removeAll { $0.view == nil || $0.view === view }
    }

    private func prune() {
        boxes.removeAll { $0.view == nil || $0.view?.window == nil }
    }

    /// Regions belonging to the currently displayed conversation, with their live frames converted
    /// into `host` coordinates.
    public func protectedRects(inHost host: UIView, topView: UIView?) -> [CGRect] {
        prune()
        let top = topView ?? host
        var rects: [CGRect] = []
        for box in boxes {
            guard let region = box.view, region.window != nil, region.window === host.window,
                  !region.isHidden, region.alpha > 0.01,
                  region.isDescendant(of: top) else { continue }
            let rect = region.convert(region.bounds, to: host)
            if rect.width > 1, rect.height > 1 { rects.append(rect) }
        }
        return rects
    }

    /// True when a scroll view belongs to the composer's own subtree (the multiline editor or an
    /// attachment strip) rather than the transcript behind it. Uses live hierarchy, not an offset.
    public func isInsideComposerContainer(_ scroll: UIScrollView, inHost host: UIView, topView: UIView?) -> Bool {
        prune()
        let top = topView ?? host
        for box in boxes {
            guard let region = box.view, region.window === host.window,
                  region.isDescendant(of: top), let container = region.superview else { continue }
            if scroll.isDescendant(of: container) { return true }
        }
        return false
    }

    /// A hit view is text-editing chrome when it is a text input or lives inside one. This walks
    /// public view ancestry; class-name checks are only a supplemental net for system selection
    /// handles, never the primary geometry rule.
    public static func isTextInputChrome(_ hit: UIView?) -> Bool {
        var current: UIView? = hit
        while let view = current {
            if view is UITextView || view is UITextField || view is UISearchTextField { return true }
            if view is UITextInput { return true }
            let name = String(describing: type(of: view))
            if name.localizedCaseInsensitiveContains("TextSelection")
                || name.localizedCaseInsensitiveContains("TextInteraction")
                || name.localizedCaseInsensitiveContains("UICalloutBar") { return true }
            current = view.superview
        }
        return false
    }
}

/// Embed inside the composer container's background:
///     .background(ComposerGestureRegion(focused: composerFocused))
public struct ComposerGestureRegion: UIViewRepresentable {
    public var focused: Bool = false

    public init(focused: Bool = false) { self.focused = focused }

    public func makeUIView(context: Context) -> ComposerGestureRegionView {
        let view = ComposerGestureRegionView()
        view.composerFocused = focused
        ComposerGestureRegistry.shared.register(view)
        return view
    }

    public func updateUIView(_ view: ComposerGestureRegionView, context: Context) {
        view.composerFocused = focused
        ComposerGestureRegistry.shared.register(view)
    }

    public static func dismantleUIView(_ view: ComposerGestureRegionView, coordinator: ()) {
        ComposerGestureRegistry.shared.unregister(view)
    }
}

#endif
