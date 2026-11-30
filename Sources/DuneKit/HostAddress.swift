import Foundation

/// What a person typed into an address field, turned into the one thing the apps can dial: an
/// origin, or the sentence that says why it is not one.
///
/// Both onboarding screens and both sign-in doors call this, so "a host:port", "http://…" and
/// "https://…" mean the same thing everywhere and a refusal reads the same on the Mac and the
/// phone. The rules are the ones `docs/APPS.md` states:
///
/// * **No scheme** is `https://` — except this machine, which is `http://` because a container
///   publishes on `127.0.0.1` and there is nothing to get a certificate for.
/// * **`http://` is loopback only.** A password over cleartext to a host on the network is a
///   password given away; the remote host has to be `https://` (a `tailscale serve` address is).
/// * **An origin, nothing else.** A path (`/setup`), a query or a fragment is refused with a
///   sentence that says so, because those belong in a browser tab and not in a host field — pasting
///   the setup page in as the host is the mistake this refuses rather than half-accepts.
/// * **No spaces.** A space in the field is nearly always a message pasted with the address, and
///   `URLComponents` would happily percent-encode it into a host that can never resolve.
///
/// What comes back is canonical: lower-case scheme and host, a port only when it is not the
/// scheme's default, no trailing slash. Two spellings of one host therefore compare equal, which is
/// what lets the remembered-host list and the per-host credential store key on it.
public enum HostAddress {

    /// Why a string is not an origin, in the words the field shows under itself.
    public enum Refusal: String, Error, Sendable, Equatable, LocalizedError {
        case empty
        case space
        case path
        case query
        case cleartext
        case unreadable

        public var errorDescription: String? { sentence }

        /// The one sentence a person reads. No status codes, no scheme lecture: what to type next.
        public var sentence: String {
            switch self {
            case .empty:
                return "Enter the address of your host, like `dune.example.ts.net` or `http://127.0.0.1:8788`."
            case .space:
                return "An address has no spaces — paste just the host, like `dune.example.ts.net`."
            case .path:
                return "Leave the path off — the host is `https://dune.example.ts.net`, not the page on it. Open `/setup` in a browser instead."
            case .query:
                return "Leave the `?…` off — this field wants the host's origin only, like `https://dune.example.ts.net`."
            case .cleartext:
                return "A host on your network has to be `https://`. Plain `http://` is only accepted for this machine."
            case .unreadable:
                return "That address cannot be read. It should look like `dune.example.ts.net` or `http://127.0.0.1:8788`."
            }
        }
    }

    /// Parse what was typed. `.success` carries the canonical origin.
    public static func origin(from raw: String) -> Result<URL, Refusal> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return .failure(.empty) }
        // Any whitespace that is not the trimmed edge is inside the address. Checked before the
        // URL parser, which would percent-encode it into a host nobody can resolve.
        guard trimmed.rangeOfCharacter(from: .whitespacesAndNewlines) == nil else {
            return .failure(.space)
        }

        var text = trimmed
        if !text.contains("://") {
            text = (looksLoopback(text) ? "http://" : "https://") + text
        }

        guard var components = URLComponents(string: text),
              let rawHost = components.host,
              !rawHost.isEmpty else {
            return .failure(.unreadable)
        }

        let scheme: String
        switch (components.scheme ?? "").lowercased() {
        case "https": scheme = "https"
        case "wss": scheme = "https"
        case "http": scheme = "http"
        case "ws": scheme = "http"
        case "": scheme = "https"
        default: return .failure(.unreadable)
        }

        // A path, a query or a fragment is not part of an origin. `/` alone is the same origin.
        let path = components.percentEncodedPath
        if !path.isEmpty, path != "/" { return .failure(.path) }
        if components.percentEncodedQuery != nil || components.query != nil { return .failure(.query) }
        if components.percentEncodedFragment != nil || components.fragment != nil { return .failure(.query) }

        let loopback = HostReach.of(host: rawHost) == .loopback
        if scheme == "http", !loopback { return .failure(.cleartext) }

        components.scheme = scheme
        components.host = rawHost.lowercased()
        if (scheme == "https" && components.port == 443) || (scheme == "http" && components.port == 80) {
            components.port = nil
        }
        components.percentEncodedPath = ""
        components.percentEncodedQuery = nil
        components.percentEncodedFragment = nil

        guard let url = components.url, let host = url.host, !host.isEmpty else {
            return .failure(.unreadable)
        }
        return .success(url)
    }

    /// The string form of the same rule — what the field shows once it is accepted, and what the
    /// per-host stores key on.
    public static func canonical(_ raw: String) -> String? {
        guard case .success(let url) = origin(from: raw) else { return nil }
        return url.absoluteString
    }

    /// Whether a scheme-less string starts with this machine. Deliberately narrow: `localhost`,
    /// `127.…` and `[::1]` are the three ways a container on this machine is addressed.
    private static func looksLoopback(_ text: String) -> Bool {
        let lowered = text.lowercased()
        return lowered.hasPrefix("localhost")
            || lowered.hasPrefix("127.")
            || lowered == "::1"
            || lowered.hasPrefix("::1:")
            || lowered.hasPrefix("::1/")
            || lowered.hasPrefix("[::1]")
    }
}

/// Which network an address is on, as the badge beside a saved host.
///
/// Derived from the URL and never stored: a host moved onto a tailnet changes badge the next time
/// it is read, and a badge can never disagree with the address it sits beside.
public enum HostReach: String, Sendable, Equatable, Codable {
    /// A `*.ts.net` name — the address `tailscale serve` publishes.
    case tailnet
    /// A LAN name or a private address.
    case lan
    /// This machine: a container publishing on `127.0.0.1`.
    case loopback

    public static func of(_ url: URL) -> HostReach {
        of(host: url.host ?? "")
    }

    public static func of(host raw: String) -> HostReach {
        let host = raw.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        if host == "localhost" || host == "::1" || host.hasPrefix("127.") { return .loopback }
        if host.hasSuffix(".ts.net") { return .tailnet }
        return .lan
    }

    /// The word on the badge.
    public var label: String {
        switch self {
        case .tailnet: return "Tailscale"
        case .lan: return "LAN"
        case .loopback: return "This machine"
        }
    }
}

/// One row of a saved-host list: what the picker and Settings → Connection draw.
///
/// A value built by each app from its own record (`PairingAddress` on the Mac, `PairedHost` on the
/// phone), so both platforms list the same four facts in the same words, and the badge rule has one
/// home rather than two.
public struct SavedHostRow: Sendable, Equatable, Identifiable {
    /// The canonical origin, e.g. `https://dune.example.ts.net`. The identity of the row, and the
    /// key the credential and the per-host caches are stored under.
    public let origin: String
    /// The first DNS label, or the host when it has none: `dune.example.ts.net` → `dune`.
    public let display: String
    /// The account the host last accepted, when it is a password sign-in.
    public let username: String?
    /// Whether a credential is stored for this host. A signed-out entry keeps its row and loses
    /// exactly this.
    public let signedIn: Bool
    /// Tailscale, LAN, or this machine — read off the origin.
    public let reach: HostReach

    public var id: String { origin }

    public init(origin: String, display: String, username: String?, signedIn: Bool) {
        self.origin = origin
        self.display = display
        self.username = username
        self.signedIn = signedIn
        if let url = URL(string: origin) {
            self.reach = HostReach.of(url)
        } else {
            self.reach = HostReach.of(host: origin)
        }
    }

    /// `dune.example.ts.net:8788` — the origin without its scheme, which is what a person recognises.
    public var address: String {
        guard let url = URL(string: origin), let host = url.host else { return origin }
        if let port = url.port, port != (url.scheme == "http" ? 80 : 443) {
            return "\(host):\(port)"
        }
        return host
    }

    /// The second line of a row: who, and whether the credential is there.
    ///
    /// A signed-out entry says so in words rather than looking like a host that will connect when
    /// tapped and then failing: `mo · signed out`. Without a username it says what to do instead.
    public var statusLine: String {
        let who = username?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !signedIn {
            return who.isEmpty ? "signed out — sign in again" : "\(who) · signed out"
        }
        return who.isEmpty ? "signed in" : who
    }

    /// The first label of a host, which is what the connection chip and this row call it.
    public static func displayName(for host: String) -> String {
        guard let first = host.split(separator: ".").first, !first.isEmpty else { return host }
        return String(first)
    }
}
