#if canImport(Combine)
import Combine
import Foundation
#if canImport(SwiftUI)
import SwiftUI
#endif

/// The composer's unsent text, kept out of `AppModel.objectWillChange`.
///
/// Typing changes this store on every keystroke. Views that only need the draft subscribe here;
/// the conversation screen, bot list and model itself do not publish on each character.
@MainActor
public final class ComposerDraftStore: ObservableObject {
    private var storage = ""

    public var draft: String {
        get { storage }
        set {
            guard storage != newValue else { return }
            objectWillChange.send()
            storage = newValue
            onChange?(newValue)
        }
    }

    /// Installed once by `AppModel` so per-bot parking stays where the draft key is owned.
    var onChange: ((String) -> Void)?

    public init() {}
}

#if canImport(SwiftUI)
/// Binds the design-system composer to `ComposerDraftStore` without making the surrounding screen
/// observe every keystroke. The screen still observes `AppModel`; only this small host re-renders
/// while the field changes.
@MainActor
public struct ComposerDraftHost<Content: View>: View {
    @ObservedObject private var store: ComposerDraftStore
    private let content: (Binding<String>) -> Content

    public init(store: ComposerDraftStore,
                @ViewBuilder content: @escaping (Binding<String>) -> Content) {
        _store = ObservedObject(wrappedValue: store)
        self.content = content
    }

    public var body: some View {
        content($store.draft)
    }
}
#endif
#endif
