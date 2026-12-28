import Foundation

// MARK: - The limit

/// The Limit row's three choices: 25, 100 or 500 chats.
///
/// A dial in steps of ten invites the question "is 137 better than 136", which it is not: the limit
/// is a decision between three sizes of cache, and 100 is the balance the screen has always
/// recommended. Everything that stores a limit goes through here, so a value written by a hand-
/// edited settings file, an older build (which had a 1…1000 stepper) or a test can only ever land
/// on one of the three.
///
/// **The unit is a chat**, and a chat is one conversation: one row of the chat list (a bot's endless
/// conversation) and one cached transcript. Both of those directories are capped by the same
/// number, so neither the Chat List row nor the chat count in Usage can ever read higher than the
/// limit.
public enum CacheChatLimit {
    /// The offered sizes, smallest first. Every stored limit is one of these.
    public static let options = [25, 100, 500]
    /// What a fresh install keeps.
    public static let standard = 100

    /// Whether a value is one the picker offers. Used by tests and by anything that has to tell a
    /// migrated value from a chosen one.
    public static func allows(_ chats: Int) -> Bool {
        options.contains(chats)
    }

    /// The offered size a stored value stands for.
    ///
    /// Nearest wins, and a value exactly between two sizes (300, say) goes to the **smaller** one:
    /// when the stored number is ambiguous the safe answer is the cache that keeps less, not the
    /// one that silently grows to half a thousand chats. A negative or zero limit — which the old
    /// stepper's range let a hand-edited file contain — lands on the floor.
    public static func nearest(to chats: Int) -> Int {
        // Clamped before any arithmetic so `Int.min` cannot overflow its way to a wrong answer.
        let value = max(chats, 0)
        var best = options[0]
        var bestDistance = Int.max
        for option in options {
            let distance = abs(option - value)
            if distance < bestDistance {
                best = option
                bestDistance = distance
            }
        }
        return best
    }

    /// "100 chats" — the number and its unit, the same words in the picker and in every Usage row.
    public static func label(_ chats: Int) -> String {
        chats == 1 ? "1 chat" : "\(chats) chats"
    }
}

/// Copy the two Caching surfaces share word for word.
///
/// The Mac tab and the phone screen draw the same state, so they must not describe it differently;
/// the strings live here rather than in either view so "the same words" is a fact about the code
/// instead of a habit of whoever edits the second file.
public enum CacheCopy {
    public static let title = "Caching"
    public static let sectionsHeader = "Cached On This Device"
    public static let sectionsFooter = "Turning a section off deletes what this device kept for it. Nothing is removed from the host."
    public static let limitTitle = "Limit"
    public static let usageHeader = "Usage"
    public static let totalRow = "Total on this device"
    public static let resetTitle = "Reset Cache"
    public static let resetConfirmTitle = "Reset the cache?"
    public static let resetConfirmMessage = "Only this device's copy is deleted. Nothing is removed from the host."
    public static let resetFooter = "Deletes every cached item on this device. Bots and their conversations stay on the host and load again from it."
}

// MARK: - What the cache keeps

/// One of the three things the Caching screen can switch off.
///
/// The three are separate *directories*, not one bucket with a flag: switching one off is a delete
/// of exactly what it kept, and a cache with a section disabled must leave nothing behind for it on
/// disk. The raw values are the directory names — stable, because a cache written by one build is
/// read by the next.
public enum CacheSection: String, CaseIterable, Codable, Hashable, Sendable {
    /// The chat directory: one row per conversation, with its preview.
    ///
    /// The row's count is in **chats**, not "entries" and not "bots": the Limit counts chats, and a
    /// number under this switch has to be in the same unit as the number the Limit is set to, or
    /// the screen reads as a contradiction ("limit 100, 190 bots"). A bot has exactly one endless
    /// conversation in this app, so a row is a chat.
    case chatList = "chat-list"
    /// The transcript rows of chats this device has opened.
    case messages
    /// The images, files and links mentioned inside those rows.
    case filesAndLinks = "files-and-links"

    public var title: String {
        switch self {
        case .chatList: return "Chat List"
        case .messages: return "Messages"
        case .filesAndLinks: return "Files & Links"
        }
    }

    /// The one-line explanation under each switch. Both apps draw these exact words.
    public var explanation: String {
        switch self {
        case .chatList:
            return "Names, previews and times for your chats, so the list opens without waiting for the host."
        case .messages:
            return "Recent messages from chats you have opened, so a chat has something to show."
        case .filesAndLinks:
            return "Files and links mentioned in those messages, indexed for quick access."
        }
    }

    /// What the Usage row counts: "18 chats", "412 messages", "37 items".
    ///
    /// The chat list is counted in chats, because that is the unit the Limit is set in — a count in
    /// any other unit would make a resumed cache look like it broke the limit.
    public var countNoun: String {
        switch self {
        case .chatList: return "chats"
        case .messages: return "messages"
        case .filesAndLinks: return "items"
        }
    }
}

/// What the Caching screen's switches and Limit store.
///
/// Defaults are all-on and 100 chats: caching is what makes the app usable on a train, so a fresh
/// install should have it, and 100 is the option the screen calls "a good balance for daily use".
/// `chatLimit` is always one of `CacheChatLimit.options` — the decoder and `clampLimit()` put a
/// value from an older build (or a hand-edited file) on the nearest option rather than trusting it.
/// Persisted beside the cache (`settings.json`), not in `UserDefaults`: the copies must never
/// disagree with the files they govern, and resetting the cache must not reset the switches.
public struct CachePreferences: Codable, Equatable, Sendable {
    public var chatListEnabled: Bool
    public var messagesEnabled: Bool
    public var filesAndLinksEnabled: Bool
    public var chatLimit: Int

    public init(chatListEnabled: Bool = true,
                messagesEnabled: Bool = true,
                filesAndLinksEnabled: Bool = true,
                chatLimit: Int = CacheChatLimit.standard) {
        self.chatListEnabled = chatListEnabled
        self.messagesEnabled = messagesEnabled
        self.filesAndLinksEnabled = filesAndLinksEnabled
        self.chatLimit = chatLimit
    }

    public static let standard = CachePreferences()

    public func isEnabled(_ section: CacheSection) -> Bool {
        switch section {
        case .chatList: return chatListEnabled
        case .messages: return messagesEnabled
        case .filesAndLinks: return filesAndLinksEnabled
        }
    }

    public mutating func set(_ section: CacheSection, enabled: Bool) {
        switch section {
        case .chatList: chatListEnabled = enabled
        case .messages: messagesEnabled = enabled
        case .filesAndLinks: filesAndLinksEnabled = enabled
        }
    }

    /// Put a limit on the nearest offered option.
    ///
    /// This is the migration path as well as the guard: a settings file written by the build with a
    /// 1…1000 stepper can hold 137 or 196, and the screen now offers three choices. The stored value
    /// is not merely displayed as one of them — it is rewritten, so the number the cache enforces and
    /// the number the picker shows are the same one.
    public mutating func clampLimit() {
        chatLimit = CacheChatLimit.nearest(to: chatLimit)
    }

    // A settings file from a newer build may omit a key; decoding must fill in the default rather
    // than fail the whole document and silently switch caching off.
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let defaults = CachePreferences.standard
        chatListEnabled = try container.decodeIfPresent(Bool.self, forKey: .chatListEnabled) ?? defaults.chatListEnabled
        messagesEnabled = try container.decodeIfPresent(Bool.self, forKey: .messagesEnabled) ?? defaults.messagesEnabled
        filesAndLinksEnabled = try container.decodeIfPresent(Bool.self, forKey: .filesAndLinksEnabled) ?? defaults.filesAndLinksEnabled
        chatLimit = try container.decodeIfPresent(Int.self, forKey: .chatLimit) ?? defaults.chatLimit
        clampLimit()
    }
}

/// How much the cache actually occupies, measured from the files themselves.
///
/// Not an estimate: every number is a sum of real file sizes and a count of decoded rows, because
/// the whole point of the Usage section is that it answers "what will I get back if I reset this".
public struct CacheUsage: Equatable, Sendable {
    public struct SectionUse: Equatable, Sendable {
        public let bytes: Int
        public let count: Int

        public init(bytes: Int = 0, count: Int = 0) {
            self.bytes = max(0, bytes)
            self.count = max(0, count)
        }

        public static let zero = SectionUse()
    }

    public let sections: [CacheSection: SectionUse]
    /// Chats with at least one cached file — the transcripts the Limit governs.
    ///
    /// The unit is chats, like `CacheSection.chatList`'s count and the Limit itself, so no
    /// chat-unit number on the screen can read higher than the limit. `count(.messages)` is the
    /// other unit on purpose: it counts message rows *inside* those chats.
    public let chatCount: Int

    public init(sections: [CacheSection: SectionUse] = [:], chatCount: Int = 0) {
        self.sections = sections
        self.chatCount = max(0, chatCount)
    }

    public static let empty = CacheUsage(
        sections: Dictionary(uniqueKeysWithValues: CacheSection.allCases.map { ($0, SectionUse.zero) }),
        chatCount: 0)

    public var totalBytes: Int {
        sections.values.reduce(0) { $0 + $1.bytes }
    }

    public func use(_ section: CacheSection) -> SectionUse {
        sections[section] ?? .zero
    }

    public func bytes(_ section: CacheSection) -> Int {
        use(section).bytes
    }

    public func count(_ section: CacheSection) -> Int {
        use(section).count
    }
}

/// The cache's own byte and count formatting, so the Mac tab and the phone screen cannot disagree
/// about what "1.2 MB" means. Decimal units, the same convention as the system's storage screen.
public enum CacheFormat {
    public static func size(_ bytes: Int) -> String {
        let value = max(0, bytes)
        if value < 1_000 { return "\(value) B" }
        let kilobytes = Double(value) / 1_000
        if kilobytes < 1_000 { return String(format: "%.0f KB", kilobytes) }
        let megabytes = kilobytes / 1_000
        if megabytes < 10 { return String(format: "%.1f MB", megabytes) }
        if megabytes < 1_000 { return String(format: "%.0f MB", megabytes) }
        return String(format: "%.1f GB", megabytes / 1_000)
    }

    public static func count(_ value: Int, _ section: CacheSection) -> String {
        let noun = section.countNoun
        // "1 messages" is the kind of line that makes a screen feel unfinished.
        let word = (value == 1) ? String(noun.dropLast()) : noun
        return "\(value) \(word)"
    }

    /// One Usage row's value: the count in its own unit and the size, "18 chats · 412 KB".
    ///
    /// Shared by the phone's Caching screen and the Mac's tab so the same cache cannot be described
    /// with two different strings.
    public static func detail(for section: CacheSection, in usage: CacheUsage) -> String {
        let use = usage.use(section)
        return "\(count(use.count, section)) · \(size(use.bytes))"
    }
}

// MARK: - Stored shapes

/// A bot as the list needs it, without the `Bot` type's non-`Codable` construction rules.
public struct CachedBot: Codable, Hashable, Sendable {
    public var id: String
    public var name: String
    public var displayName: String
    public var label: String
    public var avatarInitials: String
    public var description: String?
    /// The owner's group for this bot on a host-owned grouping. Optional so a document written
    /// before this field existed still decodes; after the next fresh roster it is preserved and
    /// the cached home can draw the real groups on the first frame instead of "Uncategorized".
    public var category: String?

    public init(bot: Bot) {
        id = bot.id
        name = bot.name
        displayName = bot.displayName
        label = bot.label
        avatarInitials = bot.avatarInitials
        description = bot.description
        category = bot.category
    }

    public var bot: Bot {
        Bot(id: id, name: name, displayName: displayName, label: label,
            avatarInitials: avatarInitials, description: description, category: category)
    }
}

/// A bot row's third line, as the bridge reported it.
public struct CachedPreview: Codable, Hashable, Sendable {
    public var text: String
    public var role: String
    public var timestamp: Double?

    public init(text: String, role: String = "assistant", timestamp: Double? = nil) {
        self.text = text
        self.role = role
        self.timestamp = timestamp
    }

    public init(_ preview: BotConversationPreview) {
        text = preview.text
        role = preview.role
        timestamp = preview.timestamp
    }
}

/// The Chat List section: who the bots are and what their rows said the last time the host answered.
public struct CachedChatList: Codable, Sendable {
    public static let currentSchema = 1

    public var schema: Int
    public var savedAt: Double
    public var bots: [CachedBot]
    public var previews: [String: CachedPreview]
    /// Unread counts are stored so the document is a faithful snapshot, but they are **never**
    /// painted from the cache: a badge is a claim about right now, and a stale one is a lie the user
    /// reads as "something arrived".
    public var unread: [String: Int]
    /// The category definitions/order last answered for this host, stored with the roster so the
    /// first frame draws bots and their groups from one coherent snapshot.
    public var categories: BotCategoryState?

    public init(schema: Int = CachedChatList.currentSchema,
                savedAt: Double = 0,
                bots: [CachedBot] = [],
                previews: [String: CachedPreview] = [:],
                unread: [String: Int] = [:],
                categories: BotCategoryState? = nil) {
        self.schema = schema
        self.savedAt = savedAt
        self.bots = bots
        self.previews = previews
        self.unread = unread
        self.categories = categories
    }
}

/// One tool row's detail, flattened for storage (`ToolDetail` is not `Codable`).
public struct CachedTool: Codable, Hashable, Sendable {
    public var name: String
    public var context: String?
    public var args: String?
    public var content: String?
    public var labels: [String]

    public init(_ detail: TranscriptEntry.ToolDetail) {
        name = detail.name
        context = detail.context
        args = detail.args
        content = detail.content
        labels = detail.labels
    }

    public var detail: TranscriptEntry.ToolDetail {
        TranscriptEntry.ToolDetail(name: name, context: context, args: args,
                                   content: content, labels: labels)
    }
}

/// The participants of a cached bot-message row, flattened for storage.
///
/// Optional on `CachedMessage` on purpose: a cache written before bot messages existed decodes with
/// no block, and a row is still the message it was.
public struct CachedBotMessage: Codable, Hashable, Sendable {
    public var from: String
    public var to: String
    public var direction: String
    public var text: String
    public var reply: String?

    public init(_ bot: TranscriptEntry.BotMessage) {
        from = bot.from
        to = bot.to
        direction = bot.direction
        text = bot.text
        reply = bot.reply
    }

    public var message: TranscriptEntry.BotMessage {
        TranscriptEntry.BotMessage(from: from, to: to, direction: direction,
                                   text: text, reply: reply)
    }
}

/// One cached transcript row. Attachments' bytes are deliberately absent: the pictures already
/// have their own store (`AttachmentImageStore`) and duplicating them here would double the cache
/// for no benefit.
public struct CachedMessage: Codable, Hashable, Sendable {
    public var id: String
    public var rowID: Int64?
    public var role: String
    public var text: String
    public var at: Double?
    public var tool: CachedTool?
    public var bot: CachedBotMessage?

    public init(_ entry: TranscriptEntry) {
        id = entry.id
        rowID = entry.rowID
        role = entry.role.rawValue
        text = entry.text
        // Host timestamps are epoch seconds; milliseconds are normalised so a relaunch does not
        // suddenly place a message in the year 57000.
        at = entry.at.map { $0.timeIntervalSince1970 }
        tool = entry.tool.map(CachedTool.init)
        bot = entry.botMessage.map(CachedBotMessage.init)
    }

    public var entry: TranscriptEntry {
        TranscriptEntry(id: id,
                        rowID: rowID,
                        role: TranscriptEntry.Role(rawValue: role) ?? .system,
                        text: text,
                        at: at.map { Date(timeIntervalSince1970: $0) },
                        tool: tool?.detail,
                        attachments: [],
                        botMessage: bot?.message)
    }
}

/// The Messages section for one chat.
public struct CachedTranscript: Codable, Sendable {
    public static let currentSchema = 1

    public var schema: Int
    public var chatID: String
    public var savedAt: Double
    /// Where older rows continue from, when the host gave one and the rows were not truncated.
    public var cursor: Int?
    public var total: Int
    public var entries: [CachedMessage]

    public init(schema: Int = CachedTranscript.currentSchema,
                chatID: String,
                savedAt: Double = 0,
                cursor: Int? = nil,
                total: Int = 0,
                entries: [CachedMessage] = []) {
        self.schema = schema
        self.chatID = chatID
        self.savedAt = savedAt
        self.cursor = cursor
        self.total = total
        self.entries = entries
    }

    public var messages: [TranscriptEntry] {
        entries.map(\.entry)
    }
}

/// What an attachment/link index row is.
public enum CachedLinkKind: String, Codable, Hashable, Sendable {
    case image
    case file
    case link
}

/// One file, picture or URL found in a chat's cached messages.
public struct CachedLink: Codable, Hashable, Sendable, Identifiable {
    public var id: String
    public var kind: CachedLinkKind
    /// The host path for a file/image, the absolute URL for a link.
    public var target: String
    /// What a row shows: a file name, or a link's host.
    public var name: String
    /// The message the reference appeared in, so an attachment can be re-attached to its row.
    public var messageID: String
    public var at: Double?

    public init(id: String, kind: CachedLinkKind, target: String,
                name: String, messageID: String, at: Double?) {
        self.id = id
        self.kind = kind
        self.target = target
        self.name = name
        self.messageID = messageID
        self.at = at
    }

    /// The chip a cached transcript row should draw for this item, when the vault has no bytes.
    public var attachment: SentAttachment {
        SentAttachment(id: id, name: name, isImage: kind == .image, imageData: nil)
    }
}

/// The Files & Links section for one chat: the index built from the rows as they were cached.
public struct CachedLinkIndex: Codable, Sendable {
    public static let currentSchema = 1

    public var schema: Int
    public var chatID: String
    public var savedAt: Double
    public var items: [CachedLink]

    public init(schema: Int = CachedLinkIndex.currentSchema,
                chatID: String,
                savedAt: Double = 0,
                items: [CachedLink] = []) {
        self.schema = schema
        self.chatID = chatID
        self.savedAt = savedAt
        self.items = items
    }

    /// Build the index from transcript rows. Only user and assistant text is scanned: a tool card
    /// quotes commands and paths that were never attachments.
    public static func build(chatID: String, entries: [TranscriptEntry], at: Date = Date()) -> CachedLinkIndex {
        var items: [CachedLink] = []
        var seen = Set<String>()
        for entry in entries where entry.role == .user || entry.role == .assistant {
            for item in CacheLinkScanner.links(in: entry) where seen.insert(item.id).inserted {
                items.append(item)
            }
        }
        return CachedLinkIndex(chatID: chatID,
                               savedAt: at.timeIntervalSince1970,
                               items: items)
    }

    /// Fill in attachment chips for cached rows that have none, so an image or file reference is
    /// still a named chip when the vault has no bytes. Links are not attachments and are skipped.
    public func attachMissing(to entries: [TranscriptEntry]) -> [TranscriptEntry] {
        guard !items.isEmpty else { return entries }
        var byMessage: [String: [CachedLink]] = [:]
        for item in items where item.kind == .image || item.kind == .file {
            byMessage[item.messageID, default: []].append(item)
        }
        guard !byMessage.isEmpty else { return entries }
        return entries.map { entry in
            guard entry.attachments.isEmpty, let rows = byMessage[entry.id], !rows.isEmpty else {
                return entry
            }
            var copy = entry
            copy.attachments = rows.map(\.attachment)
            return copy
        }
    }
}

/// Finds the references the host stores inside a message.
///
/// The marker strings match `MessageRefs`' own; that type splits a stored message for display and
/// throws the marker away, which is exactly the bit the index needs (an image and a file are drawn
/// differently), so the scan lives here rather than duplicating a display concern there.
enum CacheLinkScanner {
    private static let markers: [(String, CachedLinkKind)] = [
        ("@image:", .image),
        ("@file:", .file),
    ]

    static func links(in entry: TranscriptEntry) -> [CachedLink] {
        var items: [CachedLink] = []
        var body: [String] = []
        for line in entry.text.split(separator: "\n", omittingEmptySubsequences: false) {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if let marker = markers.first(where: { trimmed.hasPrefix($0.0) }) {
                let target = String(trimmed.dropFirst(marker.0.count))
                    .trimmingCharacters(in: .whitespaces)
                guard !target.isEmpty else { continue }
                let name = (target as NSString).lastPathComponent
                items.append(CachedLink(id: "\(entry.id)|\(marker.1.rawValue)|\(target)",
                                        kind: marker.1,
                                        target: target,
                                        name: name.isEmpty ? target : name,
                                        messageID: entry.id,
                                        at: entry.at?.timeIntervalSince1970))
            } else {
                body.append(String(line))
            }
        }

        for target in urls(in: body.joined(separator: "\n")) {
            let host = URL(string: target)?.host ?? target
            items.append(CachedLink(id: "\(entry.id)|link|\(target)",
                                    kind: .link,
                                    target: target,
                                    name: host,
                                    messageID: entry.id,
                                    at: entry.at?.timeIntervalSince1970))
        }
        return items
    }

    /// Plain `http(s)` scanning rather than `NSDataDetector`: the detector is not available
    /// everywhere this module builds, and the app only needs to know a URL is there.
    static func urls(in text: String) -> [String] {
        var found: [String] = []
        var index = text.startIndex
        while index < text.endIndex {
            // Both schemes are searched for, and the earlier one wins: a message that links to
            // `https://…` before any `http://…` must not index the second link first.
            let rest = text[index...]
            let plain = rest.range(of: "http://")?.lowerBound
            let secure = rest.range(of: "https://")?.lowerBound
            let start: String.Index
            if let plain, let secure {
                start = min(plain, secure)
            } else if let plain {
                start = plain
            } else if let secure {
                start = secure
            } else {
                break
            }
            var end = start
            while end < text.endIndex {
                let character = text[end]
                if character.isWhitespace || ")]}>\"'<|*".contains(character) { break }
                end = text.index(after: end)
            }
            let candidate = String(text[start..<end])
                .trimmingCharacters(in: CharacterSet(charactersIn: ".,;:!?"))
            if !candidate.isEmpty { found.append(candidate) }
            index = end > start ? end : text.index(after: start)
        }
        return found
    }
}
