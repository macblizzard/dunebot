import SwiftUI
import UIKit

/// The swipe back, from anywhere on the page and driven by the finger.
///
/// The chat screen hides its navigation bar — it draws its own chrome — and hiding the bar takes
/// UIKit's interactive pop gesture with it. Earlier this installed its own edge recogniser that
/// snapped the pop when the drag ended. The owner asked for two changes: the drag must work from
/// the middle of the window (not only the left edge), and the pop must be a real slide that
/// follows the finger while dragging, revealing the bot list underneath.
///
/// So this installs a full-screen `UIPanGestureRecognizer` on the navigation controller's view and
/// drives a `UIPercentDrivenInteractiveTransition` with a `SlidePopAnimator`. The gesture only
/// claims a drag that is horizontal, rightward and dominant — a vertical transcript scroll or a
/// horizontal chip strip keeps its own pan. Touches are not cancelled (`cancelsTouchesInView =
/// false`), so taps and the transcript's scrolling still work.
///
/// The navigation controller's delegate is wrapped in a proxy that forwards every method to
/// SwiftUI's own delegate and only vends the animator/interaction controller for the pop this
/// gesture is driving. The system pop recogniser is switched off while ours is installed, because
/// two pop recognisers on one pan pop twice.
struct PopGestureEnabler: UIViewControllerRepresentable {
    /// Off while something is covering the page — the bot's own sheet, which has its own way out.
    var enabled: Bool = true

    func makeUIViewController(context: Context) -> UIViewController { Probe() }

    func updateUIViewController(_ controller: UIViewController, context: Context) {
        (controller as? Probe)?.setEnabled(enabled)
    }

    final class Probe: UIViewController, UIGestureRecognizerDelegate {
        private weak var host: UIView?
        private weak var pan: UIPanGestureRecognizer?
        private var isWanted = true
        /// The interaction controller of the pop currently following the finger. Kept alive until
        /// the next drag starts: UIKit holds it for the transition's lifetime.
        private(set) var interactive: UIPercentDrivenInteractiveTransition?
        /// True only for the synchronous `popViewController(animated:)` call that starts an
        /// interactive pop; the delegate proxy checks it to know which pop this is.
        private(set) var startingInteractivePop = false
        /// Scroll views already made to wait for this recogniser (see `claimScrollPans`).
        private var claimedScrolls = Set<ObjectIdentifier>()
        /// Whether this drag's `.began` actually popped something; if not, `.ended` pops as a
        /// plain animated pop so the swipe can never silently do nothing.
        private var startedPopThisDrag = false
        private let delegateProxy = NavigationDelegateProxy()
        private weak var previousDelegate: UINavigationControllerDelegate?

        override func didMove(toParent parent: UIViewController?) {
            super.didMove(toParent: parent)
            install()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            install()
            claimScrollPans()
        }

        override func willMove(toParent parent: UIViewController?) {
            super.willMove(toParent: parent)
            guard parent == nil else { return }
            if let pan { host?.removeGestureRecognizer(pan) }
            pan = nil
            if let navigation = navigationController, navigation.delegate === delegateProxy {
                navigation.delegate = previousDelegate
            }
            navigationController?.interactivePopGestureRecognizer?.isEnabled = true
        }

        func setEnabled(_ wanted: Bool) {
            isWanted = wanted
            pan?.isEnabled = wanted
        }

        func install() {
            guard pan == nil, let navigation = navigationController,
                  let target = navigation.view
            else { return }

            let p = UIPanGestureRecognizer(target: self, action: #selector(handle(_:)))
            p.maximumNumberOfTouches = 1
            // The transcript keeps its pan: touches are not cancelled.
            p.cancelsTouchesInView = false
            p.delaysTouchesBegan = false
            p.delegate = self
            p.isEnabled = isWanted
            target.addGestureRecognizer(p)

            host = target
            pan = p
            previousDelegate = navigation.delegate
            delegateProxy.owner = self
            delegateProxy.previous = navigation.delegate
            navigation.delegate = delegateProxy
            // Ours is the only pop now.
            navigation.interactivePopGestureRecognizer?.isEnabled = false
            claimScrollPans()
        }

        @objc private func handle(_ recognizer: UIPanGestureRecognizer) {
            guard let view = host, let navigation = navigationController else { return }
            switch recognizer.state {
            case .began:
                claimScrollPans()
                interactive = nil
                let t = UIPercentDrivenInteractiveTransition()
                t.completionCurve = .easeOut
                interactive = t
                startingInteractivePop = true
                let popped = navigation.popViewController(animated: true)
                startingInteractivePop = false
                startedPopThisDrag = popped != nil
            case .changed:
                guard let interactive else { return }
                let dx = max(0, recognizer.translation(in: view).x)
                interactive.update(min(1, dx / max(1, view.bounds.width)))
            case .ended, .cancelled, .failed:
                let dx = max(0, recognizer.translation(in: view).x)
                let vx = recognizer.velocity(in: view).x
                if !startedPopThisDrag {
                    // The interactive pop never started (a navigation controller refusing during
                    // another update, or no animator vended): fall back to a plain animated pop
                    // at release, so the gesture still goes back.
                    if recognizer.state == .ended, dx > 60, abs(dx) > abs(recognizer.translation(in: view).y) {
                        _ = navigation.popViewController(animated: true)
                    }
                    return
                }
                guard let interactive else { return }
                if recognizer.state == .ended,
                   dx > view.bounds.width * 0.3 || vx > 600 {
                    interactive.finish()
                } else {
                    interactive.cancel()
                }
            default:
                break
            }
        }

        // MARK: UIGestureRecognizerDelegate

        func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            guard let navigation = navigationController,
                  navigation.viewControllers.count > 1,
                  let pan = recognizer as? UIPanGestureRecognizer,
                  let view = host
            else { return false }
            // A horizontally scrollable strip inside the page (attachment chips) owns its drags.
            let location = pan.location(in: view)
            if let hit = view.hitTest(location, with: nil), Self.inHorizontalScroll(hit) {
                return false
            }
            // Translation first, velocity only as a fallback: by the time UIKit asks, the pan
            // threshold has been crossed so the translation carries the direction, while velocity
            // can still read as zero on a slow drag and would reject the gesture outright.
            let t = pan.translation(in: view)
            let v = pan.velocity(in: view)
            let dx = abs(t.x) + abs(t.y) > 1 ? t.x : v.x
            let dy = abs(t.x) + abs(t.y) > 1 ? t.y : v.y
            // Rightward and more across than up: a vertical drag is the transcript's.
            return dx > 0 && abs(dx) > abs(dy)
        }

        /// Makes the transcript's own scroll pan wait for this recogniser, so our rightward swipe
        /// is not swallowed by the scroll view; a vertical drag fails our recogniser at once
        /// (`gestureRecognizerShouldBegin` returns false), so scrolling is unaffected.
        private func claimScrollPans() {
            guard let pan, let root = host else { return }
            func walk(_ view: UIView) {
                if let scroll = view as? UIScrollView {
                    let id = ObjectIdentifier(scroll)
                    if !claimedScrolls.contains(id) {
                        claimedScrolls.insert(id)
                        scroll.panGestureRecognizer.require(toFail: pan)
                    }
                }
                for sub in view.subviews { walk(sub) }
            }
            walk(root)
        }

        /// Whether a point is inside (or is) a scroll view that can scroll horizontally.
        private static func inHorizontalScroll(_ view: UIView) -> Bool {
            var current: UIView? = view
            while let candidate = current {
                if let scroll = candidate as? UIScrollView,
                   scroll.contentSize.width > scroll.bounds.width + 4 {
                    return true
                }
                current = candidate.superview
            }
            return false
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer) -> Bool {
            // The transcript's own vertical pan may run alongside the swipe.
            otherGestureRecognizer.view is UIScrollView
        }
    }
}

/// Forwards everything to the delegate SwiftUI installed, and answers the two pop questions
/// itself — but only for the interactive pop the pan is driving.
private final class NavigationDelegateProxy: NSObject, UINavigationControllerDelegate {
    weak var owner: PopGestureEnabler.Probe?
    weak var previous: UINavigationControllerDelegate?

    @objc func navigationController(_ navigationController: UINavigationController,
                                    animationControllerFor operation: UINavigationController.Operation,
                                    from fromVC: UIViewController,
                                    to toVC: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        if operation == .pop, owner?.startingInteractivePop == true {
            return SlidePopAnimator()
        }
        return previous?.navigationController?(navigationController,
                                              animationControllerFor: operation,
                                              from: fromVC, to: toVC)
    }

    @objc func navigationController(_ navigationController: UINavigationController,
                                    interactionControllerFor animationController: UIViewControllerAnimatedTransitioning) -> UIViewControllerInteractiveTransitioning? {
        // Only the pop our own animator renders is driven by the finger; every other pop (the
        // back button, a programmatic pop) stays a normal non-interactive transition.
        if let interactive = owner?.interactive, animationController is SlidePopAnimator {
            return interactive
        }
        return previous?.navigationController?(navigationController,
                                              interactionControllerFor: animationController)
    }

    override func responds(to aSelector: Selector!) -> Bool {
        if super.responds(to: aSelector) { return true }
        return previous?.responds(to: aSelector) ?? false
    }

    override func forwardingTarget(for aSelector: Selector!) -> Any? {
        if super.responds(to: aSelector) { return nil }
        return previous
    }
}

/// The slide the finger drives: the chat moves right with the drag, the previous screen (the bot
/// list) slides in from the left with a parallax and a dim that lifts as it arrives.
private final class SlidePopAnimator: NSObject, UIViewControllerAnimatedTransitioning {
    func transitionDuration(using transitionContext: UIViewControllerContextTransitioning?) -> TimeInterval {
        0.34
    }

    func animateTransition(using transitionContext: UIViewControllerContextTransitioning) {
        guard let from = transitionContext.viewController(forKey: .from),
              let to = transitionContext.viewController(forKey: .to)
        else {
            transitionContext.completeTransition(false)
            return
        }
        let container = transitionContext.containerView
        let bounds = container.bounds
        let width = bounds.width

        container.insertSubview(to.view, belowSubview: from.view)
        from.view.frame = bounds
        to.view.frame = bounds.offsetBy(dx: -width * 0.3, dy: 0)

        let dim = UIView(frame: bounds)
        dim.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        dim.backgroundColor = UIColor.black.withAlphaComponent(0.22)
        dim.isUserInteractionEnabled = false
        to.view.addSubview(dim)

        UIView.animate(withDuration: transitionDuration(using: transitionContext),
                       delay: 0,
                       options: [.curveEaseOut, .allowUserInteraction]) {
            from.view.frame = bounds.offsetBy(dx: width, dy: 0)
            to.view.frame = bounds
            dim.alpha = 0
        } completion: { _ in
            dim.removeFromSuperview()
            transitionContext.completeTransition(!transitionContext.transitionWasCancelled)
        }
    }
}

extension View {
    /// For a screen that hides its navigation bar and still wants the swipe back.
    ///
    /// The host fills the page rather than collapsing to nothing: a zero-sized representable lays
    /// out once, and a gesture installed from a view that never lays out again cannot be re-armed.
    func restoresSwipeBack(enabled: Bool = true) -> some View {
        background {
            PopGestureEnabler(enabled: enabled)
                .allowsHitTesting(false)
        }
    }
}
