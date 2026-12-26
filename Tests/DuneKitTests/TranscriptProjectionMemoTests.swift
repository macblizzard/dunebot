import XCTest
@testable import DuneKit

final class TranscriptProjectionMemoTests: XCTestCase {
    private struct Input: Equatable {
        var rows: [String]
        var width: Int
        var expanded: Set<String> = []
    }

    func testRepeatedEqualSnapshotsBuildOnlyOnce() {
        let cache = TranscriptProjectionMemo<Input, [Int]>()
        let snapshot = Input(rows: (0..<1_200).map { String($0) }, width: 320)
        var builds = 0
        for i in 0..<30 {
            let result = cache.resolve(snapshot) {
                builds += 1
                return snapshot.rows.map(\.count)
            }
            XCTAssertEqual(result.value.count, 1_200)
            XCTAssertEqual(result.hit, i != 0)
        }
        XCTAssertEqual(builds, 1)
    }

    func testContentAndLayoutChangesInvalidateEvenWithSameEndIDs() {
        let cache = TranscriptProjectionMemo<Input, Int>()
        var input = Input(rows: ["first", "old", "last"], width: 320)
        XCTAssertFalse(cache.resolve(input) { 1 }.hit)
        input.rows[1] = "edited"
        XCTAssertEqual(cache.resolve(input) { 2 }.value, 2)
        input.width = 420
        XCTAssertFalse(cache.resolve(input) { 3 }.hit)
        input.expanded.insert("last")
        XCTAssertEqual(cache.resolve(input) { 4 }.value, 4)
        XCTAssertTrue(cache.resolve(input) { XCTFail("same input should hit"); return 5 }.hit)
    }

    func testOnlyLatestSnapshotIsRetained() {
        let cache = TranscriptProjectionMemo<Int, Int>()
        XCTAssertFalse(cache.resolve(1) { 10 }.hit)
        XCTAssertFalse(cache.resolve(2) { 20 }.hit)
        let result = cache.resolve(1) { 30 }
        XCTAssertFalse(result.hit)
        XCTAssertEqual(result.value, 30)
    }
}

final class TranscriptRowProjectionMemoTests: XCTestCase {
    private struct Row: Identifiable, Equatable {
        let id: Int
        var text: String
    }

    func testStreamingOnlyBuildsChangedRow() {
        let cache = TranscriptRowProjectionMemo<Row, Int, String>()
        var rows = (0..<10_000).map { Row(id: $0, text: String($0)) }
        XCTAssertEqual(cache.resolve(rows, configuration: 320) { $0.text }.misses, 10_000)
        for frame in 0..<30 {
            rows[9_999].text = "frame \(frame)"
            let result = cache.resolve(rows, configuration: 320) { $0.text }
            XCTAssertEqual(result.hits, 9_999)
            XCTAssertEqual(result.misses, 1)
            XCTAssertEqual(result.values.last, rows.last?.text)
        }
    }

    func testInsertRemoveReorderAndConfigurationInvalidation() {
        let cache = TranscriptRowProjectionMemo<Row, Int, String>()
        let a = Row(id: 1, text: "one")
        let b = Row(id: 2, text: "two")
        let c = Row(id: 3, text: "three")
        _ = cache.resolve([a, b], configuration: 320) { $0.text }
        let inserted = cache.resolve([c, b, a], configuration: 320) { $0.text }
        XCTAssertEqual(inserted.values, ["three", "two", "one"])
        XCTAssertEqual(inserted.misses, 1)
        _ = cache.resolve([a, c], configuration: 320) { $0.text }
        let restored = cache.resolve([a, b, c], configuration: 320) { $0.text }
        XCTAssertEqual(restored.misses, 1)
        XCTAssertEqual(cache.resolve([a, b, c], configuration: 420) { $0.text }.misses, 3)
    }

    func testLimitAndDuplicateIDsNeverReturnIncorrectValues() {
        let cache = TranscriptRowProjectionMemo<Row, Int, String>(limit: 2)
        let rows = [Row(id: 1, text: "old"), Row(id: 2, text: "first"), Row(id: 2, text: "second")]
        _ = cache.resolve(rows, configuration: 320) { $0.text }
        let result = cache.resolve(rows, configuration: 320) { $0.text }
        XCTAssertEqual(result.values, ["old", "first", "second"])
        XCTAssertEqual(result.hits, 1)
        XCTAssertEqual(result.misses, 2)
    }
}
