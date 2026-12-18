import SwiftUI
import UIKit

/// The swipe back, from anywhere on the page and following the finger.
///
/// The chat hides its navigation bar and draws its own chrome; that takes UIKit's pop gestures
/// with it, and on iOS 26 neither the edge pop nor the content pop could be revived from
/// SwiftUI — forcing them enabled changed nothing on device. So this owns the gesture: a
/// full-screen `UIPanGestureRecognizer` on the navigation controller's view that drives the
/// slide itself.
///
/// Two mechanics make that reliable:
///
/// - **The transcript's scroll pan waits for ours** (`require(toFail:)`, re-applied on every
///   update because the scroll view appears after the screen does). A vertical drag fails our
///   recogniser at once in `gestureRecognizerShouldBegin`, so scrolling is unaffected; a rightward
///   horizontal drag begins ours and the scroll view never sees it.
/// - **The slide is our own view transforms**: the chat moves right by the drag, the previous
///   screen (the bot list) sits underneath, sliding in from a quarter width left with a dim that
///   lifts as it arrives. On release it either finishes and pops without animation (the screens
///   already look exactly like the pop's end state), or springs back.
///
/// `cancelsTouchesInView = false` keeps taps and the transcript's own gestures alive.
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
        /// The recognised pre-26 edge pop (proven on device): kept as the edge band's own path so
        /// the left-edge swipe can never regress while the full-screen pan handles the middle.
        private weak var edgePan: UIScreenEdgePanGestureRecognizer?
        private var isWanted = true

        /// Views taking part in the finger-tracked slide while a drag is live.
        private weak var dragFrom: UIView?
        private weak var dragTo: UIView?
        private weak var dragDim: UIView?
        private var dragging = false
        /// Scroll views already made to wait for our recogniser (see `claimScrollPans`).
        private var claimedScrolls = Set<ObjectIdentifier>()
        private var lateClaimTimer: Timer?

        override func didMove(toParent parent: UIViewController?) {
            super.didMove(toParent: parent)
            install()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            install()
            scheduleLateClaim()
        }

        override func willMove(toParent parent: UIViewController?) {
            super.willMove(toParent: parent)
            guard parent == nil else { return }
            teardown()
            navigationController?.interactivePopGestureRecognizer?.isEnabled = true
        }

        func setEnabled(_ wanted: Bool) {
            isWanted = wanted
            pan?.isEnabled = wanted
            edgePan?.isEnabled = wanted
            // Cheap and idempotent: a screen update is the reliable moment the transcript's
            // scroll view exists, and the requirement has to be in place before the next drag.
            claimScrollPans()
        }

        private func install() {
            guard pan == nil, let navigation = navigationController,
                  let target = navigation.view
            else { return }

            let p = UIPanGestureRecognizer(target: self, action: #selector(handle(_:)))
            p.maximumNumberOfTouches = 1
            p.cancelsTouchesInView = false
            p.delaysTouchesBegan = false
            p.delegate = self
            p.isEnabled = isWanted
            target.addGestureRecognizer(p)

            host = target
            pan = p

            let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(handleEdge(_:)))
            edge.edges = .left
            edge.cancelsTouchesInView = false
            edge.delaysTouchesBegan = false
            edge.delegate = self
            edge.isEnabled = isWanted
            target.addGestureRecognizer(edge)
            edgePan = edge
            // Ours is the only pop: the system's two (including iOS 26's content pop) stay off,
            // or a drag starts two transitions at once.
            navigation.interactivePopGestureRecognizer?.isEnabled = false
            if #available(iOS 26.0, *) {
                navigation.interactiveContentPopGestureRecognizer?.isEnabled = false
            }
            claimScrollPans()
        }

        private func scheduleLateClaim() {
            guard lateClaimTimer == nil else { return }
            // A Timer on the main run loop (not an async closure): the transcript's scroll view
            // is built after the screen appears, and this catches it once.
            let timer = Timer(timeInterval: 0.7, target: self, selector: #selector(lateClaim),
                              userInfo: nil, repeats: false)
            RunLoop.main.add(timer, forMode: .common)
            lateClaimTimer = timer
        }

        @objc private func lateClaim() {
            lateClaimTimer = nil
            claimScrollPans()
        }

        private func teardown() {
            lateClaimTimer?.invalidate()
            lateClaimTimer = nil
            dragging = false
            dragDim?.removeFromSuperview(); dragDim = nil
            dragTo?.removeFromSuperview(); dragTo?.transform = .identity; dragTo = nil
            dragFrom?.transform = .identity; dragFrom = nil
            if let pan { host?.removeGestureRecognizer(pan) }
            pan = nil
            if let edgePan { host?.removeGestureRecognizer(edgePan) }
            edgePan = nil
        }

        // MARK: Drag

        /// The edge band's pop, unchanged from the build that worked on device: a completed
        /// left-edge drag pops.
        @objc private func handleEdge(_ recognizer: UIScreenEdgePanGestureRecognizer) {
            guard recognizer.state == .ended, let view = host,
                  let navigation = navigationController,
                  navigation.viewControllers.count > 1, !dragging
            else { return }
            let t = recognizer.translation(in: view)
            guard t.x > 60, abs(t.x) > abs(t.y) else { return }
            navigation.popViewController(animated: true)
        }

        @objc private func handle(_ recognizer: UIPanGestureRecognizer) {
            switch recognizer.state {
            case .began:
                beginDrag()
            case .changed:
                updateDrag(recognizer)
            case .ended:
                endDrag(recognizer)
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

        private func updateDrag(_ recognizer: UIPanGestureRecognizer) {
            guard dragging, let from = dragFrom, let to = dragTo, let host else { return }
            let w = host.bounds.width
            guard w > 0 else { return }
            let dx = min(max(0, recognizer.translation(in: host).x), w)
            let progress = dx / w
            from.transform = CGAffineTransform(translationX: dx, y: 0)
            to.transform = CGAffineTransform(translationX: -w * 0.3 + dx * 0.3, y: 0)
            dragDim?.alpha = 1 - progress
        }

        private func endDrag(_ recognizer: UIPanGestureRecognizer) {
            guard dragging, let navigation = navigationController,
                  let host, let from = dragFrom, let to = dragTo
            else { return }
            let w = host.bounds.width
            let dx = max(0, recognizer.translation(in: host).x)
            let velocity = recognizer.velocity(in: host).x
            let commit = dx > w * 0.3 || velocity > 600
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

        func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            guard isWanted, let navigation = navigationController,
                  navigation.viewControllers.count > 1
            else { return false }
            // The edge recogniser is a pan subclass and has its own direction check; it must not
            // be handed the full-screen pan's band rejection below.
            if recognizer is UIScreenEdgePanGestureRecognizer {
                return true
            }
            guard let pan = recognizer as? UIPanGestureRecognizer,
                  let view = host
            else { return false }
            // A horizontally scrollable strip inside the page (attachment chips) owns its drags.
            let location = pan.location(in: view)
            if let hit = view.hitTest(location, with: nil), Self.inHorizontalScroll(hit) {
                return false
            }
            // The left-edge band belongs to the edge recogniser above (the proven path).
            if location.x < 28 { return false }
            // Translation first, velocity only as a fallback: the pan threshold is already
            // crossed when UIKit asks, while velocity can still read zero on a slow drag.
            let t = pan.translation(in: view)
            if abs(t.x) + abs(t.y) > 1 {
                return t.x > 0 && abs(t.x) > abs(t.y)
            }
            let v = pan.velocity(in: view)
            return v.x > 0 && abs(v.x) > abs(v.y)
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer) -> Bool {
            // The transcript's own vertical pan may run alongside the swipe.
            otherGestureRecognizer.view is UIScrollView
        }

        /// Makes every scroll view in the page wait for this recogniser, so the transcript's
        /// scroll pan cannot swallow a rightward drag. A vertical drag fails ours at once, so
        /// scrolling is unaffected.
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
