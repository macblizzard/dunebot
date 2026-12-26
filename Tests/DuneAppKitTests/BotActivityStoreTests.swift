#if canImport(Combine)
import Combine
import Foundation
import XCTest
import DuneKit
@testable import DuneAppKit

@MainActor
final class BotActivityStoreTests: XCTestCase {
    func testToolBoundariesPublishOnlyTheActivityStore() async {
        let model = AppModel(client: ScriptedHost(session: "s1"),
                             hostName: "activity-isolation-\(UUID().uuidString)")
        var rootChanges = 0
        var storeChanges = 0
        let root = model.objectWillChange.sink { _ in rootChanges += 1 }
        let store = model.botActivityStore.objectWillChange.sink { _ in storeChanges += 1 }
        defer { root.cancel(); store.cancel() }

        let tracker = model.botActivityStore
        tracker.update(for: "aria") {
            $0.toolStarted(botID: "aria", name: "bash", callID: "call-1")
        }
        tracker.update(for: "aria") {
            $0.toolProgressed(botID: "aria", callID: "call-1")
        }
        tracker.update(for: "aria") {
            $0.toolCompleted(botID: "aria", name: "bash", callID: "call-1", ok: true)
        }

        XCTAssertEqual(storeChanges, 2, "progress does not change state and must not republish")
        XCTAssertEqual(rootChanges, 0, "a tool boundary must not invalidate every AppModel observer")
        XCTAssertNotEqual(model.activity(forBot: "aria"), .idle)
        await model.stop()
    }
}
#endif
