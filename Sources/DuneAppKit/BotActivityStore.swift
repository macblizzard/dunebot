#if canImport(Combine)
import Combine
import Foundation
import DuneKit
#if canImport(SwiftUI)
import SwiftUI
#endif

/// Per-bot activity and turn-clock state, kept out of `AppModel.objectWillChange`.
///
/// A tool start/complete changes the face and state word for one bot. Views that draw that bot
/// watch this store; screens that only observe `AppModel` no longer redraw for every tool boundary.
@MainActor
public final class BotActivityStore: ObservableObject {
    @Published public private(set) var tracker = BotActivityTracker()

    public init() {}

    public func activity(for botID: BotID) -> BotAvatarActivity {
        tracker.activity(for: botID)
    }

    public func turnClock(for botID: BotID) -> TurnClock? {
        tracker.turnClock(for: botID)
    }

    public func state(for botID: BotID) -> BotActivityTracker.State {
        tracker.state(for: botID)
    }

    /// Publisher for observers outside this module; emits before the new tracker is committed, the
    /// same timing `@Published` had when the tracker lived on `AppModel`.
    public var trackerChanges: AnyPublisher<BotActivityTracker, Never> {
        $tracker.eraseToAnyPublisher()
    }

    func update(for botID: BotID, _ change: (inout BotActivityTracker) -> Void) {
        let before = tracker.state(for: botID)
        var next = tracker
        change(&next)
        if next.state(for: botID) != before { tracker = next }
    }

    func anchorRun(botID: BotID, startedAt: Date) {
        update(for: botID) { $0.anchorRun(botID: botID, startedAt: startedAt) }
    }

    func abandonRun(for botID: BotID) {
        update(for: botID) { $0.abandonRun(for: botID) }
    }

    func expireDone(for botID: BotID) {
        update(for: botID) { $0.expireDone(for: botID) }
    }

    func reset(_ botID: BotID) {
        update(for: botID) { $0.reset(botID) }
    }

    func resetAll() {
        var next = tracker
        next.resetAll()
        tracker = next
    }
}

#if canImport(SwiftUI)
/// Binds a small status/avatar subtree to the activity store. The surrounding screen observes
/// `AppModel` without subscribing to activity changes, so only the faces and badges redraw.
@MainActor
public struct BotActivityHost<Content: View>: View {
    @ObservedObject private var store: BotActivityStore
    private let botID: BotID?
    private let content: (BotAvatarActivity, TurnClock?) -> Content

    public init(store: BotActivityStore,
                botID: BotID?,
                @ViewBuilder content: @escaping (BotAvatarActivity, TurnClock?) -> Content) {
        _store = ObservedObject(wrappedValue: store)
        self.botID = botID
        self.content = content
    }

    public var body: some View {
        let activity = botID.map { store.activity(for: $0) } ?? .working
        let clock = botID.flatMap { store.turnClock(for: $0) }
        content(activity, clock)
    }
}
#endif
#endif
