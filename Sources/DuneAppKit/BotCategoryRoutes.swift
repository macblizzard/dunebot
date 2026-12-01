import Foundation
import DuneKit

/// Where a question about categories goes, decided in **one** place.
///
/// Categories were the engine's route: `bots.categories` on the relay socket. On a Dunebot host
/// there is no engine, so a Mac that assigned a bot to a group wrote it nowhere and the phone, which
/// asked the same absent route, showed every bot as Uncategorized. The host owns them now
/// (`duned/src/categories.rs`, one `0600` file), and this type is the rule that keeps an engine
/// host behaving exactly as it did:
///
/// 1. **Ask the host first.** `GET /v1/categories` (and every write beside it) is answered by
///    `duned` from its own file.
/// 2. **Fall back to the engine only when the host says the engine owns them** — `501` with
///    `code: "engine_only"`, or a `404` from a host older than the route
///    (`HostCategoryError.meansEngineOwns`). An engine-backed host answers exactly that, so its categories stay on
///    `bots.categories` and nothing changes for it.
/// 3. **Any other failure is the failure.** A timeout, a refused bearer or a malformed answer must
///    not silently become an engine read: that is how a write lands in a second truth.
///
/// Every read and every write in `AppModel` goes through `answer(host:engine:)`; no call site
/// decides this for itself, and a source that is not `.engine` means the host owns the groups (so a
/// bot's own `category` field, not an assignments map, is where its group comes from).
public struct BotCategoryRoutes: Sendable {

    /// Who answered — the list draws a bot's group from a different field for each.
    public enum Source: String, Sendable, Equatable {
        case host
        case engine
    }

    /// One answer: the document when the call produces one, and who produced it.
    ///
    /// `state` is `nil` for a host assignment (`PATCH /v1/bots/{bot}` answers with the bot, not the
    /// grouping): the caller re-reads the roster it already keeps, which is where a bot's group
    /// lives on a host that owns them.
    public struct Answer: Sendable {
        public let state: BotCategoryState?
        public let source: Source

        public init(state: BotCategoryState?, source: Source) {
            self.state = state
            self.source = source
        }
    }

    public typealias HostCall = @Sendable (HostCategoriesClient) async throws -> BotCategoryState?
    public typealias EngineCall = @Sendable () async throws -> BotCategoryState

    /// `nil` when the shell injected no host client (previews, tests): the engine route is then the
    /// only one there is, which is exactly the behaviour before categories were host-owned.
    private let host: HostCategoriesClient?

    public init(host: HostCategoriesClient?) {
        self.host = host
    }

    /// The precedence, whole. Two rules in one function so a caller cannot get half of it.
    public func answer(host call: HostCall, engine: EngineCall) async throws -> Answer {
        if let host {
            do {
                return Answer(state: try await call(host), source: .host)
            } catch let error as HostCategoryError where error.meansEngineOwns {
                // The host has an engine and the categories are its own: ask it, as before.
            }
        }
        return Answer(state: try await engine(), source: .engine)
    }
}
