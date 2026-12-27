import SwiftUI

/// One window language for every sheet in both apps.
///
/// Before this, each sheet chose its own background, colour scheme and corner radius, so the same app
/// showed a black-on-black sheet next to a grey one with square corners, and a Mac sheet could follow
/// the system appearance while the window behind it was dark (asked for 2026-11-15: "fix the windows
/// for all menu items for macOS and iOS so that they all seem harmonious to the apps design elements
/// and themes").
///
/// The rule is one modifier, applied where the sheet is *presented*, so a new sheet cannot forget it:
///
/// * the canvas behind every sheet, ignoring the safe area, so a short one is not a pale card on a
///   dark page;
/// * the palette's own appearance — `duneThemeChrome()` follows the active theme (dark for
///   Midnight and the dark palettes, light for Parchment), so a sheet can never draw a dark scheme
///   over a light palette or disagree with the window behind it;
/// * the same corner radius as every card (`Tokens.radiusGrouped`), and a matching presentation
///   background on iOS so the corners are not cut out of the system's grey.
///
/// Detents, sizes and titles stay with each sheet: those are *what* it is, not how it looks.
public struct DuneSheetChrome: ViewModifier {
    public init() {}

    public func body(content: Content) -> some View {
        content
            .background(Tokens.canvas.ignoresSafeArea())
            // The direction comes from the palette, not from a hardcoded dark. A dark scheme over
            // a light palette is the worst case: the system draws the navigation title, section
            // headers, footers and grouped row backgrounds its way (white text, near-black cards)
            // while the token text stays ink — a sheet that is illegible in two directions at once.
            // Reported on iOS Settings after the Parchment theme shipped.
            .duneThemeChrome()
            #if os(iOS)
            .presentationCornerRadius(Tokens.radiusGrouped)
            .presentationBackground(Tokens.canvas)
            // Every sheet gets the grabber, because every sheet can be swiped away. It used to be
            // per-sheet, so a screen could be dismissible and still look like a page — reported
            // 2026-11-16 ("some closes with swipe down some doesn't"). This modifier is applied at
            // every presentation site (pinned by `test_window_language`), so the affordance cannot
            // drift sheet by sheet either.
            .presentationDragIndicator(.visible)
            #endif
    }
}

public extension View {
    /// The house style for anything presented as a sheet. Apply at the presentation site.
    func duneSheetChrome() -> some View {
        modifier(DuneSheetChrome())
    }

    /// Swipe down on the sheet to close it.
    ///
    /// The system's own sheet drag competes with a scrollable body: with a `List` under the finger, a
    /// downward drag scrolls (and bounces back) instead of dismissing, so a sheet that is dismissible and
    /// looks dismissible still refuses to go — reported 2026-11-16 and again 2026-11-17 for exactly the
    /// three sheets whose bodies are long lists (Skills, Library, MCP).
    ///
    /// ## Why it is a gesture on the content, and not a strip over it
    ///
    /// The first version put a transparent 44 pt band at the top of the sheet with
    /// `.contentShape(Rectangle())` and a `highPriorityGesture`. It worked — and it made **Done dead**
    /// on all three sheets (reported 2026-12-01, on the shipped 0.1.715). A sheet's top 44 pt *is* its
    /// navigation bar: the band sat over the toolbar, took the hit test for the whole strip, and a
    /// button underneath never received a tap. A gesture that fails on a tap does not hand the touch
    /// back to a view that was never hit-tested. So the band is gone: the same downward drag is
    /// attached with `simultaneousGesture` to the content itself, which **competes with nothing** and
    /// covers nothing — taps still reach every button, rows still scroll, and a drag of more than 90 pt
    /// (or a flick the predictor says ends past 160) closes the sheet only when the drag begins in
    /// the top grab-handle region. A drag that starts mid-list belongs to the list's own scroll.
    ///
    /// Applied *inside* the sheet, on its root.
    /// - Parameter enabled: false while a form holds unsaved work, so a downward pull cannot
    ///   discard it. The caller pairs this with `.interactiveDismissDisabled` for the system drag.
    func duneSwipeToDismiss(enabled: Bool = true) -> some View {
        modifier(DuneSwipeToDismiss(isEnabled: enabled))
    }
}

/// See `duneSwipeToDismiss()`. iOS only: on macOS a sheet is a window with its own close control.
public struct DuneSwipeToDismiss: ViewModifier {
    @Environment(\.dismiss) private var dismiss
    private let isEnabled: Bool

    public init(isEnabled: Bool = true) {
        self.isEnabled = isEnabled
    }

    public func body(content: Content) -> some View {
        #if os(iOS)
        content.simultaneousGesture(
            DragGesture(minimumDistance: 12)
                .onEnded { value in
                    guard isEnabled else { return }
                    // Downwards only, and only from the sheet's top edge: a drag that begins in
                    // the middle of a long list belongs to the list's own scroll. The system drag
                    // still handles the grabber; this keeps the top-edge gesture without turning
                    // middle-of-list scrolling into an accidental dismissal.
                    guard value.startLocation.y >= 0, value.startLocation.y <= 96 else { return }
                    let travelled = value.translation.height
                    let fling = value.predictedEndTranslation.height
                    let shouldClose = travelled > 90 || (travelled > 0 && fling > 160)
                    if shouldClose { dismiss() }
                }
        )
        #else
        content
        #endif
    }
}
