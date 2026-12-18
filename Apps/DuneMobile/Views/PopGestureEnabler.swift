import SwiftUI
import UIKit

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
        if refusesStart?(point) == true {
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
            if abs(dy) > 14 && abs(dy) >= abs(dx) { failed = true; state = .failed; return }
            if dx < -12 && abs(dx) > abs(dy) { failed = true; state = .failed; return }
            if dx > 12 && abs(dx) > abs(dy) {
                travel = dx
                state = .began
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
        travel = 0
        speedX = 0
    }
}

/// The swipe back, from anywhere on the page and following the finger.
///
/// The chat hides its navigation bar and draws its own chrome; that takes UIKit's pop gestures
/// with it. So this owns the gesture: `SwipeBackRecognizer` for a drag from anywhere, plus the
/// proven `UIScreenEdgePanGestureRecognizer` for the left-edge band (the build that worked on
/// device), the edge band being refused by the custom recogniser so the two never compete.
///
/// - **The transcript's scroll pan waits for ours** (`require(toFail:)`, re-applied by a small
///   poll because the scroll view appears after the screen does). A vertical drag fails our
///   recogniser at once, so scrolling is unaffected; a rightward drag begins ours and the scroll
///   view never sees it.
/// - **The slide is our own view transforms**: the chat moves right by the drag, the previous
///   screen sits underneath sliding in from a quarter width left with a dim that lifts as it
///   arrives. On release it finishes and pops without animation (the screens already look like
///   the pop's end state), or springs back.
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

        /// Views taking part in the finger-tracked slide while a drag is live.
        private weak var dragFrom: UIView?
        private weak var dragTo: UIView?
        private weak var dragDim: UIView?
        private var dragging = false
        /// Scroll views already made to wait for our recogniser (see `claimScrollPans`).
        private var claimedScrolls = Set<ObjectIdentifier>()
        private var pollTimer: Timer?

        // Debug HUD (temporary): what fired while trying the swipe.
        private weak var hud: UILabel?
        private var edgeBegan = 0, edgeEnded = 0, swipeBegan = 0, swipeEnded = 0
        private var lastTravel: CGFloat = 0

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
                // The left-edge band is the edge recogniser's own path.
                if point.x < 28 { return true }
                // A horizontally scrollable strip inside the page (attachment chips) owns its drags.
                if let hit = host.hitTest(point, with: nil), Probe.inHorizontalScroll(hit) { return true }
                return false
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
            // Ours are the only pops: the system's two (including iOS 26's content pop) stay off.
            navigation.interactivePopGestureRecognizer?.isEnabled = false
            if #available(iOS 26.0, *) {
                navigation.interactiveContentPopGestureRecognizer?.isEnabled = false
            }
            installHUD(on: target)
            claimScrollPans()
            startPolling()
        }

        private func startPolling() {
            guard pollTimer == nil, navigationController != nil else { return }
            let t = Timer(timeInterval: 0.25, target: self, selector: #selector(poll),
                          userInfo: nil, repeats: true)
            RunLoop.main.add(t, forMode: .common)
            pollTimer = t
        }

        @objc private func poll() {
            claimScrollPans()
            refreshHUD()
        }

        private func teardown() {
            pollTimer?.invalidate(); pollTimer = nil
            dragging = false
            dragDim?.removeFromSuperview(); dragDim = nil
            dragTo?.removeFromSuperview(); dragTo?.transform = .identity; dragTo = nil
            dragFrom?.transform = .identity; dragFrom = nil
            if let swipe { host?.removeGestureRecognizer(swipe) }
            swipe = nil
            if let edgePan { host?.removeGestureRecognizer(edgePan) }
            edgePan = nil
            hud?.removeFromSuperview(); hud = nil
        }

        // MARK: Debug HUD (temporary)

        private func installHUD(on target: UIView) {
            let label = UILabel()
            label.font = .monospacedSystemFont(ofSize: 10, weight: .medium)
            label.textColor = .white
            label.backgroundColor = UIColor.black.withAlphaComponent(0.6)
            label.numberOfLines = 0
            label.isUserInteractionEnabled = false
            label.frame = CGRect(x: 6, y: 60, width: 300, height: 46)
            target.addSubview(label)
            hud = label
            refreshHUD()
        }

        private func refreshHUD() {
            guard let label = hud else { return }
            let vcs = navigationController?.viewControllers.count ?? -1
            label.text = "vcs \(vcs) sc \(claimedScrolls.count) en \(isWanted ? 1 : 0)\n"
                + "swipe \(swipeBegan)/\(swipeEnded) dx \(Int(lastTravel))\n"
                + "edge \(edgeBegan)/\(edgeEnded)"
            label.sizeToFit()
            label.frame.size.width = 300
            label.frame.size.height = 46
            label.superview?.bringSubviewToFront(label)
        }

        // MARK: Drag

        /// The edge band's pop: unchanged from the build that worked on device.
        @objc private func handleEdge(_ recognizer: UIScreenEdgePanGestureRecognizer) {
            if recognizer.state == .began { edgeBegan += 1; refreshHUD() }
            guard recognizer.state == .ended else {
                if recognizer.state == .failed || recognizer.state == .cancelled { refreshHUD() }
                return
            }
            edgeEnded += 1
            refreshHUD()
            guard let view = host, let navigation = navigationController,
                  navigation.viewControllers.count > 1, !dragging
            else { return }
            let t = recognizer.translation(in: view)
            guard t.x > 60, abs(t.x) > abs(t.y) else { return }
            navigation.popViewController(animated: true)
        }

        @objc private func handleSwipe(_ recognizer: SwipeBackRecognizer) {
            switch recognizer.state {
            case .began:
                swipeBegan += 1
                lastTravel = recognizer.travel
                refreshHUD()
                beginDrag()
            case .changed:
                lastTravel = recognizer.travel
                refreshHUD()
                updateDrag(travel: recognizer.travel)
            case .ended:
                swipeEnded += 1
                lastTravel = recognizer.travel
                refreshHUD()
                endDrag(travel: recognizer.travel, speed: recognizer.speedX)
            case .cancelled, .failed:
                cancelDrag()
            default:
                break
            }
        }

        private func beginDrag() {
            guard !dragging, let navigation = navigationController,
                  let canvas = navigation.view
            else { return }
            let vcs = navigation.viewControllers
            guard vcs.count > 1 else { return }

            let from = vcs[vcs.count - 1].view!
            let to = vcs[vcs.count - 2].view!
            let holder = from.superview ?? canvas
            let bounds = holder.bounds
            guard bounds.width > 0 else { return }

            // The previous screen sits under the chat, a quarter width left, and slides in more
            // slowly than the chat leaves — the system's quarter-slide feel.
            to.removeFromSuperview()
            holder.insertSubview(to, belowSubview: from)
            to.frame = bounds
            to.transform = CGAffineTransform(translationX: -bounds.width * 0.3, y: 0)

            let dim = UIView(frame: bounds)
            dim.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            dim.backgroundColor = UIColor.black.withAlphaComponent(0.22)
            dim.isUserInteractionEnabled = false
            holder.insertSubview(dim, aboveSubview: to)

            dragFrom = from
            dragTo = to
            dragDim = dim
            dragging = true
        }

        private func updateDrag(travel: CGFloat) {
            guard dragging, let from = dragFrom, let to = dragTo, let host else { return }
            let w = host.bounds.width
            guard w > 0 else { return }
            let dx = min(max(0, travel), w)
            let progress = dx / w
            from.transform = CGAffineTransform(translationX: dx, y: 0)
            to.transform = CGAffineTransform(translationX: -w * 0.3 + dx * 0.3, y: 0)
            dragDim?.alpha = 1 - progress
        }

        private func endDrag(travel: CGFloat, speed: CGFloat) {
            guard dragging, let navigation = navigationController,
                  let host, let from = dragFrom, let to = dragTo
            else { return }
            let w = host.bounds.width
            let dx = max(0, travel)
            let commit = dx > w * 0.3 || speed > 600
            dragging = false

            if commit {
                UIView.animate(withDuration: 0.26, delay: 0,
                               options: [.curveEaseOut, .allowUserInteraction]) {
                    from.transform = CGAffineTransform(translationX: w, y: 0)
                    to.transform = .identity
                    self.dragDim?.alpha = 0
                } completion: { _ in
                    self.finishPop(navigation)
                }
            } else {
                UIView.animate(withDuration: 0.22, delay: 0,
                               options: [.curveEaseOut, .allowUserInteraction]) {
                    from.transform = .identity
                    to.transform = CGAffineTransform(translationX: -w * 0.3, y: 0)
                    self.dragDim?.alpha = 1
                } completion: { _ in
                    self.restoreAfterCancel()
                }
            }
        }

        private func finishPop(_ navigation: UINavigationController) {
            // Both screens already look like the pop's end state: drop the dragged copies and let
            // UIKit pop without animating, so the next layout is the finished one.
            dragDim?.removeFromSuperview(); dragDim = nil
            dragTo?.removeFromSuperview(); dragTo?.transform = .identity; dragTo = nil
            dragFrom?.transform = .identity; dragFrom = nil
            _ = navigation.popViewController(animated: false)
        }

        private func cancelDrag() {
            guard dragging, let from = dragFrom, let to = dragTo, let host else { return }
            let w = host.bounds.width
            dragging = false
            UIView.animate(withDuration: 0.2, delay: 0,
                           options: [.curveEaseOut, .allowUserInteraction]) {
                from.transform = .identity
                to.transform = CGAffineTransform(translationX: -w * 0.3, y: 0)
                self.dragDim?.alpha = 1
            } completion: { _ in
                self.restoreAfterCancel()
            }
        }

        private func restoreAfterCancel() {
            dragDim?.removeFromSuperview(); dragDim = nil
            dragTo?.removeFromSuperview(); dragTo?.transform = .identity; dragTo = nil
            dragFrom?.transform = .identity; dragFrom = nil
        }

        // MARK: UIGestureRecognizerDelegate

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
            func walk(_ view: UIView) {
                if let scroll = view as? UIScrollView,
                   !(scroll.contentSize.width > scroll.bounds.width + 4) {
                    let id = ObjectIdentifier(scroll)
                    if !claimedScrolls.contains(id) {
                        claimedScrolls.insert(id)
                        scroll.panGestureRecognizer.require(toFail: swipe)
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
