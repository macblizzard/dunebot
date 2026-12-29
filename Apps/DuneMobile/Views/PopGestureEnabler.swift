import SwiftUI
import UIKit
import DuneKit
import DuneUI

/// A one-finger swipe-back recogniser that decides for itself when a drag starts.
///
/// UIKit's own pop gestures cannot be revived under a hidden bar — with the bar hidden the
/// navigation controller's private transition delegate turns the touches away before any
/// delegate is asked, and on iOS 26 that is true of both the edge pop and the new content pop.
/// Leaving the first move to `gestureRecognizerShouldBegin` also proved fragile: translation and
/// velocity can still read zero when UIKit asks. So this subclass reads the touches directly: a
/// vertical drag fails at once (the transcript scrolls), a touch starting in the left-edge band
/// is left to the edge recogniser, and once the finger has travelled right past the slop the
/// drag begins and this reports travel and flick speed for the slide.
final class SwipeBackRecognizer: UIGestureRecognizer {
    /// Where the first touch landed, in the recogniser's view.
    private(set) var start = CGPoint.zero
    /// Horizontal travel since the touch began, clamped at zero.
    private(set) var travel: CGFloat = 0
    /// Speed along x over the last move, points per second.
    private(set) var speedX: CGFloat = 0
    /// Called with the starting point: true means "not for me" (the edge band, a carousel).
    var refusesStart: ((CGPoint) -> Bool)?
    private var failed = false
    private var ownership = SwipeTouchOwnership()
    private var lastX: CGFloat = 0
    private var lastTime: TimeInterval = 0

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesBegan(touches, with: event)
        guard state == .possible, !failed, touches.count == 1,
              let touch = touches.first, let view else {
            failed = true
            state = .failed
            return
        }
        let point = touch.location(in: view)
        start = point
        lastX = point.x
        lastTime = touch.timestamp
        // Touch ownership is decided once, here, at the first touch. If it is ours to refuse, the
        // latch keeps refusing even after the finger drags outside the composer.
        let refused = refusesStart?(point) == true
        if !ownership.start(isProtected: refused) {
            failed = true
            state = .failed
        }
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesMoved(touches, with: event)
        guard !failed, let touch = touches.first, let view else { return }
        let point = touch.location(in: view)
        let dx = point.x - start.x
        let dy = point.y - start.y

        if state == .possible {
            // A vertical drag belongs to the transcript; a leftward one is not ours either.
            switch ComposerGesturePolicy.dragAxes(dx: dx, dy: dy) {
            case .vertical, .horizontalLeft:
                failed = true; state = .failed; return
            case .horizontalRight:
                travel = dx
                state = .began
            case .undecided:
                break
            }
        } else if state == .began || state == .changed {
            let dt = touch.timestamp - lastTime
            if dt > 0.001 { speedX = (point.x - lastX) / CGFloat(dt) }
            travel = max(0, dx)
            state = .changed
        }
        lastX = point.x
        lastTime = touch.timestamp
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesEnded(touches, with: event)
        if !failed, state == .began || state == .changed {
            if let touch = touches.first, let view {
                travel = max(0, touch.location(in: view).x - start.x)
                // A stationary finger sends no moves. Expire the last flick after a pause.
                if touch.timestamp - lastTime > 0.1 { speedX = 0 }
            }
            state = .ended
        } else {
            failed = true
            state = .failed
        }
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        super.touchesCancelled(touches, with: event)
        if !failed, state == .began || state == .changed {
            state = .cancelled
        } else {
            failed = true
            state = .failed
        }
    }

    override func reset() {
        super.reset()
        failed = false
        ownership.reset()
        travel = 0
        speedX = 0
    }
}

/// The swipe back, from anywhere on the page and driven by the finger.
///
/// The chat hides its navigation bar and draws its own chrome; that takes UIKit's pop gestures
/// with it. So this owns the gesture: `SwipeBackRecognizer` for a drag from anywhere, plus a
/// `UIScreenEdgePanGestureRecognizer` for the left-edge band, the edge band being refused by the
/// custom recogniser so the two never compete. Both drive one `UIPercentDrivenInteractiveTransition`
/// with `SlidePopAnimator` — the chat follows the drag and the bot list slides in with a parallax
/// and a dim, then the release either finishes the pop or springs back.
///
/// - **The transcript's scroll pan waits for ours** (`require(toFail:)`, re-applied by a small
///   poll because the scroll view appears after the screen does). A vertical drag fails our
///   recogniser at once, so scrolling is unaffected.
/// - **The navigation controller's delegate is proxied** so only this pop gets the finger-tracked
///   animator; every other navigation animation still goes to SwiftUI's own delegate.
/// - `cancelsTouchesInView = false` keeps taps and the transcript's own gestures alive.
struct PopGestureEnabler: UIViewControllerRepresentable {
    /// Off while something is covering the page — the bot's own sheet, which has its own way out.
    var enabled: Bool = true

    func makeUIViewController(context: Context) -> UIViewController { Probe() }

    func updateUIViewController(_ controller: UIViewController, context: Context) {
        (controller as? Probe)?.setEnabled(enabled)
    }

    final class Probe: UIViewController, UIGestureRecognizerDelegate {
        private weak var host: UIView?
        private weak var swipe: SwipeBackRecognizer?
        private weak var edgePan: UIScreenEdgePanGestureRecognizer?
        private var isWanted = true

        /// The interaction controller of the pop currently following the finger. Kept alive until
        /// the next drag starts: UIKit holds it for the transition's lifetime.
        private(set) var interactive: UIPercentDrivenInteractiveTransition?
        /// True only for the synchronous `popViewController(animated:)` call that starts an
        /// interactive pop; the delegate proxy checks it to know which pop this is.
        private(set) var startingInteractivePop = false
        private let delegateProxy = NavigationDelegateProxy()
        /// Strong on purpose: UIKit holds its delegate weakly, and letting SwiftUI's delegate
        /// deallocate while the proxy is in front would silence SwiftUI's own navigation updates.
        private var previousDelegate: UINavigationControllerDelegate?

        /// Scroll views already made to wait for our recogniser (see `claimScrollPans`).
        private var claimedScrolls = Set<ObjectIdentifier>()
        private var pollTimer: Timer?

        override func didMove(toParent parent: UIViewController?) {
            super.didMove(toParent: parent)
            install()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            install()
            startPolling()
        }

        override func willMove(toParent parent: UIViewController?) {
            super.willMove(toParent: parent)
            guard parent == nil else { return }
            teardown()
            navigationController?.interactivePopGestureRecognizer?.isEnabled = true
        }

        func setEnabled(_ wanted: Bool) {
            isWanted = wanted
            swipe?.isEnabled = wanted
            edgePan?.isEnabled = wanted
            // SwiftUI can reset its delegate on its own updates: keep the proxy in front.
            rearmDelegate()
        }

        private func install() {
            guard swipe == nil, let navigation = navigationController,
                  let target = navigation.view
            else { return }

            let custom = SwipeBackRecognizer(target: self, action: #selector(handleSwipe(_:)))
            custom.cancelsTouchesInView = false
            custom.delaysTouchesBegan = false
            custom.delegate = self
            custom.isEnabled = isWanted
            custom.refusesStart = { [weak self] point in
                guard let self, let host = self.host else { return false }
                return self.refusesNavigationStart(at: point, in: host)
            }
            target.addGestureRecognizer(custom)
            swipe = custom

            let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(handleEdge(_:)))
            edge.edges = .left
            edge.cancelsTouchesInView = false
            edge.delaysTouchesBegan = false
            edge.delegate = self
            edge.isEnabled = isWanted
            target.addGestureRecognizer(edge)
            edgePan = edge

            host = target
            // Ours are the only pops: the system's two (including iOS 26's content pop) stay off,
            // or a drag starts two transitions at once.
            navigation.interactivePopGestureRecognizer?.isEnabled = false
            if #available(iOS 26.0, *) {
                navigation.interactiveContentPopGestureRecognizer?.isEnabled = false
            }
            rearmDelegate()
            claimScrollPans()
            startPolling()
        }

        private func rearmDelegate() {
            guard let navigation = navigationController, isOnTop() else { return }
            let current = navigation.delegate
            if current === delegateProxy { return }
            if let other = current as? NavigationDelegateProxy {
                // A screen that is no longer on top still has its proxy in front: take over from
                // it rather than chaining proxies behind each other (a chain that can loop back
                // on itself during fast switching and blow the stack).
                previousDelegate = other.previous
                other.previous = nil
                other.owner = nil
            } else {
                previousDelegate = current
            }
            delegateProxy.owner = self
            delegateProxy.previous = previousDelegate
            navigation.delegate = delegateProxy
        }

        /// Whether this enabler is inside the screen that is actually on top of the stack.
        /// Only the visible chat may own the navigation controller's delegate or claim pans.
        private func isOnTop() -> Bool {
            guard let navigation = navigationController,
                  let top = navigation.topViewController
            else { return false }
            var candidate: UIView? = viewIfLoaded
            while let current = candidate {
                if current === top.view { return true }
                candidate = current.superview
            }
            return false
        }

        private func startPolling() {
            guard pollTimer == nil, navigationController != nil else { return }
            let t = Timer(timeInterval: 0.25, target: self, selector: #selector(poll),
                          userInfo: nil, repeats: true)
            RunLoop.main.add(t, forMode: .common)
            pollTimer = t
        }

        @objc private func poll() {
            guard isOnTop() else { return }
            claimScrollPans()
            rearmDelegate()
        }

        private func teardown() {
            pollTimer?.invalidate(); pollTimer = nil
            if let swipe { host?.removeGestureRecognizer(swipe) }
            swipe = nil
            if let edgePan { host?.removeGestureRecognizer(edgePan) }
            edgePan = nil
            if let navigation = navigationController, navigation.delegate === delegateProxy {
                navigation.delegate = previousDelegate
                previousDelegate = nil
            }
        }

        // MARK: Interactive pop

        private func width() -> CGFloat { max(1, host?.bounds.width ?? 1) }

        /// Starts the finger-tracked pop: the transition begins at 0% and waits for updates.
        private func beginPop() {
            guard interactive == nil, startingInteractivePop == false,
                  let navigation = navigationController,
                  navigation.viewControllers.count > 1,
                  // Never start a pop on top of a push or pop still running: UIKit has no
                  // transition to attach the interaction controller to and the stack breaks.
                  navigation.transitionCoordinator == nil
            else { return }
            let t = UIPercentDrivenInteractiveTransition()
            t.completionCurve = .easeOut
            interactive = t
            startingInteractivePop = true
            navigation.popViewController(animated: true)
            startingInteractivePop = false
        }

        private func updatePop(progress: CGFloat) {
            interactive?.update(min(max(progress, 0), 1))
        }

        private func endPop(travel: CGFloat, speedX: CGFloat) {
            guard let t = interactive else { return }
            let commit = travel > width() * 0.3 || speedX > 600
            // `interactive` stays alive until the transition reports completion (see
            // `popTransitionFinished`): UIKit does not retain the interaction controller for us.
            if commit { t.finish() } else { t.cancel() }
        }

        private func abortPop() {
            interactive?.cancel()
        }

        /// The slide animator finished (completed or cancelled): the interaction controller can go.
        ///
        /// A completed pop happened in UIKit, behind SwiftUI's back: `popViewController` on the
        /// navigation controller does not shrink `NavigationStack`'s bound path, so the path stayed
        /// `[bot]` while the list was what you saw. Tapping that same row then removed and re-added
        /// the same bot (no net change, no push), leaving the row on "Opening…" with dead taps.
        /// The stack's owner listens for this and drops the last element, so the path and UIKit
        /// agree again. Cancelled pops changed nothing and post nothing.
        func popTransitionFinished(completed: Bool) {
            interactive = nil
            guard completed else { return }
            NotificationCenter.default.post(name: .duneSwipePopCompleted, object: nil)
        }

        // MARK: Handlers

        /// The left-edge band, driven the same way as the full-screen drag.
        @objc private func handleEdge(_ recognizer: UIScreenEdgePanGestureRecognizer) {
            guard let view = host else { return }
            switch recognizer.state {
            case .began:
                beginPop()
            case .changed:
                let dx = recognizer.translation(in: view).x
                updatePop(progress: dx / width())
            case .ended:
                let t = recognizer.translation(in: view)
                let v = recognizer.velocity(in: view)
                guard t.x > 0, abs(t.x) > abs(t.y) else { abortPop(); return }
                endPop(travel: t.x, speedX: v.x)
            case .cancelled, .failed:
                abortPop()
            default:
                break
            }
        }

        @objc private func handleSwipe(_ recognizer: SwipeBackRecognizer) {
            switch recognizer.state {
            case .began:
                beginPop()
            case .changed:
                updatePop(progress: recognizer.travel / width())
            case .ended:
                endPop(travel: recognizer.travel, speedX: recognizer.speedX)
            case .cancelled, .failed:
                abortPop()
            default:
                break
            }
        }

        // MARK: Protected composer starts

        private func protectedRects(in host: UIView) -> [CGRect] {
            ComposerGestureRegistry.shared.protectedRects(
                inHost: host,
                topView: navigationController?.topViewController?.view)
        }

        /// True when the touch that landed at `point` (host coordinates) belongs to the composer's
        /// text editing/interactive region or its selection-handle margin.
        private func isProtectedTouch(at point: CGPoint, in host: UIView, includeHorizontal: Bool) -> Bool {
            let hit = host.hitTest(point, with: nil)
            let textInput = ComposerGestureRegistry.isTextInputChrome(hit)
            let horizontal = includeHorizontal && (hit.map { Self.inHorizontalScroll($0) } ?? false)
            let regions = protectedRects(in: host)
            if includeHorizontal {
                return ComposerGesturePolicy.shouldRefuseFullScreenStart(
                    point: point, hostBounds: host.bounds, regions: regions,
                    hitIsTextInput: textInput, hitInHorizontalScroll: horizontal)
            }
            return ComposerGesturePolicy.shouldRejectEdgeTouch(
                point: point, hostBounds: host.bounds, regions: regions,
                hitIsTextInput: textInput)
        }

        private func refusesNavigationStart(at point: CGPoint, in host: UIView) -> Bool {
            isProtectedTouch(at: point, in: host, includeHorizontal: true)
        }

        // MARK: UIGestureRecognizerDelegate

        /// Touch-receive rejection for both recognisers. The edge recogniser has no custom
        /// touchesBegan, so this delegate check is its first-touch ownership decision.
        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldReceive touch: UITouch) -> Bool {
            guard let host else { return true }
            let point = touch.location(in: host)
            if gestureRecognizer === edgePan {
                return !isProtectedTouch(at: point, in: host, includeHorizontal: false)
            }
            if gestureRecognizer === swipe {
                return !refusesNavigationStart(at: point, in: host)
            }
            return true
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer) -> Bool {
            // Permissive like the build that worked on device: never block the transcript's own pan.
            true
        }

        /// Makes every vertically scrolling view in the page wait for our recogniser, so the
        /// transcript's scroll pan cannot swallow a rightward drag. A vertical drag fails ours at
        /// once, so scrolling is unaffected. Called by the poll as the hierarchy settles.
        private func claimScrollPans() {
            guard let swipe, let root = host else { return }
            let topView = navigationController?.topViewController?.view
            func walk(_ view: UIView) {
                if let scroll = view as? UIScrollView,
                   !(scroll.contentSize.width > scroll.bounds.width + 4) {
                    // Native text editing has priority: never make the editor's own scroll pan
                    // wait for the navigation recogniser, and never claim a scroll inside the
                    // composer container (attachment strip, multiline draft).
                    let isEditor = scroll is UITextView
                        || ComposerGestureRegistry.isTextInputChrome(scroll)
                        || ComposerGestureRegistry.shared.isInsideComposerContainer(
                            scroll, inHost: root, topView: topView)
                    if !isEditor {
                        let id = ObjectIdentifier(scroll)
                        if !claimedScrolls.contains(id) {
                            claimedScrolls.insert(id)
                            scroll.panGestureRecognizer.require(toFail: swipe)
                        }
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
    }
}

/// Forwards everything to the delegate SwiftUI installed, and answers the two pop questions
/// itself — but only for the interactive pop the swipe is driving.
private final class NavigationDelegateProxy: NSObject, UINavigationControllerDelegate {
    weak var owner: PopGestureEnabler.Probe?
    /// Strong: this proxy is the only thing holding SwiftUI's delegate while it is in front.
    var previous: UINavigationControllerDelegate?

    @objc func navigationController(_ navigationController: UINavigationController,
                                    animationControllerFor operation: UINavigationController.Operation,
                                    from fromVC: UIViewController,
                                    to toVC: UIViewController) -> UIViewControllerAnimatedTransitioning? {
        if operation == .pop, owner?.startingInteractivePop == true {
            let animator = SlidePopAnimator()
            animator.onComplete = { [weak owner] finished in owner?.popTransitionFinished(completed: finished) }
            return animator
        }
        return previous?.navigationController?(navigationController,
                                              animationControllerFor: operation,
                                              from: fromVC,
                                              to: toVC)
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
final class SlidePopAnimator: NSObject, UIViewControllerAnimatedTransitioning {
    /// Called once the transition has completed, with whether it finished (false when cancelled),
    /// so the interaction controller can be released and a real pop can sync SwiftUI's path.
    var onComplete: ((Bool) -> Void)?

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
            let finished = !transitionContext.transitionWasCancelled
            transitionContext.completeTransition(finished)
            self.onComplete?(finished)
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

extension Notification.Name {
    /// Posted by the swipe back once a finger-tracked pop actually completed. The `NavigationStack`
    /// that owns the path drops its last element on it (see `PopGestureEnabler.Probe`).
    static let duneSwipePopCompleted = Notification.Name("dune.swipePopCompleted")
}
