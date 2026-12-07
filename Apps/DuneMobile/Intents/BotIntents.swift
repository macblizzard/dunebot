import AppIntents
import Foundation

// MARK: - List

/// The roster, as names Shortcuts can choose from.
///
/// Returns plain strings rather than entities so a saved shortcut can feed the names into its own
/// logic; every verb below also accepts a typed name through `BotEntityQuery`.
struct ListBotsIntent: AppIntent {
    static let title: LocalizedStringResource = "List Bots"
    static let description = IntentDescription("Lists the bots the connected host serves.")

    func perform() async throws -> some IntentResult & ReturnsValue<[String]> & ProvidesDialog {
        let bots = try await ShortcutHost.roster()
        guard !bots.isEmpty else { throw ShortcutHostError.noBots }
        let names = bots.map(\.name)
        let preview = names.prefix(6).joined(separator: ", ")
        let rest = names.count > 6 ? " and \(names.count - 6) more" : ""
        return .result(value: names,
                       dialog: "\(names.count) bots on this host: \(preview)\(rest).")
    }
}

// MARK: - Open

/// Push one bot's conversation — the same one-open gate a tap on its row uses.
struct OpenBotIntent: AppIntent {
    static let title: LocalizedStringResource = "Open a Bot"
    static let description = IntentDescription("Opens a bot's conversation in Dunebot.")
    /// The request is a push: the app has to be on screen for it to happen.
    static let openAppWhenRun: Bool = true

    @Parameter(title: "Bot")
    var bot: BotEntity

    static var parameterSummary: some ParameterSummary {
        Summary("Open \(\.$bot)")
    }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let request = ShortcutBotRequest.open(bot.id)
        await MainActor.run { ShortcutInbox.shared.submit(request) }
        return .result(dialog: "Opening \(bot.name).")
    }
}

// MARK: - Send

/// One turn, sent from Shortcuts. The reply is the app's: turns can run for hours, and a Shortcuts
/// action gets seconds — so this reports the turn id and the banner does the rest.
struct SendMessageIntent: AppIntent {
    static let title: LocalizedStringResource = "Send a Message"
    static let description = IntentDescription(
        "Sends a message to a bot. The reply arrives in Dunebot, not in the shortcut's result.")
    /// No screen needed: `POST /v1/bots/{bot}/messages` is the same route the composer uses.
    static let openAppWhenRun: Bool = false

    @Parameter(title: "Bot")
    var bot: BotEntity

    @Parameter(title: "Message", requestValueDialog: "What should I say?")
    var message: String

    static var parameterSummary: some ParameterSummary {
        Summary("Send \(\.$message) to \(\.$bot)")
    }

    func perform() async throws -> some IntentResult & ReturnsValue<String> & ProvidesDialog {
        let text = message.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { throw ShortcutHostError.emptyMessage }
        let turn = try await ShortcutHost.send(botID: bot.id, text: text)
        return .result(value: turn,
                       dialog: "Sent to \(bot.name). The reply will arrive in Dunebot.")
    }
}

// MARK: - Talk

/// The hands-free conversation, started from Siri or a Shortcut: the bot's conversation is pushed
/// and its voice loop takes the microphone as soon as the host session is open.
///
/// This is the action the whole feature exists for — "Hey Siri, talk to Aria in Dunebot" should end
/// with the phone in a spoken conversation, not on a chat screen waiting for a typed word.
struct TalkToBotIntent: AppIntent {
    static let title: LocalizedStringResource = "Talk to a Bot"
    static let description = IntentDescription(
        "Starts a hands-free voice conversation with a bot: it listens, answers out loud, and keeps listening.")
    static let openAppWhenRun: Bool = true

    @Parameter(title: "Bot")
    var bot: BotEntity

    static var parameterSummary: some ParameterSummary {
        Summary("Talk to \(\.$bot)")
    }

    func perform() async throws -> some IntentResult & ProvidesDialog {
        let request = ShortcutBotRequest.talk(bot.id)
        await MainActor.run { ShortcutInbox.shared.submit(request) }
        return .result(dialog: "Talking to \(bot.name).")
    }
}
