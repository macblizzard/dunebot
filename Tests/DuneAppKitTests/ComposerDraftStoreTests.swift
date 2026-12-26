#if canImport(Combine)
import Combine
import Foundation
import XCTest
import DuneKit
@testable import DuneAppKit

@MainActor
final class ComposerDraftStoreTests: XCTestCase {
    func testDraftEditsPublishOnlyToTheComposerStore() async {
        let model = AppModel(client: ScriptedHost(session: "s1"),
                             hostName: "composer-isolation-\(UUID().uuidString)")
        var rootChanges = 0
        var storeChanges = 0
        let root = model.objectWillChange.sink { _ in rootChanges += 1 }
        let publisher = model.composerDraft.objectWillChange.sink { _ in storeChanges += 1 }
        defer { root.cancel(); publisher.cancel() }

        for length in 1...100 {
            model.composerDraft.draft = String(repeating: "a", count: length)
        }
        model.composerDraft.draft = String(repeating: "a", count: 100)

        XCTAssertEqual(model.draft, String(repeating: "a", count: 100))
        XCTAssertEqual(storeChanges, 100, "a no-op write must not republish the draft store")
        XCTAssertEqual(rootChanges, 0, "typing must not invalidate every AppModel observer")
        await model.stop()
    }

    func testDraftIsParkedAndRestoredPerBotThroughTheStore() async {
        let hostName = "composer-persist-\(UUID().uuidString)"
        let model = AppModel(client: ScriptedHost(session: "s1"), hostName: hostName)
        await model.selectBot("a")
        model.composerDraft.draft = "draft for a"
        await model.selectBot("b")
        XCTAssertEqual(model.draft, "")
        model.composerDraft.draft = "draft for b"
        await model.selectBot("a")
        XCTAssertEqual(model.draft, "draft for a")
        XCTAssertEqual(model.storedDraft(for: "b"), "draft for b")
        UserDefaults.standard.removeObject(forKey: "dunebot.draft.\(hostName).a")
        UserDefaults.standard.removeObject(forKey: "dunebot.draft.\(hostName).b")
        await model.stop()
    }
}
#endif
