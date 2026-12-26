import XCTest
@testable import DuneKit

final class TranscriptScopedRowProjectionTests: XCTestCase {
    private struct Row: Identifiable, Equatable {
        let id: Int
        var text: String
    }

    private struct Dependencies: Equatable {
        var reaction: String? = nil
        var expanded = false
        var selected = false
        var cardState: [String: String] = [:]
    }

    private typealias Input = TranscriptRowProjectionInput<Row, Dependencies>

    func testLocalChangesRebuildOnlyDirtyRowsAcrossTenThousandEntries() {
        let cache = TranscriptRowProjectionMemo<Input, Int, Dependencies>()
        let rows = (0..<10_000).map { Row(id: $0, text: String($0)) }
        var local = [Int: Dependencies]()
        func resolve(_ width: Int = 320) -> (values: [Dependencies], hits: Int, misses: Int) {
            cache.resolve(
                rows.map { Input(row: $0, dependencies: local[$0.id] ?? Dependencies()) },
                configuration: width
            ) { $0.dependencies }
        }
        XCTAssertEqual(resolve().misses, 10_000)
        local[125] = Dependencies(reaction: "liked")
        var result = resolve()
        XCTAssertEqual(result.hits, 9_999)
        XCTAssertEqual(result.values[125].reaction, "liked")
        local[6000] = Dependencies(expanded: true)
        result = resolve()
        XCTAssertEqual(result.misses, 1)
        XCTAssertTrue(result.values[6000].expanded)
        local[900] = Dependencies(selected: true)
        XCTAssertEqual(resolve().misses, 1)
        local[900] = nil
        local[901] = Dependencies(selected: true)
        result = resolve()
        XCTAssertEqual(result.misses, 2)
        XCTAssertFalse(result.values[900].selected)
        XCTAssertTrue(result.values[901].selected)
        local[9999] = Dependencies(cardState: ["one": "loaded"])
        XCTAssertEqual(resolve().misses, 1)
        XCTAssertEqual(resolve().misses, 0)
        XCTAssertEqual(resolve(420).misses, 10_000, "global geometry must invalidate all drafts")
    }

    func testSameIdentityContentChangeAndDeletionAreStillExact() {
        let cache = TranscriptRowProjectionMemo<Input, Int, String>(limit: 2)
        let first = Input(row: Row(id: 1, text: "first"), dependencies: Dependencies())
        let edited = Input(row: Row(id: 1, text: "edited"), dependencies: Dependencies())
        let second = Input(row: Row(id: 2, text: "second"), dependencies: Dependencies(expanded: true))
        _ = cache.resolve([first, second], configuration: 320) { $0.row.text }
        var result = cache.resolve([second, edited], configuration: 320) { $0.row.text }
        XCTAssertEqual(result.hits, 1)
        XCTAssertEqual(result.values, ["second", "edited"])
        _ = cache.resolve([second], configuration: 320) { $0.row.text }
        result = cache.resolve([second, edited], configuration: 320) { $0.row.text }
        XCTAssertEqual(result.misses, 1)
        XCTAssertEqual(result.values, ["second", "edited"])
    }

    func testCardIndexIncludesExactOwnerWithOpaqueIDsAndNoUnrelatedOwners() {
        let states = [
            "card::one::0::ref": "loaded",
            "card::one::two::1::a::b": "failed",
            "card::trailing:::0::ref": "loading",
            "card::🧑‍💻::0::ref": "loaded",
            "other": "ignored"
        ]
        let index = TranscriptCardStateIndex(states)
        XCTAssertEqual(index.states(for: "one::two"), ["card::one::two::1::a::b": "failed"])
        XCTAssertEqual(index.states(for: "one"), [
            "card::one::0::ref": "loaded",
            "card::one::two::1::a::b": "failed"
        ], "ambiguous prefixes must conservatively include possible dependencies")
        XCTAssertEqual(index.states(for: "trailing:"), ["card::trailing:::0::ref": "loading"])
        XCTAssertEqual(index.states(for: "🧑‍💻"), ["card::🧑‍💻::0::ref": "loaded"])
        XCTAssertTrue(index.states(for: "on").isEmpty)
        XCTAssertTrue(index.states(for: "missing").isEmpty)
    }
}
