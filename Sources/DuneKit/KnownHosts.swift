import Foundation

/// The hosts this installation has signed in to, most recent first.
///
/// This is a **convenience list, not a credential store**: it holds an origin and a display name so
/// the sign-in screen can offer a host instead of asking a person to retype a tailnet name. It
/// deliberately has no field a token, a session or a password could be written into — the record
/// that holds the credential is the pairing record (`PairingAddress` / `PairedHost`), and this type
/// never sees it.
///
/// Deduplicated by origin, bounded, and ordered by last use, so signing in to the same host twice
/// moves it to the top instead of adding a second row.
public struct KnownHosts: Sendable, Equatable, Codable {

    public struct Host: Sendable, Equatable, Codable, Identifiable {
        /// The canonical origin: `https://dune.example.ts.net`, no path.
        public let origin: String
        /// What the row shows: the host name without a scheme.
        public let display: String
        /// When this host was last used, for ordering.
        public let lastUsed: Date

        public var id: String { origin }

        public init(origin: String, display: String, lastUsed: Date) {
            self.origin = origin
            self.display = display
            self.lastUsed = lastUsed
        }
    }

    /// Eight is the whole list: more than a screen of rows, fewer than a scroll.
    public static let limit = 8

    public private(set) var hosts: [Host]

    public init(hosts: [Host] = []) {
        self.hosts = Array(hosts.prefix(KnownHosts.limit))
    }

    /// Remember a host by origin. Re-signing in to a known host moves it to the top.
    public mutating func remember(origin url: URL, at date: Date = Date()) {
        let canonical = KnownHosts.originString(url)
        guard !canonical.isEmpty else { return }
        var next = hosts.filter { $0.origin != canonical }
        next.insert(Host(origin: canonical,
                         display: url.host ?? canonical,
                         lastUsed: date),
                    at: 0)
        hosts = Array(next.prefix(KnownHosts.limit))
    }

    /// Forget one, for a host that has gone away.
    public mutating func forget(origin url: URL) {
        let canonical = KnownHosts.originString(url)
        hosts.removeAll { $0.origin == canonical }
    }

    /// `https://Host:443/app?x=1` → `https://host`. The scheme is kept because a loopback host may
    /// legitimately be `http://`, and the list must not helpfully upgrade it into a dead address.
    public static func originString(_ url: URL) -> String {
        var components = URLComponents()
        components.scheme = url.scheme?.lowercased() ?? "https"
        components.host = url.host?.lowercased()
        components.port = url.port
        return components.string ?? ""
    }
}
