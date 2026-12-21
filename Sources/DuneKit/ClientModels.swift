import Foundation

/// The connection chip's vocabulary: whether the host answers, and how the last dial ended.
///
/// Kept as its own type because the chip, the banner and both shells map `AppModel.Connection`
/// onto it. There is one transport now — HTTP plus the bot event stream — so `open` means the
/// host answered and `failed` means it did not.
public enum TransportState: Sendable, Equatable {
    case idle
    case connecting
    case open
    case reconnecting(attempt: Int)
    case closed(reason: String)
    case failed(String)
}
public typealias SessionID = String
public typealias ServerRequestID = RPCID

/// One bot: a Dunebot **profile**.
///
/// One bot's editor snapshot (`profiles.describe`): the SOUL text the app edits, the description
/// the list shows, and the model pin the host stores for it.
public struct ProfileDescription: Sendable, Equatable {
    public var name: String
    public var description: String
    public var soul: String
    public var model: String?
    public var provider: String?
    /// Every skill installed for this bot, with whether it is currently offered to it.
    public var skills: [ProfileSkill]
    /// Every MCP server configured for this bot, with whether it is currently started for it.
    public var mcpServers: [ProfileMCPServer]

    public init(name: String, description: String, soul: String,
                model: String? = nil, provider: String? = nil,
                skills: [ProfileSkill] = [], mcpServers: [ProfileMCPServer] = []) {
        self.name = name
        self.description = description
        self.soul = soul
        self.model = model
        self.provider = provider
        self.skills = skills
        self.mcpServers = mcpServers
    }
}

/// One skill as `profiles.describe` reports it: installed, and on unless it is in `skills.disabled`.
public struct ProfileSkill: Sendable, Equatable, Identifiable {
    public let name: String
    public var enabled: Bool
    public var id: String { name }

    public init(name: String, enabled: Bool) {
        self.name = name
        self.enabled = enabled
    }

    /// `grill-me` reads better than `grill-me` with a stray capital; the host's names are the ids.
    public var title: String {
        name.split(separator: "-").map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
    }
}

/// One MCP server as `profiles.describe` reports it. `transport` is `stdio` or `http`.
public struct ProfileMCPServer: Sendable, Equatable, Identifiable {
    public let name: String
    public var enabled: Bool
    public let transport: String
    public var id: String { name }

    public init(name: String, enabled: Bool, transport: String) {
        self.name = name
        self.enabled = enabled
        self.transport = transport
    }
}

/// Measured against the deployed gateway: `profiles.list` answers
/// `{"profiles":[…], "bot_mode_protocol":…, "install_id":…}` with 15 entries for this host, and
/// `session.list {profile:"<name>", include_hidden:true}` returns that bot's own rows. So the bot
/// switcher is one call plus one argument — never a second connection.
///
/// `id` is the wire value (what `profile` accepts), never a prettified label, so selecting a bot
/// is a lookup rather than a string transform.
public struct Bot: Identifiable, Hashable, Sendable {
    /// The profile name exactly as the host reported it; the value `session.list` takes as `profile`.
    public let id: String
    /// The same name, spelled out for callers that think in profiles rather than bots.
    public let name: String
    /// What the switcher renders. Falls back to `name` when the host sends no label of its own.
    public let displayName: String
    /// A one-token label for compact chrome (menu bar item, navigation title).
    public let label: String
    /// One or two characters for the avatar circle ("assistant" → "C", "ops-team" → "OT").
    public let avatarInitials: String
    /// A human-readable line about the bot, stored on the host and shared by every device
    /// (`profiles.list` sends it, `profiles.configure` writes it). `nil` when the host has none.
    public let description: String?
    /// The model a **harness** bot's binding pins, when it pins one.
    ///
    /// A harness bot has no engine catalogue to ask (`model.options` is the engine's), so its model
    /// is the binding's own field — `GET /v1/bots` reads it from `harness/binding.json`. `nil` for
    /// an engine bot, whose model stays `model.options`/`session.resume`'s answer.
    public let model: String?
    /// The persona a harness bot's binding carries, when it carries one.
    ///
    /// Same rule as `model`: the binding is the authority for a harness bot, and there is no relay
    /// field to read it from. `nil` for an engine bot.
    public let persona: String?
    /// The owner's group for this bot, as the **host** keeps it (`categories.json`), or `nil` for
    /// Uncategorized.
    ///
    /// A bot's category is a field of the bot on a host that owns its groups, so this is where the
    /// list's grouping comes from there — not from an assignments map, which is the engine's shape.
    /// `nil` on an engine bot: its group comes from `bots.categories` (`BotCategoryState`).
    public let category: String?

    public init(id: String,
                name: String? = nil,
                displayName: String? = nil,
                label: String? = nil,
                avatarInitials: String? = nil,
                description: String? = nil,
                model: String? = nil,
                persona: String? = nil,
                category: String? = nil) {
        let resolvedName = Self.trimmed(name) ?? id
        let resolvedDisplay = Self.trimmed(displayName) ?? resolvedName
        self.id = id
        self.name = resolvedName
        self.displayName = resolvedDisplay
        self.label = Self.trimmed(label) ?? resolvedDisplay
        self.avatarInitials = Self.trimmed(avatarInitials) ?? Self.initials(for: resolvedDisplay)
        self.description = Self.trimmed(description)
        self.model = Self.trimmed(model)
        self.persona = Self.trimmed(persona)
        self.category = Self.trimmed(category)
    }

    /// A copy carrying a new host description, keeping every other field as the host reported it.
    public func withDescription(_ value: String?) -> Bot {
        Bot(id: id, name: name, displayName: displayName, label: label,
            avatarInitials: avatarInitials, description: value,
            model: model, persona: persona, category: category)
    }

    /// A copy carrying the group the host just wrote, so the list regroups without a re-read.
    public func withCategory(_ value: String?) -> Bot {
        Bot(id: id, name: name, displayName: displayName, label: label,
            avatarInitials: avatarInitials, description: description,
            model: model, persona: persona, category: value)
    }

    /// A copy carrying a new pin, so the roster row a pill reads matches what `PATCH` just wrote
    /// without waiting for the next roster read. `nil` clears it back to the driver's default.
    public func withModel(_ value: String?) -> Bot {
        Bot(id: id, name: name, displayName: displayName, label: label,
            avatarInitials: avatarInitials, description: description,
            model: value, persona: persona, category: category)
    }

    /// First letter of the name, or of its first two words ("assistant" → "C", "night-ops" → "NO").
    /// An avatar is never sent on the wire, so it is derived rather than decoded.
    static func initials(for text: String) -> String {
        let words = text.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
        if words.count >= 2, let first = words[0].first, let second = words[1].first {
            return String([first, second]).uppercased()
        }
        return String(text.prefix(1)).uppercased()
    }

    static func trimmed(_ value: String?) -> String? {
        guard let value else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}

public struct SessionSummary: Identifiable, Hashable, Sendable {
    public let id: SessionID
    public let title: String
    public let updatedAt: Date?
    public let preview: String?
    public let running: Bool
    /// How many rows the host holds for this session.
    ///
    /// The difference that matters: a bot's store is full of untitled, zero-message sessions (stale
    /// drafts and orphans), so "newest" is regularly an empty conversation. Picking one of those is how
    /// a bot with 545 messages opened blank.
    public let messageCount: Int

    public init(id: SessionID, title: String, updatedAt: Date? = nil, preview: String? = nil,
                running: Bool = false, messageCount: Int = 0) {
        self.id = id
        self.title = title
        self.updatedAt = updatedAt
        self.preview = preview
        self.running = running
        self.messageCount = messageCount
    }

    /// What a row should render when the host has no title yet.
    ///
    /// Measured on this host: 10 of the default bot's 17 sessions are untitled, so a sidebar that
    /// prints `title` draws a column of question marks and reads as broken. Titles arrive from the
    /// gateway only once a turn has been summarised, so the honest fallbacks are, in order: the
    /// first line of the preview, then an explicit "Untitled session".
    public var displayTitle: String {
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedTitle.isEmpty { return trimmedTitle }
        if let preview {
            let line = preview.split(separator: "\n").first.map(String.init)?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !line.isEmpty { return String(line.prefix(60)) }
        }
        return "Untitled session"
    }
}

/// One canonical row, as the host answers it, with the count the ceiling reads.
///
/// `count` is `live_message_count` when the host sends one — the display count, grouped the way a
/// transcript read groups its rows — and `message_count` only from a host too old to send it. See
/// `HostClientProtocol` for why the two are not interchangeable.
public struct BotChatRow: Hashable, Sendable {
    public let id: SessionID
    public let count: Int

    public init(id: SessionID, count: Int) {
        self.id = id
        self.count = count
    }
}

public struct SessionResume: Sendable {
    /// The runtime id every session-scoped call needs.
    public let id: SessionID
    /// The durable key — the only value a later resume accepts.
    ///
    /// The runtime id is minted per attach and dies when the host's runtime goes away, so a device that
    /// remembered *it* asked the host about a session it no longer knew and was told "not found", then
    /// opened a blank conversation. `stored_session_id` is what the host keeps.
    public let storedSessionID: SessionID?
    public let entries: [TranscriptEntry]
    /// The turn still running that history does not hold yet.
    public let inflight: InflightTurn?
    /// Approvals/clarify questions still waiting for an answer.
    public let openRequests: [ServerRequest]
    /// Offset of `entries.first` in the host's transcript, and how many rows it holds in total.
    ///
    /// A long conversation is paged: the host ships only its newest page, and `earlierCursor`
    /// (nil when the page is the whole transcript) is what `historyPage` continues from. Both were
    /// added after a 3.4 MB resume frame made a bot chat unopenable on iOS.
    public let earlierCursor: Int?
    public let historyTotal: Int

    public init(id: SessionID, entries: [TranscriptEntry], inflight: InflightTurn?, openRequests: [ServerRequest],
                earlierCursor: Int? = nil, historyTotal: Int = 0, storedSessionID: SessionID? = nil) {
        self.id = id
        self.storedSessionID = storedSessionID
        self.entries = entries
        self.inflight = inflight
        self.openRequests = openRequests
        self.earlierCursor = earlierCursor
        self.historyTotal = historyTotal
    }

    /// Whether a turn is *still running* on the host, as the resume reported it.
    ///
    /// This is the authority the UI has to adopt after a resume: a turn that finished while the
    /// socket was down leaves no `message.complete` for us to receive, so a client that keeps its
    /// own streaming flag sits on "Thinking…" forever. `inflight` nil (nothing running) and
    /// `streaming: false` (a finished-but-unflushed turn) both mean "nothing more is coming".
    public var isStreaming: Bool { inflight?.streaming == true }

    /// The partial assistant text worth keeping when `isStreaming` is false — a turn that settled
    /// unattended still wrote something, and dropping it would blank the last bubble.
    public var liveText: String { inflight?.assistantText ?? "" }
}

public struct InflightTurn: Sendable {
    public let userText: String
    public let assistantText: String
    public let streaming: Bool

    public init(userText: String, assistantText: String, streaming: Bool) {
        self.userText = userText
        self.assistantText = assistantText
        self.streaming = streaming
    }
}

/// One page of an older transcript, as the bridge serves it.
///
/// `cursor` is the offset of `entries.first` in the host's transcript, or nil when the page reached
/// the start of the conversation — the app renders a "load earlier" row until it is nil.
public struct HistoryPage: Sendable, Equatable {
    public let entries: [TranscriptEntry]
    public let cursor: Int?
    public let total: Int

    public init(entries: [TranscriptEntry], cursor: Int?, total: Int) {
        self.entries = entries
        self.cursor = cursor
        self.total = total
    }

    /// A host (or stub) with nothing older to give.
    public static let none = HistoryPage(entries: [], cursor: nil, total: 0)
}

public struct TranscriptEntry: Identifiable, Hashable, Sendable {
    /// Commentary is transient progress narration, separate from the assistant's final answer.
    /// Both native clients can keep it available without letting a long turn bury the reply.
    public enum Presentation: String, Hashable, Sendable {
        case message
        case commentary
    }

    public enum Role: String, Sendable {
        case user, assistant, tool, system
        /// The model's reasoning for the turn. Never sent by the host as a row — the client
        /// synthesises it when a turn ends, so the reasoning stops vanishing with the answer.
        case reasoning
    }

    /// What a `role: "tool"` row carries besides its text.
    ///
    /// The host's projection for a tool row is `{role, name, context, args?, labels?, tool_call_id,
    /// content?}` — there is no `text` at all, and `content` (the result) is only included for the
    /// editing tools. A decoder that reads `text`/`content` alone therefore renders every one of
    /// these as a nameless "Tool" card with nothing behind it, which is exactly what it did.
    public struct ToolDetail: Hashable, Sendable {
        /// The wire `name`: `terminal`, `read_file`, `patch`.
        public let name: String
        /// The host's ~80-character preview of the arguments, for the card's one-line summary.
        public let context: String?
        /// The arguments in full (pretty JSON) — the call itself, so it is always worth showing.
        public let args: String?
        /// The tool's own result, when this projection included one (edit tools only).
        public let content: String?
        /// Display labels the host pre-composed for the call, in its own order.
        public let labels: [String]

        public init(name: String,
                    context: String? = nil,
                    args: String? = nil,
                    content: String? = nil,
                    labels: [String] = []) {
            self.name = name
            self.context = context
            self.args = args
            self.content = content
            self.labels = labels
        }

        /// What a tapped card should open: the result when the host sent one, else the call itself.
        public var detail: String? {
            if let content, !content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return content
            }
            return args
        }
    }

    /// One bot speaking to another, as the host stores it.
    ///
    /// A bot message is a transcript row with participants: the words arrived in the receiver's chat
    /// as a `user` row and left the sender's as an `assistant` row, and the *same* exchange is drawn
    /// in both. `from`/`to` are profile ids (a sender with no profile carries its own name), so each
    /// side can draw the other bot's face from the roster.
    public struct BotMessage: Hashable, Sendable {
        public let from: String
        public let to: String
        /// `in` on the receiver's transcript, `out` on the sender's — which end of the exchange this
        /// chat holds, never inferred from the names.
        public let direction: String
        /// The bare words, with the host's label already taken off.
        public let text: String
        /// The answer, on the sender's row only, when the exchange had one.
        public let reply: String?

        public init(from: String, to: String, direction: String, text: String, reply: String?) {
            self.from = from
            self.to = to
            self.direction = direction
            self.text = text
            self.reply = reply
        }

        public var isOutgoing: Bool { direction == "out" }

        /// The bot this row is *about*: the other end of the exchange. On the receiver's chat that is
        /// the sender; on the sender's it is the receiver.
        public var peer: String { isOutgoing ? to : from }

        /// `Aria → Cody`, in the roster's own spelling of a name.
        public var route: String { "\(BotMessage.displayName(from)) → \(BotMessage.displayName(to))" }

        /// A profile id as a name: `cody` → `Cody`. A sender that had no profile arrives with its
        /// name already title-cased by the host, so this is a no-op for it.
        public static func displayName(_ id: String) -> String {
            guard let first = id.first else { return id }
            return first.uppercased() + id.dropFirst()
        }

        /// The label the row's header machinery already knows how to draw — the shared
        /// `BotMessageLabel` keeps both shells' headers identical to the ones a parsed label produced.
        public var label: BotMessageLabel {
            BotMessageLabel(senderLabel: BotMessage.displayName(from),
                            senderProfile: from,
                            targetLabel: BotMessage.displayName(to),
                            body: text,
                            isOutgoing: isOutgoing,
                            reply: reply,
                            peerProfile: peer)
        }
    }

    public let id: String
    public let rowID: Int64?
    public let role: Role
    public let presentation: Presentation
    public let text: String
    public let at: Date?
    /// Present on `role: "tool"` rows that came from the host's projection.
    public let tool: ToolDetail?
    /// Present when this row is one bot addressing another (`kind: "bot-message"`). The row's `text`
    /// is then the bare words; the header, the face and the direction come from here.
    public let botMessage: BotMessage?
    /// 1-based position in the host queue while this message waits behind a running turn.
    public let queued: Int?
    /// The message as the user wrote it: the host's `@image:` reference lines are bookkeeping, not
    /// part of the sentence, and a bubble that prints them shows an absolute path where the picture
    /// (or its name) belongs.
    public var displayText: String {
        role == .user ? MessageRefs.display(text) : text
    }

    /// This row's stable message id, for anything the host keeps per message — a reaction, a card
    /// snapshot. A host row has one; a message still streaming has only its own id, and the two
    /// namespaces are kept apart so a live id can never collide with a durable one.
    ///
    /// The rule itself is ``ReactionKey/message(rowID:entryID:)``'s and nowhere else: a second
    /// spelling here is what let a row keyed `row:41` on one device be `row:41` but `live:…` on the
    /// other, so the badge was stored under a name nothing looked up.
    public var messageID: String {
        ReactionKey.message(rowID: rowID, entryID: id)
    }

    /// What travelled with a user message. The host returns no attachment metadata for the
    /// transcript, so this is the client's own memory of the send (see `SentAttachmentVault`).
    public var attachments: [SentAttachment]

    /// Number of progress updates grouped into this commentary entry.
    public var commentaryUpdateCount: Int {
        text.components(separatedBy: "\n\n").filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.count
    }

    public init(id: String,
                rowID: Int64? = nil,
                role: Role,
                presentation: Presentation = .message,
                text: String,
                at: Date? = nil,
                tool: ToolDetail? = nil,
                attachments: [SentAttachment] = [],
                botMessage: BotMessage? = nil,
                queued: Int? = nil) {
        self.id = id
        self.rowID = rowID
        self.role = role
        self.presentation = presentation
        self.text = text
        self.at = at
        self.tool = tool
        self.attachments = attachments
        self.botMessage = botMessage
        self.queued = queued
    }
}

public struct ModelOption: Identifiable, Hashable, Sendable {
    public let id: String
    public let provider: String
    public let label: String

    public init(id: String, provider: String, label: String) {
        self.id = id
        self.provider = provider
        self.label = label
    }
}

/// What the host answered after receiving bytes.
///
/// Images are queued for the next turn and need nothing further; a file yields an `@file:`
/// reference that has to travel in the prompt, so the caller must not drop it.
public struct AttachmentReceipt: Equatable, Sendable {
    public let refText: String?
    /// Where the host put the file. For an image this is the only identity the later transcript
    /// will quote — `@image:<path>` — so it is what the bytes are cached under.
    public let path: String?

    public init(refText: String?, path: String? = nil) {
        self.refText = refText
        self.path = path
    }
}

/// The outcome of asking the host to change a bot's default model.
///
/// `profiles.configure` answers `{ok, applied, confirm_required?, confirm_message?}`: a model the
/// host considers expensive is refused the first time and only lands when the same call is repeated
/// with `confirm_expensive_model: true`. A transport-level success is not an applied change, so the
/// client returns this instead of a bare `Void`.
public enum ProfileModelChange: Equatable, Sendable {
    case applied(model: String, provider: String)
    /// The host wants explicit consent before it will honour this model.
    case confirmationRequired(message: String)
}

/// What `model.options` actually answers: everything the host can run, plus the one it *is*
/// running.
///
/// Measured body: `{"providers":[{"slug":"anthropic","models":["claude-fable",…]}, …],
/// "model":"deepseek-v4.1-flash", "provider":"opencode-go"}`. The top-level pair is the answer to
/// "what am I talking to"; `providers[].models[]` is a menu, in host order, and its first entry is
/// not the current model.
/// What one scope has spent, as `GET /v1/bots/{bot}/usage` states it.
///
/// `costUSD` is `nil` when no turn in the scope was priced — "the driver said nothing about money"
/// is a different fact from "it cost nothing", and the counter draws them differently (a number, or
/// nothing at all).
public struct UsageTotals: Equatable, Sendable {
    public let turns: Int
    public let inputTokens: Int
    public let outputTokens: Int
    public let totalTokens: Int
    public let costUSD: Double?

    public init(turns: Int, inputTokens: Int, outputTokens: Int, totalTokens: Int, costUSD: Double?) {
        self.turns = turns
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.totalTokens = totalTokens
        self.costUSD = costUSD
    }
}

/// One turn's own numbers, from the `last` row of the usage answer.
public struct TurnUsageRecord: Equatable, Sendable {
    public let turnID: String
    public let inputTokens: Int
    public let outputTokens: Int
    public let totalTokens: Int
    public let costUSD: Double?

    public init(turnID: String, inputTokens: Int, outputTokens: Int, totalTokens: Int, costUSD: Double?) {
        self.turnID = turnID
        self.inputTokens = inputTokens
        self.outputTokens = outputTokens
        self.totalTokens = totalTokens
        self.costUSD = costUSD
    }
}

/// `GET /v1/bots/{bot}/usage` — the conversation's totals, the bot's, and the newest turn.
///
/// This is the durable half of the counter: the `usage` block on a turn's final frame moves the
/// number while the turn is on screen, and this route is what a launch (or a second device) reads
/// before any frame arrives.
public struct BotUsage: Equatable, Sendable {
    public let bot: String
    /// The conversation the `conversation` totals describe, when the bot has one.
    public let conversationID: String?
    public let conversation: UsageTotals
    public let total: UsageTotals
    public let last: TurnUsageRecord?
    /// How full the conversation's context is — the composer's gauge, `used` of `window`.
    ///
    /// A separate thing from the totals above and deliberately shaped as a pair: `conversation`
    /// answers "what has this chat cost", this answers "how much of the window does it occupy". A
    /// host that does not compute it answers `nil`, and the row then shows no denominator rather
    /// than a made-up one.
    public let context: ContextOccupancy?

    public init(bot: String, conversationID: String?, conversation: UsageTotals,
                total: UsageTotals, last: TurnUsageRecord?, context: ContextOccupancy? = nil) {
        self.bot = bot
        self.conversationID = conversationID
        self.conversation = conversation
        self.total = total
        self.last = last
        self.context = context
    }
}

/// `used` of `window`: how many tokens the conversation occupies, and how many the model can hold.
///
/// `window` is `nil` when the driver states no context window for the model — the host says so with a
/// JSON `null` rather than a zero, and a zero would divide badly.
public struct ContextOccupancy: Equatable, Sendable {
    public let used: Int
    public let window: Int?

    public init(used: Int, window: Int?) {
        self.used = used
        self.window = window
    }

    static func decode(_ value: Any?) -> ContextOccupancy? {
        guard let entry = value as? [String: Any] else { return nil }
        let used = entry["used"] as? Int
        let window = entry["window"] as? Int
        guard used != nil || window != nil else { return nil }
        return ContextOccupancy(used: max(0, used ?? 0), window: (window ?? 0) > 0 ? window : nil)
    }
}

public struct ModelCatalog: Equatable, Sendable {
    /// The model the next turn will use. `nil` when the bot has no pin of its own — a fresh host,
    /// where the driver's default is what actually answers.
    public let current: ModelOption?
    public let options: [ModelOption]
    /// The id the driver would run with no pin of its own (`default` on the wire).
    ///
    /// This is the field that used to be dropped, and dropping it is why a fresh host drew no model
    /// at all: `current` is null on every bot that has never had its model set, while `default`
    /// names the model that will answer the next message.
    public let defaultID: String?
    /// The driver's own name (`opencode`), for the last step of the chain below.
    public let driver: String?
    /// The host's own sentence for a catalogue it cannot vouch for — set only when
    /// `authoritative` is false (the built-in stub), and quoted verbatim by both sheets.
    public let note: String?
    /// Whether the list is the driver's own answer. False means the host is guessing, which is why
    /// it also refuses nothing: a pick outside a stub list is accepted (`model_catalogue::check_model`).
    public let authoritative: Bool
    /// The context window of the model that will answer (the pin, else the driver's default), in
    /// tokens, from the driver's own registry — `null`/`nil` when the driver states none.
    ///
    /// This is the composer's denominator. It is a fact about the *model*, so it is known before any
    /// turn has run, which is what lets a fresh chat read `0/1M` instead of an empty row.
    public let contextWindow: Int?

    public init(current: ModelOption?,
                options: [ModelOption],
                defaultID: String? = nil,
                driver: String? = nil,
                note: String? = nil,
                authoritative: Bool = true,
                contextWindow: Int? = nil) {
        self.current = current
        self.options = options
        self.defaultID = defaultID
        self.driver = driver
        self.note = note
        self.authoritative = authoritative
        self.contextWindow = contextWindow
    }

    /// What the composer's pill and the header chip name, in the order the host can be believed:
    ///
    /// 1. `current` — the bot's own pin, when the catalogue reports one;
    /// 2. `default` — what the driver runs for a bot with no pin of its own, resolved against
    ///    `options` so the provider and label are the host's, not one this end split by hand;
    /// 3. `driver` — the last thing still true when nothing is named.
    ///
    /// `nil` only when the host answered with none of the three, which is the one state that has
    /// nothing to say. A fresh host pins nothing and reports `current: null` beside a `default`,
    /// and that case is exactly the one the pill used to vanish in.
    public var settled: ModelOption? {
        if let current { return current }
        if let id = defaultID?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty {
            if let entry = options.first(where: { $0.id == id }) { return entry }
            let (provider, label) = ModelCatalog.split(id)
            return ModelOption(id: id, provider: provider, label: label)
        }
        if let driver = driver?.trimmingCharacters(in: .whitespacesAndNewlines), !driver.isEmpty {
            return ModelOption(id: driver, provider: "", label: driver)
        }
        return nil
    }

    /// The caveat the picker prints above its list, or nil for a catalogue the host stands behind.
    /// A non-authoritative list is still a list: the sheet shows these words *and* every option, so
    /// a pick is possible in the state that most needs one.
    public var caveat: String? {
        guard !authoritative else { return nil }
        let sentence = note?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return sentence.isEmpty
            ? "The host has not confirmed which models this driver can run. The list below is its fallback."
            : sentence
    }

    /// The wire shape, decoded once so `/v1/models?bot=` and `/v1/providers/{driver}/models` cannot
    /// disagree about it. Deliberately forgiving: `options` without `current` is a bot on the
    /// driver's default, and an entry with a missing `label` falls back to its id — the sheet can
    /// draw all three, and refusing the whole catalogue over one short field would hide the rest.
    public static func decode(_ object: [String: Any]) -> ModelCatalog {
        let options: [ModelOption] = (object["options"] as? [[String: Any]] ?? []).compactMap { entry in
            guard let id = entry["id"] as? String, !id.isEmpty else { return nil }
            return ModelOption(id: id,
                               provider: entry["provider"] as? String ?? "",
                               label: entry["label"] as? String ?? id)
        }
        let current: ModelOption? = (object["current"] as? [String: Any]).flatMap { entry in
            guard let id = entry["id"] as? String, !id.isEmpty else { return nil }
            return ModelOption(id: id,
                               provider: entry["provider"] as? String ?? "",
                               label: entry["label"] as? String ?? id)
        }
        return ModelCatalog(current: current,
                            options: options,
                            defaultID: object["default"] as? String,
                            driver: object["driver"] as? String,
                            note: object["note"] as? String,
                            // A host that predates the field answered a real list, so silence is
                            // read as "the driver's own answer" rather than as a caveat.
                            authoritative: object["authoritative"] as? Bool ?? true,
                            // The denominator the composer divides by; `nil` when the driver has
                            // never stated a window for this model.
                            contextWindow: (object["context_window"] as? Int).flatMap { $0 > 0 ? $0 : nil })
    }

    /// `provider/model` → (`provider`, `model`), the host's own rule (`model_catalogue::split_model`):
    /// a bare name has no provider, and a name with more than one slash keeps everything after the
    /// first as the model.
    public static func split(_ value: String) -> (String, String) {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let slash = trimmed.firstIndex(of: "/") else { return ("", trimmed) }
        return (String(trimmed[..<slash]), String(trimmed[trimmed.index(after: slash)...]))
    }
}

/// A request the *gateway* sends the client and blocks on.
public struct ServerRequest: Identifiable, Sendable {
    public let id: ServerRequestID
    public let method: String
    public let params: JSONValue

    public init(id: ServerRequestID, method: String, params: JSONValue) {
        self.id = id
        self.method = method
        self.params = params
    }
}

/// Everything the UI reacts to. Note the wrapped `event` envelope: on the wire these
/// arrive as `method:"event"` with `params.type` + `params.payload` (see
/// `fixtures/NOTES.md`), never as `method:"message.delta"`.
public enum ClientEvent: Sendable {
    case ready(replayEpoch: String?)
    case state(TransportState)
    case messageDelta(session: SessionID, text: String)
    /// Commentary the model wrote *beside* a tool call, sealed by the host as its own segment
    /// (`message.interim`). It is the "on it — checking the release" line between a sent message
    /// and the answer; a client that does not model it shows tool cards and silence instead.
    case interimMessage(session: SessionID, text: String, alreadyStreamed: Bool, key: String)
    case messageComplete(session: SessionID, text: String)
    /// The model's reasoning, a stream of its own: `thinking.delta` arrives *without*
    /// `message.delta` text and with an empty `text` heartbeat. Mixing it into the reply would
    /// show the model thinking out loud in the answer bubble.
    case thinkingDelta(session: SessionID, text: String)
    case toolStart(session: SessionID, name: String, callID: String, input: String)
    case toolProgress(session: SessionID, callID: String, text: String)
    case toolComplete(session: SessionID, name: String?, callID: String, output: String?, ok: Bool, durationMS: Int?)
    /// `message.complete`'s `usage`: how full the context is. `percent` is the host's own rounded
    /// figure when it sent one.
    case contextUsage(session: SessionID, used: Int, max: Int, percent: Double?)
    /// What the turn that just ended cost, from the `usage` block on the daemon's `message.done`.
    ///
    /// Its own case rather than part of `.messageComplete` because the two facts arrive on the same
    /// frame but are drawn in different places: the answer is the transcript's, the numbers are the
    /// composer's counter. `sessionTotal` is the conversation's running total *including* this turn,
    /// so a reader adds nothing to it.
    case turnUsage(session: SessionID, input: Int, output: Int, total: Int, sessionTotal: Int)
    /// One bot speaking to another: the row the host stored, pushed under `bot.message`.
    ///
    /// Not a turn — there is no start, no delta and no completion, because nothing is generated.
    /// `entry.id` is `harness-<row id>`, the same id the transcript route gives that row, so a row
    /// that arrives here and again in a later re-read replaces itself instead of doubling.
    case botMessage(session: SessionID, entry: TranscriptEntry)
    case request(ServerRequest)
    case requestCancelled(id: ServerRequestID, reason: String?)
    case sessionUpdated(SessionID)
    /// A reaction another device set or cleared (`reaction.updated`), or the echo of this device's
    /// own write. The host owns reactions now, so this is how the other app hears about one
    /// without polling: `emoji` is `nil` when it was removed.
    ///
    /// `message` is the message half of ``ReactionKey`` (`row:41`, `live:r3`), which is what the
    /// host keys its store by; the receiver adds its own host/bot/session to look it up.
    case reactionUpdated(bot: String, session: SessionID, message: String, emoji: String?, by: String)
    /// A host-reported failure. `session` is the conversation the frame named — normalised to the
    /// stored id, and `""` when the frame named none — because one socket serves every bot the app
    /// opens: the app starts background sessions for other bots, and an error from one of those is
    /// not news about the pane the reader is looking at.
    case error(session: SessionID, code: Int?, message: String)
    /// Any event we do not model yet. Kept so a Dunebot upgrade never breaks the client.
    case unknown(type: String, payload: JSONValue)
}
