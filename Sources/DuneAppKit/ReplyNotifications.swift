import Foundation
import DuneKit

/// One "a bot wrote something you are not reading" event, already decided.
///
/// Both shells need the same answer to the same three questions — *is this bot the one on
/// screen*, *is this bot quiet*, *how many things are waiting* — and the answer must not be
/// written twice, because two apps disagreeing about when a banner is legitimate is exactly the
/// kind of drift that reads as "notifications are random". The decision lives here; the shells
/// only own the platform delivery (`UNUserNotificationCenter`, the Dock tile, the app icon badge).
public struct ReplyNotification: Equatable, Sendable {
    /// The profile name the host uses — what a tap has to select.
    public let botID: String
    /// What the banner's title says: the bot's display name, never the raw profile id when one exists.
    public let botName: String
    /// A readable, bounded reply preview (Markdown already stripped).
    public let body: String
    /// Everything waiting on this device at the moment the event was raised (bots + rooms).
    public let badge: Int
    /// The host's own timestamp for that reply, which is what makes the event identifiable.
    public let at: Date
    /// Host/account scope for routing and dedupe; nil on older call sites.
    public let hostID: String?
    /// Group-chat id when the notification is for a room rather than a direct bot chat.
    public let roomID: String?
    /// Stable iOS notification thread key (host + conversation).
    public let threadIdentifier: String
    /// App deep link that opens the exact conversation (bot or room).
    public let deepLink: String
    /// Optional authoritative event identity when the caller has one; otherwise derived from
    /// conversation + host timestamp so the previews sweep and completion path collapse to one.
    public let eventID: String?

    public init(botID: String,
                botName: String,
                body: String,
                badge: Int,
                at: Date,
                hostID: String? = nil,
                roomID: String? = nil,
                threadIdentifier: String? = nil,
                deepLink: String? = nil,
                eventID: String? = nil) {
        self.botID = botID
        self.botName = botName
        self.body = body
        self.badge = badge
        self.at = at
        self.hostID = hostID
        self.roomID = roomID
        let conversation = roomID.map { "room-\($0)" } ?? "bot-\(botID)"
        self.threadIdentifier = threadIdentifier ?? "dunebot.\(hostID ?? "host").\(conversation)"
        self.deepLink = deepLink ?? (roomID.map { "dunebot://room/\($0)" } ?? "dunebot://bot/\(botID)")
        self.eventID = eventID
    }

    /// One host message, one banner.
    ///
    /// The same reply reaches the model through more than one door — the previews sweep and the
    /// completion event — so the identity is the host's event/timestamp rather than "now"; a
    /// second report of the same logical result is dropped instead of buzzing twice.
    public var identity: String {
        if let eventID, !eventID.isEmpty { return eventID }
        let conversation = roomID.map { "room:\($0)" } ?? botID
        return "\(conversation)#\(Int(at.timeIntervalSince1970))"
    }
}

/// The one place that decides whether a reply earns a banner, and what the badge reads.
public enum ReplyNotificationPolicy {

    /// iOS and macOS both draw three digits on an icon badge; past that the Dock prints `99+`
    /// anyway, so the count is clamped rather than lying about how many are waiting.
    public static let badgeCeiling = 99

    /// A banner carries a generous readable body; iOS performs its own final layout/truncation.
    public static let bodyLimit = NotificationPreview.limit

    /// A reply deserves a banner when notifications are on, the bot is not the conversation the
    /// owner is genuinely looking at right now, and the user has not quieted that bot.
    ///
    /// `appActive` matters as much as `visibleBotID`: a selected chat while the app is
    /// backgrounded/locked is **not** being read, so its completion still notifies.
    public static func shouldDeliver(botID: String,
                                     visibleBotID: String?,
                                     enabled: Bool,
                                     muted: Set<String>,
                                     appActive: Bool = true) -> Bool {
        guard enabled, !botID.isEmpty else { return false }
        if appActive, botID == visibleBotID { return false }
        return !muted.contains(botID)
    }

    /// Group chats use the same active-and-visible rule scoped to the room id.
    public static func shouldDeliverRoom(roomID: String,
                                         visibleRoomID: String?,
                                         enabled: Bool,
                                         muted: Set<String>,
                                         appActive: Bool = true) -> Bool {
        guard enabled, !roomID.isEmpty else { return false }
        if appActive, roomID == visibleRoomID { return false }
        return !muted.contains("room:\(roomID)") && !muted.contains(roomID)
    }

    /// What the Dock tile and the app icon show: every waiting turn, bots and rooms together,
    /// because the user is looking at one number and it should be the whole truth.
    public static func badge(unread: [String: Int],
                            rooms: [String: Int] = [:],
                            ceiling: Int = badgeCeiling) -> Int {
        let bots = unread.values.reduce(0) { $0 + max(0, $1) }
        let rooms = rooms.values.reduce(0) { $0 + max(0, $1) }
        return min(max(0, bots + rooms), max(0, ceiling))
    }

    /// The banner body: a readable, Markdown-stripped, multi-line bounded reply preview.
    public static func body(_ raw: String?, fallback: String = NotificationPreview.newReplyFallback) -> String {
        NotificationPreview.replyBody(raw: raw, fallback: fallback)
    }

    /// Completion form: a real preview when text exists, an honest no-text fallback otherwise.
    public static func completionBody(_ raw: String?, failureReason: String? = nil) -> String {
        NotificationPreview.replyBody(raw: raw,
                                      failureReason: failureReason,
                                      fallback: NotificationPreview.noReplyFallback)
    }

    /// The banner's title: what the bot list calls it.
    public static func title(botName: String?, botID: String) -> String {
        if let botName, !botName.trimmingCharacters(in: .whitespaces).isEmpty { return botName }
        guard !botID.isEmpty else { return "Dunebot" }
        return botID.prefix(1).uppercased() + botID.dropFirst()
    }
}
