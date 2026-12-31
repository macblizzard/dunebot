import Foundation

/// The compact unread number inside the phone's back capsule.
///
/// `unreadElsewhere` sums unread messages across the other bot chats and group rooms, so the
/// accessibility label says "messages", never "conversations". The visible number is capped at
/// 99+; the exact count stays available to VoiceOver.
public enum UnreadBackBadge {
    public static let visibleCap = 99

    /// The visible digits, or nil when there is nothing unread (the plain chevron remains).
    public static func visible(_ count: Int) -> String? {
        guard count > 0 else { return nil }
        return count > visibleCap ? "\(visibleCap)+" : String(count)
    }

    /// One spoken label for the whole back control; never splits the number into another element.
    public static func accessibilityLabel(_ count: Int, backLabel: String = "Back to bots") -> String {
        guard count > 0 else { return backLabel }
        let noun = count == 1 ? "message" : "messages"
        return "\(backLabel), \(count) unread \(noun)"
    }
}
