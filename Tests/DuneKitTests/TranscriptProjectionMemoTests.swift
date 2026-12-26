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
