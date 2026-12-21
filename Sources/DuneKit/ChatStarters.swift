import Foundation

/// One suggestion row on an empty chat. Picking it fills the composer draft for editing; it never
/// sends a turn. The words come from the bot's own name and description so a niche bot offers a
/// sensible first turn instead of three generic prompts.
public struct ChatStarter: Equatable, Sendable, Identifiable {
    public let title: String
    public let symbol: String
    public let draft: String

    public var id: String { title }

    public init(title: String, symbol: String, draft: String) {
        self.title = title
        self.symbol = symbol
        self.draft = draft
    }

    /// Three starters for a bot. The role words are matched from its name and description — the
    /// only vocabulary the host shares for every bot — falling back to day-planning prompts.
    public static func suggestions(bot: String, about: String?) -> [ChatStarter] {
        let plan = ChatStarter(title: "Plan my day", symbol: "checklist",
                               draft: "Help me plan today. Ask what’s on my list, then suggest what to tackle first and why.")
        let update = ChatStarter(title: "Draft a project update", symbol: "envelope",
                                 draft: "Help me write a short project update. Ask what changed, what’s blocked and what comes next.")
        let notes = ChatStarter(title: "Summarize my notes", symbol: "doc.text.fill",
                                draft: "Summarize the notes I share into key decisions, open questions and next steps.")
        let review = ChatStarter(title: "Review recent changes", symbol: "plus.forwardslash.minus",
                                 draft: "Review recent changes in this project. Flag possible regressions and missing tests. Leave the files unchanged.")
        let compare = ChatStarter(title: "Compare my options", symbol: "rectangle.split.2x1",
                                  draft: "Help me compare my options. Ask what I’m choosing between and which tradeoffs matter most.")
        let testPlan = ChatStarter(title: "Make a test plan", symbol: "checklist",
                                   draft: "Help me design a test plan for a change. Ask about the feature and the risks first.")
        let explain = ChatStarter(title: "Explain the code", symbol: "doc.text.fill",
                                  draft: "Walk me through the code I share. Explain the main flow, assumptions and edge cases.")
        let checkClaim = ChatStarter(title: "Check a claim", symbol: "magnifyingglass",
                                     draft: "Help me check a claim. Ask me for the claim and its source, then separate the evidence from assumptions.")
        let actions = ChatStarter(title: "Find action items", symbol: "checklist",
                                  draft: "Turn the notes I share into action items. Include owners and dates only when the notes mention them.")
        let polish = ChatStarter(title: "Polish a draft", symbol: "square.and.pencil",
                                 draft: "Help me tighten a draft while keeping my voice. Ask me for the text and who will read it.")

        let words = Set([bot, about ?? ""].joined(separator: " ")
            .lowercased().split { !$0.isLetter }.map(String.init))
        if !words.isDisjoint(with: ["code", "coding", "developer", "engineering", "builds", "software", "dev"]) {
            return [review, testPlan, explain]
        }
        if !words.isDisjoint(with: ["research", "researcher", "analysis", "analyst", "reading"]) {
            return [compare, checkClaim, notes]
        }
        if !words.isDisjoint(with: ["notes", "meetings", "notetaker", "meeting"]) {
            return [notes, actions, update]
        }
        if !words.isDisjoint(with: ["writing", "write", "writer", "editor", "email", "replies"]) {
            return [update, polish, notes]
        }
        return [plan, compare, notes]
    }
}
