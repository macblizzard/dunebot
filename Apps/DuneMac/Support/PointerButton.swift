import AppKit
import SwiftUI

/// A drawn control whose whole box is both the pointer's target and the press's target.
///
/// The appearance stays in SwiftUI; a transparent `NSView` laid over it returns itself from
/// `hitTest`, so every pixel — corners and centre — is the press target, and it installs its own
/// `NSTrackingArea` so it hears both crossings. A `Menu`/`Button` cannot do this near a scroll view:
/// the cell resolves the press through the label's content shape and misses the centre.
struct PointerButton: NSViewRepresentable {
    var label: String
    var tooltip: String?
    var onHover: (Bool) -> Void
    var onPress: () -> Void

    func makeNSView(context: Context) -> NSView {
        let view = PressView()
        view.onHover = onHover
        view.onPress = onPress
        view.setAccessibilityRole(.button)
        view.setAccessibilityLabel(label)
        view.toolTip = tooltip
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        guard let view = nsView as? PressView else { return }
        view.onHover = onHover
        view.onPress = onPress
        view.setAccessibilityLabel(label)
        view.toolTip = tooltip
    }

    static func dismantleNSView(_ nsView: NSView, coordinator: Coordinator) {
        (nsView as? PressView)?.onHover = nil
        (nsView as? PressView)?.onPress = nil
    }

    final class PressView: NSView {
        var onHover: ((Bool) -> Void)?
        var onPress: (() -> Void)?

        private var area: NSTrackingArea?
        private var reported: Bool?
        private var windowTokens: [NSObjectProtocol] = []

        override var isOpaque: Bool { false }

        /// The whole box, corners included. AppKit hands this a point in the *superview's*
        /// coordinates, so convert before comparing against our own bounds.
        override func hitTest(_ point: NSPoint) -> NSView? {
            guard let superview else { return self }
            return bounds.contains(convert(point, from: superview)) ? self : nil
        }

        /// A click here must not steal focus from the composer mid-typing.
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

        override func mouseDown(with event: NSEvent) { onPress?() }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let installed = area { removeTrackingArea(installed) }
            let area = NSTrackingArea(
                rect: .zero,
                options: [.mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect],
                owner: self,
                userInfo: nil
            )
            addTrackingArea(area)
            self.area = area
            // Installed mid-hover: no crossing is coming, so read the pointer once — one runloop
            // turn later, because this runs inside a layout pass and writes SwiftUI state.
            DispatchQueue.main.async { [weak self] in self?.syncToPointer() }
        }

        override func mouseEntered(with event: NSEvent) { report(true) }
        override func mouseExited(with event: NSEvent) { report(false) }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            removeWindowObservers()
            guard let window else { reported = nil; return }
            let center = NotificationCenter.default
            windowTokens = [
                center.addObserver(forName: NSWindow.didResignKeyNotification,
                                   object: window, queue: .main) { [weak self] _ in
                    self?.report(false)
                },
                center.addObserver(forName: NSWindow.didBecomeKeyNotification,
                                   object: window, queue: .main) { [weak self] _ in
                    self?.syncToPointer()
                },
                // A menu opens in its own window: the pointer leaves this box and comes back, and
                // neither edge is guaranteed to deliver a crossing. Read both instead.
                center.addObserver(forName: NSMenu.didBeginTrackingNotification,
                                   object: nil, queue: .main) { [weak self] _ in
                    self?.report(false)
                    self?.reported = nil
                },
                center.addObserver(forName: NSMenu.didEndTrackingNotification,
                                   object: nil, queue: .main) { [weak self] _ in
                    self?.reported = nil
                    DispatchQueue.main.async { self?.syncToPointer() }
                },
            ]
            syncToPointer()
        }

        private func syncToPointer() {
            guard let window, window.isKeyWindow else { return }
            report(bounds.contains(convert(window.mouseLocationOutsideOfEventStream, from: nil)))
        }

        private func report(_ inside: Bool) {
            guard reported != inside else { return }
            reported = inside
            onHover?(inside)
        }

        private func removeWindowObservers() {
            let center = NotificationCenter.default
            for token in windowTokens { center.removeObserver(token) }
            windowTokens = []
        }

        deinit { removeWindowObservers() }
    }
}
