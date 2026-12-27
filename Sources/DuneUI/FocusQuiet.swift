import SwiftUI
import Combine
#if os(macOS)
import AppKit
#endif

// MARK: - Focus

/// The app's one spelling for "this control is a control, not a Macintosh text field".
///
/// macOS draws its keyboard focus ring in the accent blue — the same blue `Tokens.accent`
/// spends on `DuneButton(kind: .primary)` — around every focusable control that holds
/// keyboard focus: a `Button` in any style, a `Picker`, a `Toggle`, a `Menu`, and it lands on
/// the first focusable control in a window the moment it opens. No chrome in Dunebot ever
/// shows that ring. The kit's states are hover fill, pressed dim and (on the two rows that
/// are a keyboard stop) its own faint fill; a blue ring on a chat row or a chip reads as a
/// selection nobody made, and on the search glyph at launch it reads as focus the pointer
/// never asked for.
///
/// So the ring is off **everywhere**, and this is the only spelling of that decision:
///
/// ```swift
/// Button("Retry") { retry() }
///     .buttonStyle(PressableButtonStyle())
///     .duneFocusQuiet()
/// ```
///
/// **Where it is applied, and why it cannot be fewer places.** A `ButtonStyle` sees the
/// label, not the button: the ring is drawn by the `Button` around whatever its style
/// returned, so `PressableButtonStyle` cannot carry it. It is applied once per control
/// *type* — inside `DuneButton`, `DuneIconButton`, `TextButton`, the chips, the rows,
/// every kit control that wraps a `Button` — so each use of those inherits it, and then in
/// the modifier chain of each bare `Button`/`Toggle`/`Picker`/`Menu`/`Link`/`ShareLink` in
/// the apps. `Tests/test_focus_rings.py` holds that line: it reads every Swift construction
/// in `Apps` and `Sources/DuneUI` and fails if one is not covered.
///
/// **It never costs a tab stop.** `focusEffectDisabled()` suppresses the drawing, not the
/// focus: a focused button still answers Space and Return, and real controls use
/// `duneQuietFocusRing()` for a quiet, keyboard-navigation-only visible state. The sidebar's
/// bot rows and the composer's model pill keep their own `@FocusState` fill.
///
/// **Not for menus.** A `Menu`'s items, a `.contextMenu`, and the app's `Commands` are
/// `NSMenu`s: the system owns their highlight and they never take this ring. They are out of
/// scope in the test for that reason.
public extension View {
    /// Suppress the platform's focus effect (the accent-blue ring) on this control.
    ///
    /// Focus and keyboard activation are untouched — only the ring is.
    func duneFocusQuiet() -> some View {
        focusEffectDisabled()
    }

    /// A quiet focus outline shown only while keyboard navigation is active. Launch focus and
    /// pointer interaction stay visually silent; Tab/Shift-Tab still reaches the control and
    /// makes its position visible with the semantic focus token rather than the system ring.
    func duneQuietFocusRing(radius: CGFloat = Tokens.radiusControl) -> some View {
        modifier(DuneQuietFocusRing(radius: radius))
    }
}

#if os(macOS)
/// Tracks whether the person is moving through controls by keyboard. macOS focuses the first
/// control when a window opens; that focus is not a request for a visible ring. Once Tab is
/// pressed, keyboard navigation is deliberate and `duneQuietFocusRing` draws.
public final class DuneKeyboardFocus: ObservableObject {
    public static let shared = DuneKeyboardFocus()
    @Published public private(set) var isKeyboardNavigating = false
    private var keyMonitor: Any?
    private var mouseMonitor: Any?

    private init() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown]) { [weak self] event in
            if event.keyCode == 48 { // Tab
                self?.isKeyboardNavigating = true
            }
            return event
        }
        mouseMonitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
            self?.isKeyboardNavigating = false
            return event
        }
    }
}
#endif

public struct DuneQuietFocusRing: ViewModifier {
    @FocusState private var focused: Bool
    #if os(macOS)
    @ObservedObject private var keyboard = DuneKeyboardFocus.shared
    #endif
    private let radius: CGFloat

    public init(radius: CGFloat = Tokens.radiusControl) {
        self.radius = radius
    }

    private var showsFocus: Bool {
        #if os(macOS)
        focused && keyboard.isKeyboardNavigating
        #else
        focused
        #endif
    }

    public func body(content: Content) -> some View {
        content
            .focused($focused)
            .overlay(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .strokeBorder(Tokens.borderFocus, lineWidth: showsFocus ? 1.5 : 0)
                    .allowsHitTesting(false)
                    .animation(Motion.press, value: showsFocus)
            )
    }
}
