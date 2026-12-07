import Combine
import DuneKit
import Foundation

// MARK: - What a Shortcut asked for

/// The two things a Shortcut can ask the app's own screens to do.
///
/// Sending is the third verb and needs no screen: `SendMessageIntent` talks to the host itself. A
/// request is only for the moves that are a push in the app — opening a conversation, and opening
/// one with the microphone already listening.
enum ShortcutBotAction: String, Codable, Sendable {
    case open
    case talk
}

/// One ask, handed from an `AppIntent` (which has no view) to the views that do.
///
/// Persisted as well as published: Siri routinely performs the intent *before* the first SwiftUI
/// task has run, so the request has to outlive the notification that announced it.
struct ShortcutBotRequest: Codable, Equatable, Sendable, Identifiable {
    var id: UUID
    var botID: String
    var action: ShortcutBotAction
    var createdAt: Date

    /// How long an unclaimed request stays live. Long enough for onboarding, a lock screen, or a
    /// slow first roster; short enough that a request from yesterday does not open a conversation
    /// with the microphone on.
    static let lifetime: TimeInterval = 10 * 60

    var isFresh: Bool { Date().timeIntervalSince(createdAt) < Self.lifetime }

    static func open(_ botID: String) -> ShortcutBotRequest {
        ShortcutBotRequest(id: UUID(), botID: botID, action: .open, createdAt: Date())
    }

    static func talk(_ botID: String) -> ShortcutBotRequest {
        ShortcutBotRequest(id: UUID(), botID: botID, action: .talk, createdAt: Date())
    }
}

/// The hand-off between the intents and the shell.
///
/// One instance, because there is one app process: an intent writes, the bots tab consumes, and
/// the conversation screen takes the talk half. The list only consumes once the bot it names is in
/// the roster — a cold launch from Siri beats `GET /v1/bots` by a wide margin.
final class ShortcutInbox: ObservableObject {
    static let shared = ShortcutInbox()

    /// The newest ask, for the list to observe.
    @Published private(set) var request: ShortcutBotRequest?
    /// A talk ask that has been handed to a conversation — set after the list has proved the bot
    /// exists and pushed it, read once by that screen.
    @Published private(set) var talkBotID: String?

    private let key = "dunebot.shortcut.botRequest"
    private let defaults: UserDefaults

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        guard let data = defaults.data(forKey: key),
              let decoded = try? JSONDecoder().decode(ShortcutBotRequest.self, from: data) else { return }
        // A request that outlived its window is history, not a pending tap.
        if decoded.isFresh {
            request = decoded
        } else {
            defaults.removeObject(forKey: key)
        }
    }

    /// An intent's write. Always replaces: the newest ask is the one the person just made.
    func submit(_ request: ShortcutBotRequest) {
        self.request = request
        if let data = try? JSONEncoder().encode(request) {
            defaults.set(data, forKey: key)
        }
    }

    /// What the list may act on now. Not consumed here: a request that names a bot the roster does
    /// not have yet has to wait for that roster.
    var pending: ShortcutBotRequest? {
        guard let request, request.isFresh else { return nil }
        return request
    }

    /// The list claims a request for the bot it found, and with it the talk half.
    func consume(_ request: ShortcutBotRequest) {
        guard self.request?.id == request.id else { return }
        self.request = nil
        defaults.removeObject(forKey: key)
        if request.action == .talk {
            talkBotID = request.botID
        }
    }

    /// A conversation screen takes the talk ask — exactly once.
    func takeTalk(botID: String) -> Bool {
        guard talkBotID == botID else { return false }
        talkBotID = nil
        return true
    }
}

// MARK: - The host, without a screen

/// The failures an intent can show. Sentences, like the rest of the app: Shortcuts prints
/// `errorDescription` verbatim under the action's row.
enum ShortcutHostError: LocalizedError {
    case notPaired
    case noBots
    case emptyMessage
    case turnRunning
    case host(String)

    var errorDescription: String? {
        switch self {
        case .notPaired:
            return "Open Dunebot and connect it to your host first."
        case .noBots:
            return "Your host answered with no bots."
        case .emptyMessage:
            return "There is nothing to send."
        case .turnRunning:
            return "That bot is already answering. Wait for the reply in Dunebot."
        case .host(let message):
            return message
        }
    }
}

/// The host as an intent sees it: the open pairing, one credential per host, and the two routes
/// the four actions need.
///
/// Deliberately not `AppEnvironment`: that object is a view's lifetime (a splash, a socket, a
/// model), and an intent can run while no window exists. This reads the same persisted pairing the
/// app writes and builds the same `BotEventsClient`, so there is one credential path, not two.
enum ShortcutHost {
    /// One credential per host for this process, so Siri's "send, then open, then talk" mints one
    /// 300-second access token rather than three.
    private static let credentials = HostCredentials()

    private struct Resolved {
        let host: PairedHost
        let credential: HostCredential
    }

    private static func resolve() async throws -> Resolved {
        let pair: (host: PairedHost, source: HostCredential.Source)? = await MainActor.run {
            let store = HostStore()
            guard let host = store.host, let source = store.credentialSource else { return nil }
            return (host, source)
        }
        guard let pair else { throw ShortcutHostError.notPaired }
        let credential = await credentials.credential(origin: pair.host.baseURL, source: pair.source)
        return Resolved(host: pair.host, credential: credential)
    }

    private static func client(_ resolved: Resolved) -> BotEventsClient {
        BotEventsClient(endpoint: {
            HostEndpoint(baseURL: resolved.host.baseURL, credential: resolved.credential)
        })
    }

    /// `GET /v1/bots`, as the shortcuts' own list.
    static func roster() async throws -> [BotEntity] {
        let resolved = try await resolve()
        do {
            let document = try await client(resolved).roster()
            // `hidden` is the *conversation's* flag, not the bot's: the app's own list draws these
            // bots, so the shortcuts' roster must not quietly be a smaller list.
            let bots = document.bots
                .map { BotEntity(id: $0.id, name: $0.name) }
                .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
            BotEntityCache.store(bots)
            return bots
        } catch let error as BotEventsError {
            throw ShortcutHostError.host(error.message)
        }
    }

    /// The roster, falling back to the last one that answered. Siri's picker is not worth a 20-second
    /// wait behind an unreachable host; the cached rows are the same names the person saw last.
    static func rosterOrCached() async -> [BotEntity] {
        (try? await roster()) ?? BotEntityCache.load()
    }

    /// `POST /v1/bots/{bot}/messages`. The reply lands in the app's own transcript and banners; an
    /// intent gets the turn id and nothing else, because a turn can run for hours.
    static func send(botID: String, text: String) async throws -> String {
        let resolved = try await resolve()
        do {
            return try await client(resolved).send(bot: botID, text: text).turnID
        } catch let error as BotEventsError {
            switch error {
            case .turnRunning: throw ShortcutHostError.turnRunning
            default: throw ShortcutHostError.host(error.message)
            }
        }
    }
}

/// The last roster any intent saw, in `UserDefaults`: the picker's first frame without a round trip,
/// and the answer when the host is asleep.
enum BotEntityCache {
    private static let key = "dunebot.shortcut.bots"

    static func store(_ bots: [BotEntity]) {
        guard let data = try? JSONEncoder().encode(bots) else { return }
        UserDefaults.standard.set(data, forKey: key)
    }

    static func load() -> [BotEntity] {
        guard let data = UserDefaults.standard.data(forKey: key),
              let bots = try? JSONDecoder().decode([BotEntity].self, from: data) else {
            return []
        }
        return bots.filter { !$0.id.isEmpty }
    }
}
