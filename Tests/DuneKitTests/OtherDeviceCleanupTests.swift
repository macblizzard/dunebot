import XCTest
@testable import DuneKit

@MainActor
final class OtherDeviceCleanupTests: XCTestCase {
    private let current = OtherDeviceCleanup.Device(id: "current", revoked: false)
    private enum Failure: Error { case refused }

    func testCurrentDeviceIsNeverMutatedAndRevocationPrecedesRemoval() async throws {
        var events: [String] = []
        let result = try await OtherDeviceCleanup.run(
            devices: [current, .init(id: "live", revoked: false), .init(id: "old", revoked: true)],
            keeping: "current", isCurrentContext: { true },
            revoke: { events.append("revoke:\($0)") },
            remove: { events.append("remove:\($0)") })
        XCTAssertEqual(events, ["revoke:live", "remove:live", "remove:old"])
        XCTAssertEqual(result.removed, ["live", "old"])
        XCTAssertTrue(result.failed.isEmpty)
    }

    func testAnUnverifiedCurrentIdentityRefusesBeforeAnyMutation() async {
        for devices in [[], [OtherDeviceCleanup.Device(id: "current", revoked: true)]] {
            var calls = 0
            do {
                _ = try await OtherDeviceCleanup.run(devices: devices, keeping: "current",
                    isCurrentContext: { true }, revoke: { _ in calls += 1 }, remove: { _ in calls += 1 })
                XCTFail("must refuse")
            } catch { XCTAssertTrue(error is OtherDeviceCleanup.Refusal) }
            XCTAssertEqual(calls, 0)
        }
    }

    func testFailedRevocationNeverPurgesLiveDeviceAndOtherTargetsContinue() async throws {
        var removed: [String] = []
        let result = try await OtherDeviceCleanup.run(
            devices: [current, .init(id: "refused", revoked: false), .init(id: "next", revoked: false)],
            keeping: "current", isCurrentContext: { true },
            revoke: { if $0 == "refused" { throw Failure.refused } },
            remove: { removed.append($0) })
        XCTAssertEqual(removed, ["next"])
        XCTAssertNotNil(result.failed["refused"])
    }

    func testFailedRemovalIsReportedAndCanBeRetriedAsRevoked() async throws {
        let result = try await OtherDeviceCleanup.run(
            devices: [current, .init(id: "other", revoked: true)], keeping: "current",
            isCurrentContext: { true }, revoke: { _ in XCTFail("already revoked") },
            remove: { _ in throw Failure.refused })
        XCTAssertTrue(result.removed.isEmpty)
        XCTAssertNotNil(result.failed["other"])
    }

    func testHostOrAccountChangeStopsBetweenRevokeAndRemove() async throws {
        var sameContext = true
        var purges = 0
        let result = try await OtherDeviceCleanup.run(
            devices: [current, .init(id: "other", revoked: false), .init(id: "next", revoked: false)],
            keeping: "current", isCurrentContext: { sameContext },
            revoke: { _ in sameContext = false }, remove: { _ in purges += 1 })
        XCTAssertTrue(result.stopped)
        XCTAssertEqual(purges, 0)
    }

    func testDuplicateAndBlankIDsCannotCauseRepeatedMutations() async throws {
        var calls: [String] = []
        let result = try await OtherDeviceCleanup.run(
            devices: [current, current, .init(id: "", revoked: false),
                      .init(id: "other", revoked: false), .init(id: "other", revoked: false)],
            keeping: "current", isCurrentContext: { true },
            revoke: { calls.append("revoke:\($0)") }, remove: { calls.append("remove:\($0)") })
        XCTAssertEqual(calls, ["revoke:other", "remove:other"])
        XCTAssertEqual(result.removed, ["other"])
    }
}
