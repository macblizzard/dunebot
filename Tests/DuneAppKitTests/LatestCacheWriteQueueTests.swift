import XCTest
@testable import DuneAppKit

@MainActor
final class LatestCacheWriteQueueTests: XCTestCase {
    func testPendingWritesCoalesceAndKeepLatestOrder() async {
        let queue = LatestCacheWriteQueue<String>()
        var seen: [String] = []
        queue.enqueue("host-a/session") { seen.append("old") }
        queue.enqueue("host-b/session") { seen.append("other host") }
        queue.enqueue("host-a/session") { seen.append("new") }
        await queue.flush()
        XCTAssertEqual(seen, ["other host", "new"])
        queue.enqueue("host-a/session") { seen.append("next") }
        await queue.flush()
        XCTAssertEqual(seen, ["other host", "new", "next"])
    }

    func testDiscardSupersedesPendingWrite() async {
        let queue = LatestCacheWriteQueue<String>()
        var seen: [String] = []
        queue.enqueue("session") { seen.append("write") }
        queue.enqueue("session") { seen.append("discard") }
        await queue.flush()
        XCTAssertEqual(seen, ["discard"])
    }
}
