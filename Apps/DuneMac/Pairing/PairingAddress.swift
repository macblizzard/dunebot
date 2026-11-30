import Foundation
import DuneKit

/// Where this Mac is pointed: the host's WebSocket URL and the credentials it presents.
///
/// Deliberately a value type with no socket in it, so the pair sheet can validate a pasted
/// address without touching the network and the shell can be previewed offline.
///
/// Two shapes exist, and only one of them is a pairing:
///
/// - **Device** (`deviceID` + `refreshToken`, both from `POST /v1/pair/claim`): the durable
///   credential. Every token this Mac uses — the 300-second access token for HTTP, the 30-second
///   single-use `ws_ticket` for a socket — is minted from it (`HostCredential`).
/// - **Ticket** (`deviceID` empty, the stored string is a one-use ticket, or a URL that already
///   carries `?ticket=`): good for exactly one connection. Records written before the credential
///   split have this shape with a ticket where the refresh token belongs. They cannot be
///   exchanged, so they are *recognised* (`isLegacyTicketBearer`) and answered with a pairing
///   request, never silently reused as a bearer.
struct PairingAddress: Equatable, Sendable, Codable {
    /// The normalised base URL, e.g. `wss://dune.example.ts.net` or
    /// `wss://dune.example.ts.net/v1/ws`.
    let baseURL: String
    /// The bridge's device id, from `pair/claim`. Empty for a one-shot ticket.
    var deviceID: String = ""
    /// The refresh token — the durable half of the pairing. A one-shot ticket when `deviceID` is
    /// empty, which is the old shape and not a credential (`isLegacyTicketBearer`).
    let refreshToken: String

    init(baseURL: String, deviceID: String = "", refreshToken: String) {
        self.baseURL = baseURL
        self.deviceID = deviceID
        self.refreshToken = refreshToken
    }

    private enum CodingKeys: String, CodingKey {
        case baseURL
        case deviceID = "device_id"
        case refreshToken = "refresh_token"
        /// What every record written before the split called the same field. A ticket, for those
        /// records; a refresh token, for a device pairing written by this build's predecessor.
        case legacyToken = "token"
    }

    /// Read both shapes.
    ///
    /// The old record held `{"baseURL": …, "deviceID": …, "token": …}` where `token` was the
    /// refresh token for a device pairing and a one-use ticket for the escape hatch. Reading it
    /// under the new name is the migration: the device half keeps working with no re-pair, and the
    /// ticket half is left visibly a ticket, which is what `isLegacyTicketBearer` reports so the app
    /// can ask for a code once instead of presenting a spent credential.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        baseURL = try container.decode(String.self, forKey: .baseURL)
        deviceID = try container.decodeIfPresent(String.self, forKey: .deviceID) ?? ""
        if let token = try container.decodeIfPresent(String.self, forKey: .refreshToken) {
            refreshToken = token
        } else {
            refreshToken = try container.decode(String.self, forKey: .legacyToken)
        }
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(baseURL, forKey: .baseURL)
        try container.encode(deviceID, forKey: .deviceID)
        try container.encode(refreshToken, forKey: .refreshToken)
    }

    /// The old shape: a record whose only credential is a one-use ticket.
    ///
    /// Distinguished by the absence of a `device_id`, which the host always issues with a refresh
    /// token and never with a ticket (`pair/claim` answers both fields together). Nothing here can
    /// be exchanged for a token, so the app must ask for a pairing code — once — rather than keep a
    /// value that mints nothing.
    var isLegacyTicketBearer: Bool { isTicketOnly }

    /// The first DNS label: `dune.example.ts.net` → `dunebot`. That is the name the
    /// connection chip shows; the full host is in the context panel.
    var displayHost: String {
        let host = URLComponents(string: baseURL)?.host ?? baseURL
        guard let first = host.split(separator: ".").first, !first.isEmpty else { return host }
        return String(first)
    }

    var isTicketOnly: Bool {
        deviceID.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Where the relay is mounted on the bridge.
    static let relayPath = "/v1/ws"

    /// `baseURL` with a plaintext scheme taken off when the host is not this machine.
    ///
    /// `parse` upgrades what the pair sheet accepts, and this is the second lock: a pairing decoded
    /// from a save written before that rule, or an address constructed directly in a test, still
    /// cannot dial plaintext to a tailnet name or a LAN address. The rewrite only ever runs in one
    /// direction — `wss` is never turned into `ws`, whatever the host.
    private func securedBaseURL() -> String {
        guard var components = URLComponents(string: baseURL),
              (components.scheme ?? "").lowercased() == "ws",
              !LoopbackHost.isLoopback(components.host)
        else { return baseURL }
        components.scheme = "wss"
        return components.url?.absoluteString ?? baseURL
    }

    /// The socket URL for one connection, with its ticket attached.
    ///
    /// The bridge's relay takes the credential as `?ticket=` (`Bridge/README.md`,
    /// "Endpoints"). A pasted URL that already carries a ticket keeps it.
    func webSocketURL(ticket: String) throws -> URL {
        guard var components = URLComponents(string: securedBaseURL()) else {
            throw PairingError.malformedURL
        }
        let scheme = (components.scheme ?? "").lowercased()
        guard scheme == "wss" || scheme == "ws" else {
            throw PairingError.unsupportedScheme(components.scheme ?? "none")
        }
        guard components.host?.isEmpty == false else {
            throw PairingError.missingHost
        }
        if components.path.isEmpty || components.path == "/" {
            components.path = PairingAddress.relayPath
        }
        var items = components.queryItems ?? []
        let hasTicket = items.contains { $0.name == "ticket" && !($0.value ?? "").isEmpty }
        if !hasTicket, !ticket.isEmpty {
            items.append(URLQueryItem(name: "ticket", value: ticket))
        }
        components.queryItems = items.isEmpty ? nil : items
        guard let url = components.url else { throw PairingError.malformedURL }
        return url
    }

    /// The local-computer executor socket. This is an *outbound* connection from the Mac to the
    /// bridge: no inbound port, no SSH, no Remote Login. The ticket is minted per connection.
    func localComputerSocketURL(ticket: String) throws -> URL {
        guard var components = URLComponents(string: securedBaseURL()) else { throw PairingError.malformedURL }
        let scheme = (components.scheme ?? "").lowercased()
        guard scheme == "wss" || scheme == "ws", components.host?.isEmpty == false else {
            throw PairingError.malformedURL
        }
        components.path = "/v1/local-computers/ws"
        components.query = nil
        components.fragment = nil
        if !ticket.isEmpty {
            components.queryItems = [URLQueryItem(name: "ticket", value: ticket)]
        }
        guard let url = components.url else { throw PairingError.malformedURL }
        return url
    }

    /// A `ws_ticket` for **one socket upgrade** — the relay, the local computer, the voice route.
    ///
    /// Deliberately not the API credential: a ticket is single-use and dies after 30 s, so a route
    /// that keeps one is a route that fails its second request. HTTP goes through `credential(_:)`.
    func socketTicket() async throws -> String {
        guard !isTicketOnly else { return refreshToken }
        let exchange = BridgeTokenExchange(origin: try apiOrigin(),
                                           deviceID: deviceID,
                                           refreshToken: refreshToken)
        return try await exchange.mintTicket()
    }

    /// The device credential every HTTP route authenticates with.
    ///
    /// One instance per host, shared by every client the window builds: the access token it mints
    /// is valid for 300 s and is refreshed there, once, rather than per call site. A legacy
    /// ticket-only record throws `.needsPairing` — it has nothing to exchange, and a ticket must not
    /// become a bearer.
    func credential(session: URLSession = .shared) throws -> HostCredential {
        guard !isTicketOnly, !refreshToken.isEmpty else {
            throw HostCredential.Failure.needsPairing(PairingMigration.legacyMessage)
        }
        return HostCredential(origin: try apiOrigin(),
                              pair: .init(deviceID: deviceID, refreshToken: refreshToken),
                              session: session)
    }

    /// The socket URL for a connection attempt, minting a ticket first when we can.
    func socketURL() async throws -> URL {
        let ticket = try await socketTicket()
        return try webSocketURL(ticket: ticket)
    }

    /// `wss://host` → `https://host`; `ws://127.0.0.1:8787` → `http://127.0.0.1:8787`. The
    /// path is dropped because `/v1/token` hangs off the origin, not off `/v1/ws`.
    func apiOrigin() throws -> URL {
        guard var components = URLComponents(string: securedBaseURL()) else {
            throw PairingError.malformedURL
        }
        switch (components.scheme ?? "").lowercased() {
        case "wss": components.scheme = "https"
        case "ws": components.scheme = "http"
        case let other: throw PairingError.unsupportedScheme(other.isEmpty ? "none" : other)
        }
        components.path = ""
        components.query = nil
        components.fragment = nil
        guard let url = components.url else { throw PairingError.malformedURL }
        return url
    }

    /// The host's web app — the same origin as the socket, at `/app/bots`.
    ///
    /// The page that creates a bot, and the only door a host with no engine needs: the daemon serves
    /// the relay and this app from one process (`duned/src/web/mod.rs`), so the origin is the one
    /// already paired. `nil` when the address cannot be parsed, and the caller then says the
    /// sentence without the button rather than offering a broken link.
    var webAppURL: URL? {
        guard let origin = try? apiOrigin() else { return nil }
        return origin.appendingPathComponent("app/bots")
    }

    /// Validate what the sheet has, before anything is persisted or dialled.
    ///
    /// A bare host is accepted (`dunebot.ts.net`); the scheme is then assumed to be `wss`, because a
    /// Dunebot host on a tailnet is TLS or nothing.
    ///
    /// A typed plaintext (`ws`) URL is honoured only for a loopback host. Anything else is **upgraded** to
    /// `wss://` and the rest of the URL is kept: the person meant that host, not a cleartext one, and
    /// the ticket in the query string plus every frame after it is a credential. The rewrite is one
    /// way — nothing here ever turns `wss` into `ws`.
    static func parse(_ rawURL: String, deviceID rawDeviceID: String = "", token rawToken: String) throws -> PairingAddress {
        var text = rawURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { throw PairingError.missingURL }
        if !text.contains("://") {
            text = "wss://" + text
        }
        guard var components = URLComponents(string: text) else {
            throw PairingError.malformedURL
        }
        let scheme = (components.scheme ?? "").lowercased()
        guard scheme == "wss" || scheme == "ws" else {
            throw PairingError.unsupportedScheme(components.scheme ?? "none")
        }
        guard let host = components.host, !host.isEmpty else {
            throw PairingError.missingHost
        }
        if scheme == "ws", !LoopbackHost.isLoopback(host) {
            components.scheme = "wss"
        }
        let token = rawToken.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasTicket = (components.queryItems ?? []).contains {
            $0.name == "ticket" && !($0.value ?? "").isEmpty
        }
        guard hasTicket || !token.isEmpty else { throw PairingError.missingToken }
        // Never fall back to the text as typed: after an upgrade that string is the plaintext URL,
        // and a fallback would be exactly the silent downgrade this method exists to prevent.
        guard let normalised = components.url?.absoluteString else {
            throw PairingError.malformedURL
        }

        return PairingAddress(baseURL: normalised,
                              deviceID: rawDeviceID.trimmingCharacters(in: .whitespacesAndNewlines),
                              refreshToken: token)
    }
}

enum PairingError: LocalizedError, Equatable {
    case missingURL
    case malformedURL
    case unsupportedScheme(String)
    case missingHost
    case missingToken

    var errorDescription: String? {
        switch self {
        case .missingURL:
            return "Enter the host's WebSocket URL."
        case .malformedURL:
            return "That URL cannot be read. It should look like wss://dune.example.ts.net."
        case .unsupportedScheme(let scheme):
            // The one place this file spells a plaintext URL, because the reader of the error needs
            // the two literals to compare. Nothing dials what it says.
            // nosemgrep: javascript.lang.security.detect-insecure-websocket.detect-insecure-websocket
            return "Use wss:// (or ws:// on your own loopback) — not \(scheme)://."
        case .missingHost:
            return "The URL has no host in it."
        case .missingToken:
            return "Paste the device token from your host, or a URL that already carries ?ticket=…"
        }
    }

    var code: String {
        switch self {
        case .missingURL: return "missing-url"
        case .malformedURL: return "bad-url"
        case .unsupportedScheme: return "bad-scheme"
        case .missingHost: return "no-host"
        case .missingToken: return "no-token"
        }
    }
}
