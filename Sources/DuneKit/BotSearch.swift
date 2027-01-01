import Foundation

/// One finding inside a bot's conversation.
///
/// The list's search used to answer with *bot names*. What a person remembers is a phrase, so a
/// finding says which bot, when, who wrote it, and the line around the match — the four things
/// needed to recognise the conversation before opening it.
public struct BotSearchHit: Identifiable, Hashable, Sendable {
    public let profile: String
    public let sessionID: String
    public let role: String
    /// When the message was written, as the host timestamps it.
    public let at: Date
    public let snippet: String
    /// The matched text as it was written, for highlighting.
    public let match: String
    /// Stable enough for `List`: two hits in the same session at the same instant are rare, and a
    /// duplicate id would cost a row rather than break the screen.
    public var id: String { "\(profile)|\(sessionID)|\(at.timeIntervalSince1970)|\(snippet.prefix(24))" }

    public var isOwner: Bool { role == "user" }

    public init(profile: String, sessionID: String, role: String, at: Date,
                snippet: String, match: String) {
        self.profile = profile
        self.sessionID = sessionID
        self.role = role
        self.at = at
        self.snippet = snippet
        self.match = match
    }
}

/// A page of findings, as the host answers it.
public struct BotSearchPage: Hashable, Sendable {
    public let hits: [BotSearchHit]
    /// How many the host found in total, for "12 matches" rather than "12 shown".
    public let total: Int
    public let more: Bool

    public static let empty = BotSearchPage(hits: [], total: 0, more: false)

    public init(hits: [BotSearchHit], total: Int, more: Bool) {
        self.hits = hits
        self.total = total
        self.more = more
    }

    public static func decode(_ data: Data) throws -> BotSearchPage {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw Failure.notADocument
        }
        let rows = root["results"] as? [[String: Any]] ?? []
        let hits: [BotSearchHit] = rows.compactMap { row in
            guard let profile = row["profile"] as? String,
                  let snippet = row["snippet"] as? String else { return nil }
            let stamp = (row["at"] as? Double) ?? Double(row["at"] as? Int ?? 0)
            return BotSearchHit(profile: profile,
                                sessionID: (row["session_id"] as? String) ?? "",
                                role: (row["role"] as? String) ?? "user",
                                at: Date(timeIntervalSince1970: stamp),
                                snippet: snippet,
                                match: (row["match"] as? String) ?? "")
        }
        return BotSearchPage(hits: hits,
                             total: (root["total"] as? Int) ?? hits.count,
                             more: (root["more"] as? Bool) ?? false)
    }

    public enum Failure: LocalizedError {
        case notADocument
        public var errorDescription: String? { "The host's search answer was not a document." }
    }
}

/// One bot speaking to another, as the bridge recorded it.
public struct BotTransfer: Identifiable, Hashable, Sendable {
    public let fromProfile: String?
    public let fromLabel: String
    public let toProfile: String
    public let text: String
    public let at: Date

    public var id: String { "\(fromProfile ?? fromLabel)|\(toProfile)|\(at.timeIntervalSince1970)|\(text.prefix(16))" }

    public init(fromProfile: String?, fromLabel: String, toProfile: String, text: String, at: Date) {
        self.fromProfile = fromProfile
        self.fromLabel = fromLabel
        self.toProfile = toProfile
        self.text = text
        self.at = at
    }

    public static func decodeList(_ data: Data) throws -> [BotTransfer] {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw BotSearchPage.Failure.notADocument
        }
        let rows = root["entries"] as? [[String: Any]] ?? []
        return rows.compactMap { row in
            guard let to = row["to_profile"] as? String, let text = row["text"] as? String else {
                return nil
            }
            let stamp = (row["at"] as? Double) ?? 0
            return BotTransfer(fromProfile: row["from_profile"] as? String,
                               fromLabel: (row["from_label"] as? String) ?? "assistant",
                               toProfile: to,
                               text: text,
                               at: Date(timeIntervalSince1970: stamp))
        }
    }
}

/// The label a bot-to-bot message carries in the target's own conversation:
/// `Assistant (cody) → Ops: the words`.
///
/// Parsing it is how a row written by a *bot* is told apart from one the owner typed — the
/// transcript stores both as a user row. The legacy label (no profile in brackets) still parses, so
/// messages written before this change keep their attribution; only the sender's profile is unknown.
public struct BotMessageLabel: Hashable, Sendable {
    public let senderLabel: String
    public let senderProfile: String?
    public let targetLabel: String
    public let body: String
    /// The host's own relay stamp is `Message from 🤖 name (@handle):` (and `Message to …` for the
    /// other side). Those are headers, not prose — the apps draw them above the bubble.
    public let isOutgoing: Bool
    /// The answer, when this row is the sender's copy of an exchange the target answered.
    ///
    /// Only the host-stored kind carries it: a row parsed out of a `Message from …` sentence never
    /// knows what came back, and drawing an empty reply block there would be inventing one.
    public let reply: String?
    /// The *other* bot's profile id, which is whose face the header draws. On the receiver's chat
    /// that is the sender; on the sender's chat it is the target — a row that drew its own bot's face
    /// on the outgoing side would look like the owner's message.
    public let peerProfile: String?

    public init(senderLabel: String,
                senderProfile: String?,
                targetLabel: String,
                body: String,
                isOutgoing: Bool,
                reply: String? = nil,
                peerProfile: String? = nil) {
        self.senderLabel = senderLabel
        self.senderProfile = senderProfile
        self.targetLabel = targetLabel
        self.body = body
        self.isOutgoing = isOutgoing
        self.reply = reply
        self.peerProfile = peerProfile
    }

    /// `Aria → Cody` — the one line that says which way the message went, on both chats.
    ///
    /// Always sender-then-receiver, whichever side of the exchange is being drawn: the arrow is the
    /// fact the row carries, and reversing it on the sender's chat would make the same exchange read
    /// two different ways on two screens.
    public var route: String {
        let name: (String) -> String = { id in
            guard let first = id.first else { return id }
            return first.uppercased() + id.dropFirst()
        }
        return "\(name(senderProfile ?? senderLabel)) → \(name(targetLabel))"
    }

    /// Prefix → the parsed label, or `nil` when this row was not written by another bot.
    public static func parse(_ text: String) -> BotMessageLabel? {
        if let stamp = parseRelayStamp(text) { return stamp }
        // "Assistant (cody) → Ops: body" / "Assistant → Ops: body"
        guard let arrow = text.range(of: " → ") else { return nil }
        let sender = String(text[text.startIndex..<arrow.lowerBound])
        let rest = String(text[arrow.upperBound...])
        guard let colon = rest.range(of: ": ") else { return nil }
        let target = String(rest[rest.startIndex..<colon.lowerBound])
        let body = String(rest[colon.upperBound...])

        // Only the host's historical Assistant stamp is an envelope. Ordinary assistant prose
        // often contains arrows (disk usage, migrations, pipelines) and colons; treating those as
        // participant delimiters invents a sender and strips the start of the bot's real reply.
        let senderLabel = "Assistant"
        var senderProfile: String?
        if sender == "Assistant" {
            // Old transcripts without a profile still use this exact, anchored sender stamp.
        } else if sender.hasPrefix("Assistant ("), sender.hasSuffix(")") {
            let inside = String(sender.dropFirst("Assistant (".count).dropLast())
            // Match the host profile-id alphabet, not arbitrary display text or a partial header.
            guard !inside.isEmpty,
                  inside.allSatisfy({ $0.isASCII &&
                      ($0.isLowercase || $0.isNumber || $0 == "-" || $0 == "_") }) else { return nil }
            senderProfile = inside
        } else {
            return nil
        }
        let trimmedTarget = target.trimmingCharacters(in: .whitespaces)
        guard !trimmedTarget.isEmpty, !body.isEmpty,
              !target.contains(where: { $0.isNewline }) else { return nil }
        return BotMessageLabel(senderLabel: senderLabel,
                               senderProfile: senderProfile,
                               targetLabel: trimmedTarget,
                               body: body,
                               isOutgoing: false)
    }

    /// The live bot relay's stamp, e.g. `Message from 🤖 atlas (@atlas): body`. The handle is the
    /// routing alias and the stable profile id; the friendly name is what belongs in the header.
    private static func parseRelayStamp(_ text: String) -> BotMessageLabel? {
        let outgoing: Bool
        let prefix: String
        if text.hasPrefix("Message from 🤖 ") {
            outgoing = false
            prefix = "Message from 🤖 "
        } else if text.hasPrefix("Message to 🤖 ") {
            outgoing = true
            prefix = "Message to 🤖 "
        } else {
            return nil
        }
        let afterPrefix = text.dropFirst(prefix.count)
        guard let colon = afterPrefix.range(of: ": ") else { return nil }
        let header = String(afterPrefix[afterPrefix.startIndex..<colon.lowerBound])
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let body = String(afterPrefix[colon.upperBound...])
        guard !header.isEmpty, !body.isEmpty else { return nil }

        var name = header
        var handle: String?
        if let open = header.lastIndex(of: "("), let close = header.lastIndex(of: ")"), open < close {
            // The stamp spells the handle `(@atlas)`: the `@` is routing punctuation, not part of
            // the profile id. Keeping it made every live stamp fall through as an opaque header.
            let raw = String(header[header.index(after: open)..<close])
            let inside = raw.hasPrefix("@") ? String(raw.dropFirst()) : raw
            if !inside.isEmpty, inside.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }) {
                handle = inside
                name = String(header[..<open]).trimmingCharacters(in: .whitespaces)
            }
        }
        guard !name.isEmpty else { return nil }
        return BotMessageLabel(senderLabel: name,
                               senderProfile: handle,
                               targetLabel: handle ?? name,
                               body: body,
                               isOutgoing: outgoing)
    }

    /// What the recipient's chat says above the words: `Message from <face> Cody`.
    public var incomingTitle: String {
        "Message from \(senderProfile.map { $0.capitalized } ?? senderLabel)"
    }

    /// The header actually drawn above the bubble. It names the **other** bot, whichever side of
    /// the exchange this row holds: the sender on the receiver's chat, the recipient on the
    /// sender's. A stored row carries that name in `targetLabel` (and names the peer); a legacy
    /// `Message to …` relay stamp names its recipient in `senderLabel` and only the handle in
    /// `targetLabel`, so it keeps the name the stamp wrote.
    public var headerTitle: String {
        guard isOutgoing else { return incomingTitle }
        if peerProfile == nil { return "Message to \(senderLabel)" }
        return "Message to \(targetLabel)"
    }

    /// What the sender's chat says: `Messaged <face> Aria`. The profile id is the stable name to
    /// show when the display name is not known yet.
    public var outgoingTitle: String { "Messaged \(targetLabel)" }
}
