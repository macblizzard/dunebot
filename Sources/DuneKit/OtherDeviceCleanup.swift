import Foundation

/// Sequential cleanup of a fresh, authenticated device list. The active identity must be
/// present and live; it is never passed to either mutation closure. No network policy lives here.
public enum OtherDeviceCleanup {
    public struct Device: Equatable, Sendable {
        public let id: String
        public let revoked: Bool
        public init(id: String, revoked: Bool) { self.id = id; self.revoked = revoked }
    }
    public struct Result: Sendable {
        public var removed: [String] = []
        public var failed: [String: String] = [:]
        public var stopped = false
    }
    public enum Refusal: LocalizedError {
        case unverifiedCurrentDevice
        public var errorDescription: String? {
            "The current device could not be verified in the host's list. Refresh and try again."
        }
    }

    @MainActor
    public static func run(devices: [Device], keeping currentID: String,
                           isCurrentContext: () -> Bool,
                           revoke: (String) async throws -> Void,
                           remove: (String) async throws -> Void) async throws -> Result {
        guard !currentID.isEmpty,
              devices.contains(where: { $0.id == currentID && !$0.revoked }) else {
            throw Refusal.unverifiedCurrentDevice
        }
        var result = Result()
        var seen = Set<String>()
        for device in devices where device.id != currentID && !device.id.isEmpty {
            guard seen.insert(device.id).inserted else { continue }
            guard isCurrentContext() else { result.stopped = true; break }
            do {
                if !device.revoked { try await revoke(device.id) }
                guard isCurrentContext() else { result.stopped = true; break }
                try await remove(device.id)
                result.removed.append(device.id)
            } catch {
                result.failed[device.id] = error.localizedDescription
            }
        }
        return result
    }
}
