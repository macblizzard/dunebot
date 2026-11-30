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
    /// When this host was **signed out of but kept**: the row is in the roster and the credential is
    /// not. Optional on the way in, so every record written before multi-host still decodes.
    var signedOutAt: Date? = nil

    /// Which way this phone got in.
    var credentialKind: Kind { kind ?? (account == nil ? .device : .account) }

    var id: String { deviceID }

    /// The first DNS label, which is what the picker and the connection chip call it:
    /// `dune.example.ts.net` → `dune`.
    var displayName: String {
        SavedHostRow.displayName(for: host)
    }

    /// This host as one row of a saved-host list. `signedIn` comes from the caller because the
    /// credential lives in the Keychain and this struct deliberately cannot see it.
    func savedRow(signedIn: Bool) -> SavedHostRow {
        SavedHostRow(origin: baseURL.absoluteString,
                     display: displayName,
                     username: account?.username,
                     signedIn: signedIn)
    }

    /// The host's web app — the same origin as every bridge call, at `/app/bots`.
    ///
    /// The page that creates a bot on a host with no engine. Derived, never guessed: the relay and
    /// the web app are one process on one origin (`duned/src/web/mod.rs`), and the anchor is only
    /// drawn when this can be built.
    var webAppURL: URL? { baseURL.appendingPathComponent("app/bots") }

    /// `https://host` in, `wss://host/v1/ws` out. Anything that parsed as http(s) maps to
    /// its socket twin; a bare host gets https unless it is a loopback address, which is
    /// the only case the bridge itself allows in the clear.
    ///
    /// The rules themselves live in `HostAddress`, which both apps and both onboarding screens use:
    /// `host:port`, `http://…` and `https://…` in, a canonical origin out, and a refusal sentence for
    /// a path, a query, a space or cleartext to a remote host.
    static func baseURL(fromHost raw: String) -> URL? {
        guard case .success(let origin) = HostAddress.origin(from: raw) else { return nil }
        return origin
    }

    /// Why an address was refused, for a form that wants the sentence rather than a nil.
    static func refusal(fromHost raw: String) -> HostAddress.Refusal? {
        guard case .failure(let refusal) = HostAddress.origin(from: raw) else { return nil }
        return refusal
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
    /// The host the app is pointed at, or `nil` when none is open — a fresh install, or every saved
    /// host signed out. A host with no credential is **not** this: it is a row.
    @Published private(set) var host: PairedHost? = nil

    /// Every host this phone has saved, most recent first.
    ///
    /// The roster is what the picker draws and what makes a second host possible: signing in to one
    /// host must not overwrite another's row, and signing out of one must not remove it.
    @Published private(set) var hosts: [PairedHost] = []

    private let defaults: UserDefaults
    private let secrets: SecretStore
    /// The host that was open last, so a launch with one saved host needs no question.
    private let hostKey = "dunebot.pairedHost"
    /// The roster.
    private let hostsKey = "dunebot.savedHosts"
    /// What a build before multi-host wrote: one credential under one key, for the one host. Read
    /// once and migrated onto that host's origin — never written again.
    private let tokenKey = "dunebot.refreshToken"
    private let accountTokenKey = "dunebot.accountSession"
    private let knownHostsKey = "dunebot.knownHosts"

    /// Eight is the whole roster, the same bound the Mac keeps: more than a picker shows, fewer than
    /// a scroll.
    static let limit = 8

    init(defaults: UserDefaults = .standard, secrets: SecretStore = KeychainSecretStore()) {
        self.defaults = defaults
        self.secrets = secrets
        hosts = Self.decodeHosts(defaults.data(forKey: hostsKey))
        var active: PairedHost?
        if let data = defaults.data(forKey: hostKey),
           let decoded = try? JSONDecoder().decode(PairedHost.self, from: data) {
            if hosts.isEmpty { hosts = [decoded] }
            active = decoded
        }
        migrateLegacyCredentialIfNeeded()
        // Only a host with something to present is "open": a signed-out row is a row, and the
        // connect step is where it belongs until a password arrives.
        if let candidate = active, hasCredential(candidate) {
            host = candidate
        }
    }

    // MARK: The credential, per host

    /// Where one host's credential lives. Keyed by the **origin**, so two hosts cannot share a
    /// Keychain item and signing in to a second one cannot overwrite the first.
    private func tokenKey(for record: PairedHost) -> String {
        "dunebot.refreshToken.\(record.baseURL.absoluteString)"
    }

    private func sessionKey(for record: PairedHost) -> String {
        "dunebot.accountSession.\(record.baseURL.absoluteString)"
    }

    /// This host's credential, whichever kind it is — the one thing every call site hands to
    /// `HostCredential`, so nothing branches on "paired or signed in".
    func credential(for record: PairedHost) -> HostCredential.Source? {
        if let data = secrets.data(for: sessionKey(for: record)),
           let token = String(data: data, encoding: .utf8), !token.isEmpty,
           let account = record.account {
            return .account(AccountSession(token: token,
                                           sessionID: account.sessionID,
                                           username: account.username,
                                           label: record.deviceName,
                                           expiresAt: account.expiresAt,
                                           idleExpiresAt: account.expiresAt,
                                           protocolVersion: account.protocolVersion))
        }
        if let data = secrets.data(for: tokenKey(for: record)),
           let token = String(data: data, encoding: .utf8), !token.isEmpty {
            return .device(.init(deviceID: record.deviceID, refreshToken: token))
        }
        return nil
    }

    /// Whether this row can connect without asking for a password. A signed-out row cannot.
    func hasCredential(_ record: PairedHost) -> Bool {
        credential(for: record) != nil
    }

    /// The open host's credential, for the mirror the transport factory reads.
    var credentialSource: HostCredential.Source? {
        guard let host else { return nil }
        return credential(for: host)
    }

    /// The open host's token, whichever kind — kept for the call sites that only need a string.
    var refreshToken: String? {
        guard let host else { return nil }
        guard let data = secrets.data(for: tokenKey(for: host)) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    var accountToken: String? {
        guard let host else { return nil }
        guard let data = secrets.data(for: sessionKey(for: host)) else { return nil }
        return String(data: data, encoding: .utf8)
    }

    var isPaired: Bool { host != nil }

    /// The rows a picker or a Settings list draws: name, origin, who, signed in or out.
    var savedRows: [SavedHostRow] {
        hosts.map { record in
            SavedHostRow(origin: record.baseURL.absoluteString,
                         display: record.displayName,
                         username: record.account?.username,
                         signedIn: hasCredential(record))
        }
    }

    // MARK: Writing

    /// Remember a device pairing, replacing any record for the same origin.
    func save(host record: PairedHost, refreshToken: String) {
        var record = record
        record.signedOutAt = nil
        upsert(record)
        self.host = record
        defaults.set(try? JSONEncoder().encode(record), forKey: hostKey)
        if let data = refreshToken.data(using: .utf8) {
            secrets.set(data, for: tokenKey(for: record))
        }
        // One credential per host: a pairing replaces a session, and vice versa.
        secrets.remove(sessionKey(for: record))
    }

    /// Remember a password sign-in. The session's token goes to the Keychain under that host's own
    /// session key — the same place, and the same posture, as the refresh token a pairing writes.
    func save(host record: PairedHost, session: AccountSession) {
        var record = record
        record.kind = .account
        record.deviceID = session.sessionID
        record.protocolVersion = session.protocolVersion
        record.account = PairedHost.Account(username: session.username,
                                            sessionID: session.sessionID,
                                            expiresAt: session.expiresAt,
                                            protocolVersion: session.protocolVersion)
        record.signedOutAt = nil
        upsert(record)
        self.host = record
        defaults.set(try? JSONEncoder().encode(record), forKey: hostKey)
        if let data = session.token.data(using: .utf8) {
            secrets.set(data, for: sessionKey(for: record))
        }
        secrets.remove(tokenKey(for: record))
    }

    /// Point the app at one saved host. Nothing is signed out; this is which one is on screen.
    func activate(_ record: PairedHost) {
        guard hosts.contains(where: { $0.baseURL.absoluteString == record.baseURL.absoluteString }) else { return }
        host = record
        if let data = try? JSONEncoder().encode(record) {
            defaults.set(data, forKey: hostKey)
        }
    }

    /// Sign one host out: its credentials go, its row and its account name stay.
    ///
    /// The row is the point — the address is remembered so coming back is a password rather than a
    /// tailnet name typed from memory, and `hasCredential` is what makes the picker say so.
    func signOut(_ record: PairedHost) {
        secrets.remove(tokenKey(for: record))
        secrets.remove(sessionKey(for: record))
        if host?.baseURL.absoluteString == record.baseURL.absoluteString {
            host = nil
            defaults.removeObject(forKey: hostKey)
        }
        // The account name survives; the session it named does not.
        if let index = hosts.firstIndex(where: { $0.baseURL.absoluteString == record.baseURL.absoluteString }) {
            var row = hosts[index]
            row.signedOutAt = Date()
            hosts[index] = row
            writeHosts()
        }
    }

    /// Forget a host outright: its row, its credential, the lot.
    func forget(_ record: PairedHost) {
        signOut(record)
        hosts.removeAll { $0.baseURL.absoluteString == record.baseURL.absoluteString }
        writeHosts()
    }

    /// Unpair the open host — the same as forgetting it. Other saved hosts are untouched.
    func clear() {
        guard let host else { return }
        // The pre-multi-host keys as well: they are read once on upgrade, and removing them here
        // means a downgraded build cannot resurrect a host this phone has just let go of.
        secrets.remove(tokenKey)
        secrets.remove(accountTokenKey)
        forget(host)
    }

    // MARK: Remembered hosts

    /// The hosts this phone has signed in to, most recent first — **names only**.
    ///
    /// `KnownHosts` has no field a token could be written into, so `UserDefaults` is the right home
    /// for it: the credential is the Keychain items above, and the list a sign-in form offers must
    /// not be able to hold one. Written after every successful pairing or sign-in.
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

    // MARK: Private

    /// Put a record in the roster, most recent first, replacing the one for its origin.
    private func upsert(_ record: PairedHost) {
        var list = hosts.filter { $0.baseURL.absoluteString != record.baseURL.absoluteString }
        list.insert(record, at: 0)
        hosts = Array(list.prefix(HostStore.limit))
        writeHosts()
    }

    private func writeHosts() {
        if let data = try? JSONEncoder().encode(hosts) {
            defaults.set(data, forKey: hostsKey)
        }
    }

    private static func decodeHosts(_ data: Data?) -> [PairedHost] {
        guard let data, let list = try? JSONDecoder().decode([PairedHost].self, from: data) else { return [] }
        return list
    }

    /// The one-time move from "one credential under one key" to "one credential per origin".
    ///
    /// Read only when a saved host has no credential of its own and an old key still holds one:
    /// that is a phone upgrading, and the alternative is every owner re-typing a password that is
    /// already in the Keychain.
    private func migrateLegacyCredentialIfNeeded() {
        guard let active = host ?? hosts.first,
              credential(for: active) == nil else { return }
        if let data = secrets.data(for: active.credentialKind == .account ? accountTokenKey : tokenKey) {
            let key = active.credentialKind == .account ? sessionKey(for: active) : tokenKey(for: active)
            secrets.set(data, for: key)
            secrets.remove(tokenKey)
            secrets.remove(accountTokenKey)
        }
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
