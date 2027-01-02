import Foundation

extension BotMessageLabel {
    /// Resolve only names the current host's roster actually contains. Ambiguous display names
    /// are omitted; a profile id is always its own authoritative alias.
    public static func profileAliases(for bots: [Bot]) -> [String: String] {
        var aliases: [String: String] = [:]
        var names: [String: Set<String>] = [:]
        for bot in bots {
            aliases[bot.id.lowercased()] = bot.id
            names[bot.displayName.lowercased(), default: []].insert(bot.id)
        }
        for (name, profiles) in names where aliases[name] == nil && profiles.count == 1 {
            aliases[name] = profiles.first
        }
        return aliases
    }

    /// Structured participants always win. Older calls sometimes omitted `from_profile` and
    /// arrived as `Assistant → Atlas: Crony → Atlas: ...`. Recover that inner route only inside
    /// the explicit generic envelope, with a known sender and the same known recipient twice.
    /// Ordinary prose containing arrows/colons must never acquire a fabricated bot identity.
    public static func presentation(for entry: TranscriptEntry,
                                    aliases: [String: String],
                                    recipient: String) -> BotMessageLabel? {
        if let message = entry.botMessage { return message.label }
        guard let label = parse(entry.text) else { return nil }
        guard !label.isOutgoing, label.senderProfile == nil,
              label.senderLabel == "Assistant",
              aliases[label.targetLabel.lowercased()] == recipient,
              let arrow = label.body.range(of: " → ") else { return label }
        let name = String(label.body[..<arrow.lowerBound])
        guard !name.contains(where: { $0.isNewline }),
              let sender = aliases[name.lowercased()] else { return label }
        let rest = label.body[arrow.upperBound...]
        guard let colon = rest.range(of: ": ") else { return label }
        let target = String(rest[..<colon.lowerBound])
        let words = String(rest[colon.upperBound...])
        guard !target.contains(where: { $0.isNewline }),
              aliases[target.lowercased()] == recipient, !words.isEmpty else { return label }
        return BotMessageLabel(senderLabel: name, senderProfile: sender,
                               targetLabel: label.targetLabel, body: words,
                               isOutgoing: false, peerProfile: sender)
    }
}
