import DuneKit
import Foundation

// MARK: - Paired host

/// One host this phone is paired with, plus the device row the host knows it by.
///
/// `baseURL` is what every bridge call hangs off (`/v1/token`, `/v1/devices`). The
/// refresh token is *not* here: it lives in the Keychain and is handed to
/// `BridgeService` explicitly, so a `PairedHost` can be logged or shown without leaking
/// a credential.
struct PairedHost: Codable, Equatable, Identifiable {
    /// How this phone got in: a code (`device`) or a username and password (`account`).
    ///
    /// A record written before accounts existed decodes with no `kind`, i.e. `.device`, which is what
    /// it was. The two differ in one field — which Keychain item holds the credential — and in
    /// nothing the roster, a conversation or the settings can see.
    enum Kind: String, Codable {
        case device
        case account
    }

    /// The account behind a password sign-in, minus the token: the token is in the Keychain, on its
    /// own key, so this struct can be shown and logged without a credential.
    struct Account: Codable, Equatable {
        var username: String?
        var sessionID: String
        var expiresAt: Date
        var protocolVersion: Int
    }

    var deviceID: String
    var deviceName: String
    /// Display host, e.g. `dune.example.ts.net` — never includes a scheme.
    var host: String
    var baseURL: URL
    var platform: String
    var pairedAt: Date
    var protocolVersion: Int
    /// Optional on the wire on purpose: Swift's synthesised `Decoder` does **not** apply a property's
    /// default when the key is missing, so a non-optional `kind` would make every record written
    /// before accounts existed fail to decode — i.e. every paired phone would look unpaired after an
    /// upgrade. `nil` is `.device`.
    var kind: Kind? = nil
    var account: Account? = nil

    /// Which way this phone got in.
    var credentialKind: Kind { kind ?? (account == nil ? .device : .account) }

    var id: String { deviceID }

    /// The host's web app — the same origin as every bridge call, at `/app/bots`.
    ///
    /// The page that creates a bot on a host with no engine. Derived, never guessed: the relay and
    /// the web app are one process on one origin (`duned/src/web/mod.rs`), and the anchor is only
    /// drawn when this can be built.
    var webAppURL: URL? { baseURL.appendingPathComponent("app/bots") }

    /// `https://host` in, `wss://host/v1/ws` out. Anything that parsed as http(s) maps to
    /// its socket twin; a bare host gets https unless it is a loopback address, which is
    /// the only case the bridge itself allows in the clear.
    static func baseURL(fromHost raw: String) -> URL? {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }
        if !text.contains("://") {
            let loopback = text.hasPrefix("localhost")
                || text.hasPrefix("127.0.0.1")
                || text.hasPrefix("[::1]")
            text = (loopback ? "http://" : "https://") + text
        }
        guard var components = URLComponents(string: text),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = components.host,
              !host.isEmpty else { return nil }
        if scheme == "http" {
            // Cleartext is only ever the loopback bridge. Accepting it for a remote host would let a
            // pasted `dunebot://pair` payload decide to send the pairing code somewhere plaintext.
            let loopback = host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "[::1]"
            guard loopback else { return nil }
        }
        components.scheme = scheme
        components.path = ""
        components.query = nil
        components.fragment = nil
        return components.url
    }

    static func displayHost(from raw: String) -> String {
        baseURL(fromHost: raw)?.host ?? raw.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

// MARK: - Devices

/// A row from `GET /v1/devices`. Revocation is one-way on the bridge, so this is the
/// only mutable field the UI ever flips.
struct PairedDevice: Identifiable, Equatable {
    let deviceID: String
    let name: String
    let platform: String
    let createdAt: Date?
    let lastSeenAt: Date?
    var revoked: Bool

    var id: String { deviceID }

    var platformLabel: String {
        switch platform.lowercased() {
        case "ios": return "iPhone / iPad"
        case "macos": return "Mac"
        case "": return "Unknown device"
        default: return platform
        }
    }
}

// MARK: - Pairing payload

/// What a pairing QR or a pasted code contains.
///
/// The host mints an 8-digit, 120-second, single-use code; the QR the desktop shows is
/// that code plus the host it belongs to. Several shapes are accepted because the host
/// side has not frozen one yet — a deep link (`dunebot://pair?host=…&code=…`), an https
/// URL with the code in the query, a JSON object, or the bare digits.
struct PairingPayload: Equatable {
    var host: String?
    var code: String

    static func parse(_ raw: String) -> PairingPayload? {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return nil }

        if text.hasPrefix("{"), let payload = parseJSON(text) {
            return payload
        }

        if let components = URLComponents(string: text),
           components.scheme != nil,
           let code = code(in: components.queryItems) {
            let host = host(in: components.queryItems) ?? components.host
            return PairingPayload(host: host, code: code)
        }

        if let digits = normalizeCode(text) {
            return PairingPayload(host: nil, code: digits)
        }
        return nil
    }

    /// Codes are digits only once a human has typed them; spaces and dashes are noise.
    static func normalizeCode(_ raw: String) -> String? {
        let digits = raw.filter(\.isNumber)
        return digits.count >= 4 && digits.count <= 12 ? digits : nil
    }

    private static func parseJSON(_ text: String) -> PairingPayload? {
        guard let data = text.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        let rawCode = (object["code"] as? String)
            ?? (object["pairing_code"] as? String)
            ?? (object["pairingCode"] as? String)
            ?? ""
        guard let code = normalizeCode(rawCode) else { return nil }
        let host = (object["host"] as? String)
            ?? (object["url"] as? String)
            ?? (object["base_url"] as? String)
        return PairingPayload(host: host.flatMap { $0.isEmpty ? nil : $0 }, code: code)
    }

    private static func code(in items: [URLQueryItem]?) -> String? {
        guard let items else { return nil }
        for name in ["code", "pairing_code", "pairingCode"] {
            if let value = items.first(where: { $0.name == name })?.value,
               let normalized = normalizeCode(value) {
                return normalized
            }
        }
        return nil
    }

    private static func host(in items: [URLQueryItem]?) -> String? {
        guard let items else { return nil }
        for name in ["host", "url", "base_url"] {
            if let value = items.first(where: { $0.name == name })?.value, !value.isEmpty {
                return value
            }
        }
        return nil
    }
}

// MARK: - Persistence

/// The paired host, as the app remembers it between launches.
///
/// Public fields in `UserDefaults` (host, device id, name); the refresh token in the
/// Keychain, through `SecretStore`. `@Published` so Settings, the connection banner and
/// the transport factory all see a pairing change without a relaunch.
@MainActor
final class HostStore: ObservableObject {
    @Published private(set) var host: PairedHost?

    private let defaults: UserDefaults
    private let secrets: SecretStore
    private let hostKey = "dunebot.pairedHost"
    private let tokenKey = "dunebot.refreshToken"
    private let accountTokenKey = "dunebot.accountSession"
    private let knownHostsKey = "dunebot.knownHosts"

    init(defaults: UserDefaults = .standard, secrets: SecretStore = KeychainSecretStore()) {
        self.defaults = defaults
        self.secrets = secrets
        if let data = defaults.data(forKey: hostKey),
           let decoded = try? JSONDecoder().decode(PairedHost.self, from: data) {
            host = decoded
        }
    }

    var refreshToken: String? {
        guard let data = secrets.data(for: tokenKey) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    /// The account session's bearer, under its own Keychain key so a pairing and a sign-in cannot
    /// overwrite one another.
    var accountToken: String? {
        guard let data = secrets.data(for: accountTokenKey) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    var isPaired: Bool { host != nil }

    /// The hosts this phone has signed in to, most recent first — **names only**.
    ///
    /// `KnownHosts` has no field a token could be written into, so `UserDefaults` is the right home
    /// for it: the credential is the Keychain item above, and the list a sign-in form offers must not
    /// be able to hold one. Written after every successful pairing or sign-in.
    var knownHosts: KnownHosts {
        guard let data = defaults.data(forKey: knownHostsKey),
              let list = try? JSONDecoder().decode(KnownHosts.self, from: data) else {
            return KnownHosts()
        }
        return list
    }

    func rememberHost(origin: URL) {
        var list = knownHosts
        list.remember(origin: origin)
        if let data = try? JSONEncoder().encode(list) {
            defaults.set(data, forKey: knownHostsKey)
        }
    }

    /// The credential this record authenticates with, whichever kind it is — the one thing every
    /// call site hands to `HostCredential`, so nothing branches on "paired or signed in".
    var credentialSource: HostCredential.Source? {
        guard let host else { return nil }
        if let token = accountToken, !token.isEmpty, let account = host.account {
            return .account(AccountSession(token: token,
                                           sessionID: account.sessionID,
                                           username: account.username,
                                           label: host.deviceName,
                                           expiresAt: account.expiresAt,
                                           idleExpiresAt: account.expiresAt,
                                           protocolVersion: account.protocolVersion))
        }
        guard let token = refreshToken, !token.isEmpty else { return nil }
        return .device(.init(deviceID: host.deviceID, refreshToken: token))
    }

    func save(host: PairedHost, refreshToken: String) {
        self.host = host
        if let data = try? JSONEncoder().encode(host) {
            defaults.set(data, forKey: hostKey)
        }
        if let data = refreshToken.data(using: .utf8) {
            secrets.set(data, for: tokenKey)
        }
        // One credential per host: a pairing replaces a session, and vice versa.
        secrets.remove(accountTokenKey)
    }

    /// Store a password sign-in. The session's token goes to the Keychain under the account key —
    /// the same place, and the same posture, as the refresh token a pairing writes.
    func save(host: PairedHost, session: AccountSession) {
        var record = host
        record.kind = .account
        record.deviceID = session.sessionID
        record.protocolVersion = session.protocolVersion
        record.account = PairedHost.Account(username: session.username,
                                            sessionID: session.sessionID,
                                            expiresAt: session.expiresAt,
                                            protocolVersion: session.protocolVersion)
        self.host = record
        if let data = try? JSONEncoder().encode(record) {
            defaults.set(data, forKey: hostKey)
        }
        if let data = session.token.data(using: .utf8) {
            secrets.set(data, for: accountTokenKey)
        }
        secrets.remove(tokenKey)
    }

    func clear() {
        host = nil
        defaults.removeObject(forKey: hostKey)
        secrets.remove(tokenKey)
        secrets.remove(accountTokenKey)
    }

    // MARK: Previews

    static func preview(paired: Bool = true) -> HostStore {
        let defaults = UserDefaults(suiteName: "dunebot.mobile.preview") ?? .standard
        defaults.removePersistentDomain(forName: "dunebot.mobile.preview")
        let store = HostStore(defaults: defaults, secrets: MemorySecretStore())
        guard paired, let base = PairedHost.baseURL(fromHost: "dune.example.ts.net") else {
            return store
        }
        store.save(host: PairedHost(deviceID: "dev-preview",
                                    deviceName: "Preview iPhone",
                                    host: "dune.example.ts.net",
                                    baseURL: base,
                                    platform: "ios",
                                    pairedAt: Date().addingTimeInterval(-86_400 * 3),
                                    protocolVersion: 1),
                   refreshToken: "preview-refresh-token")
        return store
    }
}

/// The transport factory runs off the main actor, so the current credentials are mirrored
/// into this actor whenever they change. One writer (`AppEnvironment`), one reader (the
/// `GatewayClient` factory).
actor CredentialBox {
    private var host: PairedHost?
    private var source: HostCredential.Source?

    /// One writer (`AppEnvironment`), one reader (the `GatewayClient` factory). The source is the
    /// credential itself — a device pair or an account session — so the reader never has to know
    /// which kind of host this is.
    func update(host: PairedHost?, source: HostCredential.Source?) {
        self.host = host
        self.source = source
    }

    func credentials() -> (host: PairedHost, source: HostCredential.Source)? {
        guard let host, let source else { return nil }
        return (host, source)
    }
}
