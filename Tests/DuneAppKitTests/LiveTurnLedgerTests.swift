#if canImport(Combine)
import XCTest
@testable import DuneAppKit
import DuneKit

final class LiveTurnLedgerTests: XCTestCase {
    func test_begin_keeps_identity_and_adopts_earlier_host_start() {
        var ledger = LiveTurnLedger()
        let t0 = Date(timeIntervalSince1970: 1000)
        let first = ledger.begin(botID: "aria", sessionID: "harness-aria", startedAt: t0)
        let again = ledger.begin(botID: "aria", sessionID: "harness-aria", startedAt: t0)
        XCTAssertEqual(first?.id, again?.id)
        let earlier = ledger.begin(botID: "aria", sessionID: "harness-aria", startedAt: t0.addingTimeInterval(-12))
        XCTAssertEqual(earlier?.id, first?.id)
        XCTAssertEqual(earlier?.startedAt, t0.addingTimeInterval(-12))
    }

    func test_terminal_ends_once_and_duplicate_terminal_is_idempotent() {
        var ledger = LiveTurnLedger()
        let t0 = Date(timeIntervalSince1970: 1000)
        let turn = ledger.begin(botID: "crony", sessionID: "harness-crony", startedAt: t0)!
        let done = ledger.end(outcome: .completed, at: t0.addingTimeInterval(20))
        XCTAssertEqual(done?.id, turn.id)
        XCTAssertEqual(done?.outcome, .completed)
        XCTAssertNil(ledger.active)
        XCTAssertNil(ledger.end(outcome: .failed), "duplicate terminal must be a no-op")
        XCTAssertEqual(ledger.lastCompleted?.outcome, .completed, "last completion is not overwritten")
    }

    func test_stale_terminal_id_cannot_end_a_newer_turn() {
        var ledger = LiveTurnLedger()
        let t0 = Date(timeIntervalSince1970: 1000)
        let old = ledger.begin(botID: "atlas", sessionID: "harness-atlas", startedAt: t0)!
        let new = ledger.begin(botID: "atlas", sessionID: "harness-atlas", startedAt: t0.addingTimeInterval(60))!
        XCTAssertNotEqual(old.id, new.id)
        XCTAssertNil(ledger.end(id: old.id, outcome: .completed), "old terminal cannot settle the newer turn")
        XCTAssertEqual(ledger.active?.id, new.id)
        XCTAssertEqual(ledger.end(id: new.id, outcome: .cancelled)?.outcome, .cancelled)
    }

    func test_selection_clear_is_silent_without_a_fake_terminal() {
        var ledger = LiveTurnLedger()
        let t0 = Date(timeIntervalSince1970: 1000)
        _ = ledger.begin(botID: "aria", sessionID: "harness-aria", startedAt: t0)
        ledger.clearSilently()
        XCTAssertNil(ledger.active)
        XCTAssertNil(ledger.lastCompleted, "bot switch is not a terminal outcome")
    }


    func test_terminal_carries_the_turn_text_and_accurate_outcome_words() {
        var ledger = LiveTurnLedger()
        let t0 = Date(timeIntervalSince1970: 1000)
        _ = ledger.begin(botID: "cody", sessionID: "s1", startedAt: t0)
        let done = ledger.end(outcome: .failed, at: t0.addingTimeInterval(4), text: "the failure detail")
        XCTAssertEqual(done?.text, "the failure detail")
        XCTAssertEqual(done?.outcome, .failed)
        XCTAssertEqual(done?.outcome.label, "Failed")
        XCTAssertEqual(LiveTurnOutcome.cancelled.label, "Cancelled")
        XCTAssertEqual(LiveTurnOutcome.completed.label, "Completed")
        XCTAssertEqual(LiveTurnOutcome.interrupted.label, "Interrupted")
        XCTAssertEqual(LiveTurnOutcome.unknown.label, "Unknown")
    }

    func test_empty_bot_is_ignored() {
        var ledger = LiveTurnLedger()
        XCTAssertNil(ledger.begin(botID: "", sessionID: nil, startedAt: Date()))
        XCTAssertTrue(ledger.active == nil)
    }
}
#endif
