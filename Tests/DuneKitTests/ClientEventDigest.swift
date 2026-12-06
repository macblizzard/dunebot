import Foundation
@testable import DuneKit

/// Reads the `ClientEvent` cases a test cares about out of a stream's events, so a test can assert
/// on its own subject without matching every case the app also reacts to.
enum EventDigest {
    static func deltas(_ events: [ClientEvent]) -> [String] {
        events.compactMap { if case .messageDelta(_, let text) = $0 { return text } else { return nil } }
    }

    static func reasoningDeltas(_ events: [ClientEvent]) -> [String] {
        events.compactMap { if case .thinkingDelta(_, let text) = $0 { return text } else { return nil } }
    }

    static func completions(_ events: [ClientEvent]) -> [String] {
        events.compactMap { if case .messageComplete(_, let text) = $0 { return text } else { return nil } }
    }

    static func contextUsages(_ events: [ClientEvent]) -> [(used: Int, max: Int, percent: Double?)] {
        events.compactMap {
            if case .contextUsage(_, let used, let max, let percent) = $0 { return (used, max, percent) }
            return nil
        }
    }

    static func requests(_ events: [ClientEvent]) -> [ServerRequest] {
        events.compactMap { if case .request(let request) = $0 { return request } else { return nil } }
    }

    static func cancellations(_ events: [ClientEvent]) -> [(id: RPCID, reason: String?)] {
        events.compactMap {
            if case .requestCancelled(let id, let reason) = $0 { return (id, reason) } else { return nil }
        }
    }

    static func unknownTypes(_ events: [ClientEvent]) -> [String] {
        events.compactMap { if case .unknown(let type, _) = $0 { return type } else { return nil } }
    }

    static func states(_ events: [ClientEvent]) -> [TransportState] {
        events.compactMap { if case .state(let state) = $0 { return state } else { return nil } }
    }

    static func errors(_ events: [ClientEvent]) -> [(session: SessionID, code: Int?, message: String)] {
        events.compactMap {
            if case .error(let session, let code, let message) = $0 {
                return (session, code, message)
            } else {
                return nil
            }
        }
    }

    static func toolCompletions(_ events: [ClientEvent]) -> [(name: String?, callID: String, output: String?, ok: Bool, durationMS: Int?)] {
        events.compactMap {
            if case .toolComplete(_, let name, let callID, let output, let ok, let duration) = $0 {
                return (name, callID, output, ok, duration)
            }
            return nil
        }
    }

    static func toolStarts(_ events: [ClientEvent]) -> [(name: String, callID: String, input: String)] {
        events.compactMap {
            if case .toolStart(_, let name, let callID, let input) = $0 { return (name, callID, input) }
            return nil
        }
    }
}
