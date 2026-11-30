import SwiftUI

/// Whether the launch surface is on screen.
///
/// It lives in `DuneKit` because both halves need it and neither may import the other: `DuneUI` draws
/// the splash, `DuneAppKit` decides when it goes away. `LaunchGateView` keeps the launch screen
/// mounted after the gate opens — it fades it out rather than removing it, because a view that is
/// removed cannot cross-fade — so the blink has to be told when to stop. Defaults to `true`, so a
/// preview, a test host or a bare `BootScreen()` blinks as the real one does.
public struct BootScreenShowingKey: EnvironmentKey {
    public static let defaultValue = true
}

public extension EnvironmentValues {
    var bootScreenIsShowing: Bool {
        get { self[BootScreenShowingKey.self] }
        set { self[BootScreenShowingKey.self] = newValue }
    }
}
