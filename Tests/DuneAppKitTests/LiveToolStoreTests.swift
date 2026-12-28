#if canImport(Combine)
import Combine
import Foundation
import XCTest
import DuneKit
@testable import DuneAppKit

@MainActor
final class LiveToolStoreTests: XCTestCase {
    func testToolEventsPublishOnlyCommittedChangesWithoutInvalidatingRoot() async {
        let model = AppModel(client: ScriptedHost(session: "s1"), hostName: "tool-test-\(UUID().uuidString)")
        let store = model.liveToolStore
        var rootChanges = 0
        var updates = 0
        var settled: [[AppModel.LiveTool]] = []
        let root = model.objectWillChange.sink { _ in rootChanges += 1 }
        let publisher = store.$tools.dropFirst().sink { _ in updates += 1 }
        let committed = store.settledChanges.dropFirst().sink { _ in settled.append(store.tools) }
        defer { root.cancel(); publisher.cancel(); committed.cancel() }

        store.start(callID: "abc", name: "shell", input: "ls")
        store.start(callID: "abc", name: "", input: "ls")
        XCTAssertEqual(model.runningLiveToolIDs, Set(["tool-abc"]))
        store.progress(callID: "missing", text: "ignored")
        store.progress(callID: "abc", text: "working")
        store.progress(callID: "abc", text: "working")
        store.complete(callID: "abc", name: nil, output: "done", durationMS: 12)
        store.complete(callID: "abc", name: nil, output: "done", durationMS: 12)
        XCTAssertTrue(model.runningLiveToolIDs.isEmpty)
        XCTAssertEqual(model.liveTools.first?.name, "shell")
        XCTAssertEqual(model.liveTools.first?.output, "done")
        store.complete(callID: "resumed", name: "shell", output: "finished", durationMS: nil)
        XCTAssertEqual(store.tools.map(\.id), ["abc", "resumed"])
        XCTAssertFalse(store.tools[1].isRunning)
        store.clear()
        store.clear()
        XCTAssertEqual(updates, 5)
        guard settled.count == 5 else { return XCTFail("expected five committed snapshots") }
        XCTAssertEqual(settled[2].first?.output, "done")
        XCTAssertFalse(settled[2][0].isRunning)
        XCTAssertTrue(settled[4].isEmpty)
        XCTAssertEqual(rootChanges, 0)
    }

    func testLateStartAndProgressCannotResurrectACompletedCall() async {
        let model = AppModel(client: ScriptedHost(session: "s1"), hostName: "tool-idem-\(UUID().uuidString)")
        let store = model.liveToolStore
        store.start(callID: "call-1", name: "Read", input: #"{"path":"a.swift"}"#)
        store.complete(callID: "call-1", name: "Read", output: "done", durationMS: 8)
        XCTAssertFalse(store.tools[0].isRunning)
        // Duplicate/late terminal and start events are ignored; a replay cannot regress the card.
        store.progress(callID: "call-1", text: "late progress")
        store.complete(callID: "call-1", name: "Read", output: "different", durationMS: 99)
        store.start(callID: "call-1", name: "Read", input: "new input")
        XCTAssertEqual(store.tools.count, 1)
        XCTAssertEqual(store.tools[0].output, "done")
        XCTAssertEqual(store.tools[0].durationMS, 8)
        XCTAssertFalse(store.tools[0].isRunning)
        XCTAssertEqual(store.tools[0].input, #"{"path":"a.swift"}"#)
        XCTAssertTrue(model.runningLiveToolIDs.isEmpty)
    }

    func testBoardPublishesOnlyWhenProjectionChanges() async {
        let model = AppModel(client: ScriptedHost(session: "s1"), hostName: "board-test-\(UUID().uuidString)")
        let store = model.liveToolStore
        let input = #"{"todos":[{"id":"1","content":"Work","status":"in_progress"}]}"#
        let result = #"{"todos":[{"id":"1","content":"Work","status":"completed"}]}"#
        var updates = 0
        let board = store.boardState.$board.dropFirst().sink { _ in updates += 1 }
        defer { board.cancel() }
        store.start(callID: "todo", name: "todo_list", input: input)
        let first = store.boardState.board
        XCTAssertNotNil(first)
        store.start(callID: "shell", name: "shell", input: "ls")
        store.progress(callID: "shell", text: "working")
        XCTAssertEqual(updates, 1)
        store.progress(callID: "todo", text: result)
        XCTAssertNotNil(store.boardState.board)
        XCTAssertNotEqual(store.boardState.board, first)
        store.complete(callID: "todo", name: nil, output: result, durationMS: 2)
        XCTAssertEqual(updates, 2)
        store.clear()
        XCTAssertNil(store.boardState.board)
        XCTAssertEqual(updates, 3)
    }
    func testHistoricalMemoInvalidatesEvenForSameRowIdentityAndCachedNil() async {
        var memo = HistoricalTaskBoardMemo()
        let row = TranscriptEntry(id: "same", role: .tool, text: "",
            tool: .init(name: "todo_list", args: #"{"todos":[{"id":"1","content":"old","status":"pending"}]}"#))
        let replacement = TranscriptEntry(id: "same", role: .tool, text: "",
            tool: .init(name: "todo_list", args: #"{"todos":[{"id":"1","content":"new","status":"completed"}]}"#))
        XCTAssertNil(memo.board(from: []))
        memo.invalidate()
        XCTAssertEqual(memo.board(from: [row])?.items.first?.content, "old")
        memo.invalidate()
        XCTAssertEqual(memo.board(from: [replacement])?.items.first?.content, "new")
        memo.invalidate()
        XCTAssertNil(memo.board(from: []))
    }
}
#endif
