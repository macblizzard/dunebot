import Foundation
import DuneKit

/// The one filter behind every search field on the home screen, on both apps.
///
/// There were three before this, and each answered a different question:
///
/// * the Mac's bot panel matched **name and id** (`SidebarSearch.matches`);
/// * the phone's list matched **name and id** again, with its own copy of the same two lines
///   (`BotListScreen.filtered`);
/// * neither matched a **last message**, so a bot whose row said `the vault key is rotated` answered
///   nothing for `vault` — even though that line is drawn on the row being searched;
/// * and `localizedCaseInsensitiveContains` is **diacritic-sensitive**, so `cafe` did not find
///   `café`, and the same query on a phone set to another language could answer differently.
///
/// So this is the single rule, in the shared module, and both shells call it. It folds through
/// `ConversationSearch.folded` — the matcher the in-chat find bar already uses, pinned to
/// `en_US_POSIX` — which is what makes "case- and accent-insensitive" one implementation rather than
/// a claim made twice.
///
/// ## What each kind matches
///
/// | Surface | Matched fields |
/// |---|---|
/// | a bot row | display name, id, the last message's line |
/// | a group chat (`RoomSummary`) | its name, who spoke last, the last line |
/// | a conversation (`SessionSummary`) | its title, its preview line |
///
/// ## Why an empty query is not a filter
///
/// `matches` answers **false** for a query that is empty or whitespace, and every list is expected
/// to keep its unfiltered array in that case. A filter that answered "everything" for an empty field
/// is one keystroke of deletion away from an empty screen that says "nothing matches", which is the
/// state this whole file exists to make impossible to reach.
public enum AppSearch {

    /// The one prompt both apps put in the field.
    public static let placeholder = "Search bots and messages"

    /// The shortest query the host's transcript search will answer (its own `MIN_QUERY`). The list
    /// filters locally at one character; only the *remote* half waits for two.
    public static let minimumRemoteQuery = 2

    /// The query without its edges. What the empty state quotes.
    public static func trimmed(_ query: String) -> String {
        query.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Whether the field is doing anything. Whitespace is not a search.
    public static func isActive(_ query: String) -> Bool {
        !ConversationSearch.folded(query).isEmpty
    }

    /// The folded form everything is compared in: case-, diacritic- and width-insensitive, runs of
    /// whitespace collapsed. Delegated so a bot called `Café` and an in-chat row saying `café` are
    /// found by the same keystrokes.
    public static func folded(_ text: String) -> String {
        ConversationSearch.folded(text)
    }

    /// Does any of `haystacks` contain the query? Nil and empty entries are simply not candidates.
    ///
    /// One substring test per field, in the folded space, so `amélie` answers `amelie` and `AMELIE`
    /// both.
    public static func matches(query: String, any haystacks: [String?]) -> Bool {
        let needle = folded(query)
        guard !needle.isEmpty else { return false }
        for case let text? in haystacks where !text.isEmpty {
            if folded(text).contains(needle) { return true }
        }
        return false
    }

    /// A bot: its name, its id, and the last line of its conversation.
    public static func matches(bot: Bot, lastMessage: String?, query: String) -> Bool {
        matches(query: query, any: [bot.displayName, bot.name, bot.id, lastMessage])
    }

    /// A group chat: its name, who spoke last, and the last line.
    public static func matches(room: RoomSummary, query: String) -> Bool {
        matches(query: query, any: [room.name, room.lastSpeaker, room.lastText])
    }

    /// A conversation in the picker: its title and the line under it.
    public static func matches(session: SessionSummary, query: String) -> Bool {
        matches(query: query, any: [session.title, session.preview])
    }

    // MARK: - Filtering a whole list

    /// The bots the query matches, in the order given. An inactive query returns `bots` unchanged,
    /// because "no filter" and "nothing matches" are different answers.
    public static func bots(_ bots: [Bot],
                            query: String,
                            lastMessage: (Bot) -> String?) -> [Bot] {
        guard isActive(query) else { return bots }
        return bots.filter { matches(bot: $0, lastMessage: lastMessage($0), query: query) }
    }

    public static func rooms(_ rooms: [RoomSummary], query: String) -> [RoomSummary] {
        guard isActive(query) else { return rooms }
        return rooms.filter { matches(room: $0, query: query) }
    }

    public static func sessions(_ sessions: [SessionSummary], query: String) -> [SessionSummary] {
        guard isActive(query) else { return sessions }
        return sessions.filter { matches(session: $0, query: query) }
    }

    // MARK: - Saying it

    /// The empty state, in one place: it names the query that found nothing, in the publisher's
    /// typographic quotes, so the answer is about *that* phrase rather than search in general.
    ///
    /// `nil` for an inactive query — there is no empty state when nobody has asked anything.
    public static func emptyState(query: String) -> String? {
        let needle = trimmed(query)
        guard !needle.isEmpty else { return nil }
        return "Nothing matches “\(needle)”"
    }

    /// The second line under the empty state: what the filter actually looked at, so "nothing
    /// matches" is a statement about a scope rather than a shrug.
    public static func emptyStateDetail(query: String) -> String? {
        guard emptyState(query: query) != nil else { return nil }
        return "Searches bot names, ids, last messages and group chats as you type."
    }
}
