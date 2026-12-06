import AppKit
import SwiftUI

// MARK: - Scroll movement

/// Reports every movement of the enclosing scroll view, for state a scroll invalidates.
///
/// SwiftUI sends `onHover(false)` when the pointer leaves a row, but not when the row leaves
/// the pointer: scrolling a list under a resting cursor moves the rows past it and delivers no
/// exit. A list that keeps one hovered key then holds the key of a row that has scrolled away,
/// and the fill stays on a row the pointer is nowhere near — which a reader reads as two
/// selected rows. `onScrollPhaseChange` answers this, but it is newer than this app's floor
/// (macOS 14), so the fact is read from AppKit: the clip view's bounds, the way
/// `ScrollViewportProbe` reads them.
///
/// Placed inside the scroll content, because `enclosingScrollView` is nil outside it.
struct ScrollMovementReporter: NSViewRepresentable {
    var onChange: () -> Void

    func makeNSView(context: Context) -> ProbeView { ProbeView(onChange: onChange) }

    func updateNSView(_ view: ProbeView, context: Context) {
        view.onChange = onChange
        view.attach()
    }

    final class ProbeView: NSView {
        var onChange: (() -> Void)?
        private var observer: NSObjectProtocol?

        init(onChange: @escaping () -> Void) {
            self.onChange = onChange
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not from a nib") }

        /// Not a hit target: the rows in front of it keep every press.
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window == nil { detach() } else { attach() }
        }

        deinit { detach() }

        /// The scroll view is not a superview yet when the probe is made, so this is retried
        /// from both the move and the update — as `KeyboardScrollProbe` does.
        func attach() {
            guard let scroll = enclosingScrollView else {
                DispatchQueue.main.async { [weak self] in self?.attach() }
                return
            }
            guard observer == nil else { return }

            let clip = scroll.contentView
            clip.postsBoundsChangedNotifications = true
            observer = NotificationCenter.default.addObserver(
                forName: NSView.boundsDidChangeNotification, object: clip, queue: .main
            ) { [weak self] _ in
                self?.onChange?()
            }
        }

        private func detach() {
            if let observer { NotificationCenter.default.removeObserver(observer) }
            observer = nil
        }
    }
}

extension View {
    /// Runs `action` whenever the enclosing scroll view moves. Used by a list that keeps one hovered
    /// key: the key has to be dropped the moment the rows move under the pointer, because no row
    /// will send the exit (`ScrollMovementReporter` has the argument).
    func reportingScrollMovement(_ action: @escaping () -> Void) -> some View {
        background(ScrollMovementReporter(onChange: action))
    }
}
