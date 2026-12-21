import Foundation

/// One in-app reply notice: another bot's reply arriving while this app is open and the owner is
/// reading a different chat. The system banner stays for a suspended app; this is the foreground's
/// quiet capsule under the top edge.
public struct ReplyPeekNotice: Equatable, Identifiable, Sendable {
    /// The reply's identity (bot + host timestamp), so an auto-dismiss timer cannot clear a newer one.
    public let id: String
    public let botID: String
    public let botName: String
    /// The reply's first line(s), already flattened and clipped by the notification policy.
    public let body: String
    /// How many other replies arrived behind the one shown, displayed as "+N".
    public let others: Int

    public init(id: String, botID: String, botName: String, body: String, others: Int) {
        self.id = id
        self.botID = botID
        self.botName = botName
        self.body = body
        self.others = max(0, others)
    }
}
