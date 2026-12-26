#if canImport(Combine)
import Foundation
import XCTest
@testable import DuneAppKit
import DuneKit

/// A binding request remains suspended until the test releases it, even if its requesting
/// task was cancelled. This models a host or cache that finishes too late to honor cancellation.
private actor NavigationHost: HostClientProtocol {
    private var requests: [String] = []
    private var pending: [Int: CheckedContinuation<HostBotBinding, Never>] = [:]
    private var answers: [Int: HostBotBinding] = [:]

    func botBinding(bot: String) async throws -> HostBotBinding {
        let index = requests.count
        requests.append(bot)
        if let answer = answers[index] { return answer }
        return await withCheckedContinuation { pending[index] = $0 }
    }

    func count() -> Int { requests.count }
    func botsAsked() -> [String] { requests }

    func answer(_ index: Int, model: String) {
        let value = HostBotBinding(model: model, harness: "scripted")
        if let continuation = pending.removeValue(forKey: index) {
            continuation.resume(returning: value)
        } else {
            answers[index] = value
        }
    }
}

@MainActor
final class AppModelNavigationTests: XCTestCase {
    private func model(_ host: NavigationHost) -> AppModel {
        AppModel(client: host, hostName: "navigation-test-\(UUID().uuidString)")
    }

    // Bounded waits report a failure rather than wedging XCTest when a request never starts.
    private func waitForRequests(_ count: Int, from host: NavigationHost) async -> Bool {
        for _ in 0..<200 {
            if await host.count() >= count { return true }
            try? await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("expected \(count) binding requests")
        return false
    }

    func testRapidBotChangesDoNotApplyAnOldVisitOrDoubleReadTheLabel() async {
        let host = NavigationHost()
        let model = model(host)
        let first = Task { await model.selectBot("a") }
        guard await waitForRequests(1, from: host) else {
            await host.answer(0, model: "old-a")
            return
        }
        model.draft = "draft for a"
        let second = Task { await model.selectBot("b") }
        guard await waitForRequests(2, from: host) else {
            await host.answer(0, model: "old-a")
            await host.answer(1, model: "b")
            return
        }
        model.draft = "draft for b"
        let third = Task { await model.selectBot("a") }
        guard await waitForRequests(3, from: host) else {
            await host.answer(0, model: "old-a")
            await host.answer(1, model: "b")
            await host.answer(2, model: "new-a")
            return
        }
        XCTAssertEqual(model.draft, "draft for a")
        await host.answer(2, model: "new-a")
        await third.value
        await host.answer(1, model: "b")
        await second.value
        await host.answer(0, model: "old-a")
        await first.value
        XCTAssertEqual(model.selectedBotID, "a")
        XCTAssertEqual(model.modelLabel, "new-a")
        XCTAssertEqual(model.sessions.map(\.id), [BotEventsClient.transcriptSession(for: "a")])
        XCTAssertEqual(model.draft, "draft for a")
        let asked = await host.botsAsked()
        XCTAssertEqual(asked, ["a", "b", "a"], "selection and navigation should share one binding read")
        await model.stop()
    }

    func testOlderOpenCannotClearNewerOpeningIndicator() async {
        let host = NavigationHost()
        let model = model(host)
        let first = Task { await model.endlessSession(for: "a", select: true) }
        guard await waitForRequests(1, from: host) else {
            await host.answer(0, model: "a")
            return
        }
        let second = Task { await model.endlessSession(for: "b", select: true) }
        guard await waitForRequests(2, from: host) else {
            await host.answer(0, model: "a")
            await host.answer(1, model: "b")
            return
        }
        XCTAssertTrue(model.isOpeningConversation)
        await host.answer(0, model: "a")
        _ = await first.value
        XCTAssertEqual(model.selectedBotID, "b")
        XCTAssertTrue(model.isOpeningConversation, "a stale open must not hide the newer loading state")
        await host.answer(1, model: "b")
        _ = await second.value
        XCTAssertFalse(model.isOpeningConversation)
        XCTAssertEqual(model.modelLabel, "b")
        await model.stop()
    }
}
#endif
