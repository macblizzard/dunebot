import SwiftUI

private struct QuoteSelectionKey: EnvironmentKey {
    static let defaultValue: ((String) -> Void)? = nil
}

public extension EnvironmentValues {
    /// Called with the words selected in a message when the reader picks **Quote** from the iOS
    /// edit menu. The chat installs it to put just that fragment in the reply target.
    var quoteSelection: ((String) -> Void)? {
        get { self[QuoteSelectionKey.self] }
        set { self[QuoteSelectionKey.self] = newValue }
    }
}
