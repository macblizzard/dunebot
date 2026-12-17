import Foundation
import QuartzCore
#if os(iOS)
import UIKit
#endif

/// Coalesces model changes to at most one delivery per display frame.
///
/// On iOS a `CADisplayLink` added to `.main` `.common`
/// run-loop mode so it also fires while the user scrolls, capped at 30 Hz
/// (`preferredFrameRateRange` 20–30) so a 120 Hz ProMotion screen does not rebuild four times per
/// frame. The link pauses the moment a scheduled delivery fires — `schedule()` resumes it — so an
/// idle turn costs nothing.
///
/// macOS has no `CADisplayLink(target:selector:)` initializer (only `NSView`/`NSScreen`
/// `displayLink(target:selector:)`), so the macOS path uses a one-shot `Timer` in `.common` mode
/// at the same 30 Hz cadence and lets SwiftUI's render loop coalesce the rest.
///
/// Main-actor isolated: the link/timer fires on the main run loop and the action it calls mutates
/// `AppModel` state.
@MainActor
public final class FrameCoalescer: NSObject {
    private let action: () -> Void
    private var isScheduled = false

    #if os(iOS)
    private var link: CADisplayLink?
    #else
    private var timer: Timer?
    #endif

    public init(action: @escaping () -> Void) {
        self.action = action
        super.init()
    }

    /// Ask for one delivery on the next frame. Repeated calls before that frame collapse into one.
    public func schedule() {
        guard !isScheduled else { return }
        isScheduled = true
        #if os(iOS)
        if link == nil {
            let l = CADisplayLink(target: self, selector: #selector(tick))
            // Deltas flush >=33 ms apart: at most one layout per frame, without rebuilding a
            // 120 Hz display four times in the same interval.
            l.preferredFrameRateRange = CAFrameRateRange(minimum: 20, maximum: 30, preferred: 30)
            l.add(to: .main, forMode: .common)
            link = l
        }
        link?.isPaused = false
        #else
        timer?.invalidate()
        let t = Timer(timeInterval: 1.0 / 30.0,
                      target: self, selector: #selector(tick),
                      userInfo: nil, repeats: false)
        RunLoop.main.add(t, forMode: .common)
        timer = t
        #endif
    }

    /// Drop a pending delivery — the caller is publishing the final value itself.
    public func cancel() {
        guard isScheduled else { return }
        isScheduled = false
        pause()
    }

    /// Deliver now (tests). No-op when nothing was scheduled.
    public func fire() {
        tick()
    }

    @objc private func tick() {
        pause()
        guard isScheduled else { return }
        isScheduled = false
        action()
    }

    private func pause() {
        #if os(iOS)
        link?.isPaused = true
        #else
        timer?.invalidate()
        timer = nil
        #endif
    }
}
