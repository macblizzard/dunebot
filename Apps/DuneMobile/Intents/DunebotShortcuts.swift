import AppIntents

/// The four actions Siri knows without any setup, and the tiles the Shortcuts app offers first.
///
/// "Talk to a Bot" leads on purpose: a voice conversation is the one thing that should not need the
/// app opened by hand, and Siri's phrase for it is the shortest path from a locked phone to a bot
/// that is listening.
struct DunebotShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: TalkToBotIntent(),
                    phrases: [
                        "Talk to \(\.$bot) in \(.applicationName)",
                        "Start a voice conversation in \(.applicationName)",
                    ],
                    shortTitle: "Talk to a Bot",
                    systemImageName: "waveform")
        AppShortcut(intent: SendMessageIntent(),
                    phrases: [
                        "Send a message with \(.applicationName)",
                        "Message a bot in \(.applicationName)",
                    ],
                    shortTitle: "Send a Message",
                    systemImageName: "paperplane")
        AppShortcut(intent: OpenBotIntent(),
                    phrases: [
                        "Open a bot in \(.applicationName)",
                        "Open \(\.$bot) in \(.applicationName)",
                    ],
                    shortTitle: "Open a Bot",
                    systemImageName: "bubble.left.and.bubble.right")
        AppShortcut(intent: ListBotsIntent(),
                    phrases: [
                        "List bots in \(.applicationName)",
                    ],
                    shortTitle: "List Bots",
                    systemImageName: "square.grid.2x2")
    }
}
