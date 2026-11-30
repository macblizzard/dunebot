import DuneKit
import Foundation

/// Which composer verbs a host can actually carry out.
///
/// The composer's menu is the one surface where every capability the app offers in a conversation
/// is listed side by side — `/new`, `/reset`, `/compact`, `/model` — and before this gate each of
/// them took the engine's path whatever the host was. On a host with no engine that meant a menu
/// row that answered "not connected" over a host that was working: the owner's complaint, one
/// command at a time.
///
/// The answer comes from `HostRoute`, not from here: this file only says *which* capability each
/// verb needs. A verb whose capability has no path on this host is not in the set, so it is not
/// drawn — the table already decided whether that is "hidden" or "disabled with a reason".
public extension DuneCommandAction {

    /// The capabilities this verb needs from the host, most fundamental first.
    ///
    /// A verb with more than one (`/reset` archives, renames and mints) is offered only when every
    /// step is available: a reset that archived a conversation and then could not make another
    /// would leave the bot with none.
    var hostRoutes: [HostRoute] {
        switch self {
        case .newSession:
            return [.sessionCreate]
        case .resetConversation:
            return [.sessionArchive, .sessionTitle, .sessionCreate]
        case .compact:
            return [.sessionCompress]
        case .memory:
            // One capability, not two: a bot's memory is the `memory` instruction document, and the
            // pane reads and writes it through the same route either way.
            return [.botMemory]
        case .help, .insertOnly, .model, .reasoning, .status:
            // Nothing this window asks the engine for: help is local, `/model` and `/reasoning`
            // open a sheet whose own route is `botEdit`, and the rest are text for the host.
            return []
        }
    }
}

/// Keeps only the verbs this host can serve, in the order they were given.
public enum HostCommandGate {

    /// - Parameters:
    ///   - actions: the verbs the surface knows how to run natively.
    ///   - presentation: `AppModel.presentation(of:)` — the table's answer for this host.
    public static func allowed(_ actions: [DuneCommandAction],
                               presentation: (HostRoute) -> HostRoute.Presentation) -> Set<DuneCommandAction> {
        Set(actions.filter { action in
            action.hostRoutes.allSatisfy { route in
                if case .available = presentation(route) { return true }
                return false
            }
        })
    }
}
