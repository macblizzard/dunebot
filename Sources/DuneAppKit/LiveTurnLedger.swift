import Foundation
import DuneKit

/// Pure lifecycle ledger for the single represented Live Activity turn. Kept separate from
/// ActivityKit and from the UI coordinator so its terminal, duplicate and stale-generation rules
/// are deterministic and unit-testable on any platform.
public struct LiveTurnLedger: Equatable, Sendable {
    public private(set) var active: LiveTurnActivity?
    public private(set) var lastCompleted: CompletedLiveTurn?

    public init() {}

    /// Register a turn that is actually running. Repeating the same bot/session returns the same
    /// immutable id (updating only to an earlier known host start time); a different bot/session
    /// replaces the active identity with a fresh id.
    @discardableResult
    public mutating func begin(botID: String, sessionID: SessionID?, startedAt: Date) -> LiveTurnActivity? {
        guard !botID.isEmpty else { return nil }
        if let current = active, current.botID == botID, current.sessionID == sessionID,
           startedAt <= current.startedAt {
            // Same turn (or an earlier host start for it): keep the immutable identity.
            if startedAt < current.startedAt {
                let earlier = LiveTurnActivity(id: current.id, botID: botID,
                                               sessionID: sessionID, startedAt: startedAt)
                active = earlier
                return earlier
            }
            return current
        }
        // A later start, a different bot or a different session is a new represented turn with a
        // fresh identity, so an old terminal can never settle it.
        let turn = LiveTurnActivity(botID: botID, sessionID: sessionID, startedAt: startedAt)
        active = turn
        return turn
    }

    /// Settle only the represented turn. A duplicate terminal is a no-op; the caller's terminal
    /// event carries the turn id it settled so a newer card can never be ended by an old event.
    @discardableResult
    public mutating func end(id: UUID? = nil, outcome: LiveTurnOutcome,
                             at: Date = Date(), text: String? = nil) -> CompletedLiveTurn? {
        guard let current = active else { return nil }
        if let id, id != current.id { return nil }
        active = nil
        let done = CompletedLiveTurn(id: current.id, botID: current.botID,
                                     sessionID: current.sessionID, outcome: outcome,
                                     endedAt: at, text: text)
        lastCompleted = done
        return done
    }

    /// Leaving the bot/conversation is not a terminal outcome: clear local identity silently so the
    /// coordinator removes the card by selection policy, never as Done.
    public mutating func clearSilently() {
        active = nil
    }
}
