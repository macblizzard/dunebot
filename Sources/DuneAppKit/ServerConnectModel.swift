import Combine
import Foundation
import DuneKit

/// Why a typed server cannot be paired, in the words the form prints.
///
/// Short declaratives, no exclamation marks: the app states what is wrong and what to do about it.
/// These strings are the whole of the manual path's feedback, so they are also what a person sees
/// when the server is not a Dunebot server at all.
public enum ServerEntryError: LocalizedError, Equatable {
    case missingAddress
    case unusableAddress
    case plaintext
    case missingToken
    case missingDeviceID

    public var errorDescription: String? {
        switch self {
        case .missingAddress:
            return "Enter the server's address."
        case .unusableAddress:
            return "That address cannot be read. Use https://name.ts.net or 127.0.0.1:8788."
        case .plaintext:
            return "This server answers over plain HTTP. Use its tailnet name, or 127.0.0.1 for this machine."
        case .missingToken:
            return "Paste the device token from the server."
        case .missingDeviceID:
            return "Paste the device id the server issued with the token."
        }
    }

    public var code: String {
        switch self {
        case .missingAddress: return "missing-address"
        case .unusableAddress: return "bad-address"
        case .plaintext: return "plain-http"
        case .missingToken: return "no-token"
        case .missingDeviceID: return "no-device-id"
        }
    }
}

/// The address rules for a server somebody typed or tapped.
///
/// The same two-shape rule the pairing path already applies, stated once, so the form cannot accept
/// something `PairingAddress` (Mac) or `PairedHost` (phone) would then refuse:
///
/// * a bare `name.ts.net` is `https://name.ts.net` — a Dunebot server is TLS or nothing;
/// * a bare loopback (`127.0.0.1:8788`, `localhost:8788`) is `http://`, the one cleartext host both
///   pairing paths allow;
/// * plain `http://` to anything else is refused here with a sentence, rather than upgraded behind
///   the person's back into a `wss://` dial that cannot work.
public enum ServerAddress {
    public static func parse(_ raw: String) throws -> URL {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { throw ServerEntryError.missingAddress }
        if !text.contains("://") {
            // Mirrors `PairedHost.baseURL(fromHost:)`: loopback is the cleartext case, everything
            // else is TLS.
            let lowercase = text.lowercased()
            let loopback = lowercase.hasPrefix("localhost")
                || lowercase.hasPrefix("127.")
                || lowercase.hasPrefix("[::1]")
            text = (loopback ? "http://" : "https://") + text
        }
        guard let components = URLComponents(string: text),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              let host = components.host,
              !host.isEmpty else {
            throw ServerEntryError.unusableAddress
        }
        if scheme == "http", !LoopbackHost.isLoopback(host) {
            throw ServerEntryError.plaintext
        }
        // The base is the origin: a pasted `/v1/health`, a path and a query are dropped, exactly as
        // `PairingAddress.apiOrigin()` drops them.
        var base = URLComponents()
        base.scheme = scheme
        base.host = host
        base.port = components.port
        guard let url = base.url else { throw ServerEntryError.unusableAddress }
        return url
    }

    /// The socket spelling of a checked address: `https://` → `wss://`, `http://` → `ws://`.
    ///
    /// The Mac's pairing record *is* a WebSocket URL — `PairingAddress.parse` refuses anything but
    /// `ws`/`wss` — while the health check is an HTTP GET. This is the one-word translation between
    /// the two, and it is the same rewiring `PairingLink.websocketBase` performs on a scanned link.
    /// The phone stores an http(s) base and needs no translation.
    public static func websocketBase(_ address: String) -> String {
        guard let components = URLComponents(string: address),
              let host = components.host, !host.isEmpty else { return address }
        var rebuilt = URLComponents()
        rebuilt.scheme = (components.scheme ?? "").lowercased() == "http" ? "ws" : "wss"
        rebuilt.host = host
        rebuilt.port = components.port
        return rebuilt.url?.absoluteString ?? address
    }
}

/// Everything the pairing path needs, once the form has been checked against the server.
///
/// Produced only by ``ServerConnectModel/validated()``, which is the one place that asks
/// `/v1/health`. A caller that has one of these can pair; there is no other way to obtain one from
/// typed text.
public struct ManualServerEntry: Equatable, Sendable {
    /// The base URL, normalised by ``ServerAddress``.
    public let address: String
    /// The device id from `pair/claim`, empty for a one-shot ticket.
    public let deviceID: String
    /// The refresh token, or a one-shot ticket.
    public let token: String
    /// What the server answered. Its protocol version is what the phone records on the pairing.
    public let health: ServerHealth

    public init(address: String, deviceID: String, token: String, health: ServerHealth) {
        self.address = address
        self.deviceID = deviceID
        self.token = token
        self.health = health
    }
}

/// The manual half of "connect to a server": two fields, a health check, and nothing stored until
/// the check has answered.
///
/// It owns no pairing and no transport. `validated()` is the gate: it returns an entry only after
/// `/v1/health` said this is a Dunebot server, and both settings surfaces call it *before* their
/// app's existing pairing verb. Neither app gets a second way to write a host record.
///
/// The discovered rows live on ``DunebotServerBrowser``, not here: a tap on a row only fills
/// ``address``, because finding a server is not pairing with one.
@MainActor
public final class ServerConnectModel: ObservableObject {

    /// What the form is doing. `failed` carries the sentence the form prints verbatim.
    public enum Phase: Equatable {
        case idle
        case checking
        case failed(String)
    }

    /// The server's address, as typed or as a discovered row supplied it.
    @Published public var address = ""
    /// The device refresh token from the server, or a one-shot ticket.
    @Published public var token = ""
    /// The device id from `pair/claim`. Optional on the Mac (a ticket needs none), required on the
    /// phone (a refresh token is minted against one).
    @Published public var deviceID = ""
    @Published public private(set) var phase: Phase = .idle

    /// Whether an empty device id is a refusal. Set by the phone's surface, whose bridge mints every
    /// ticket from a `device_id` + refresh token pair, so a ticket-only record cannot reconnect.
    public let requiresDeviceID: Bool

    public init(requiresDeviceID: Bool = false) {
        self.requiresDeviceID = requiresDeviceID
    }

    /// True while a health check is on the wire. The buttons read it for their busy state.
    public var isChecking: Bool { phase == .checking }

    /// The sentence to print under the fields, or nil.
    public var errorText: String? {
        if case .failed(let why) = phase { return why }
        return nil
    }

    /// Whether the form has enough to ask. The real gate is ``validated()``; this only keeps a press
    /// from asking a question with an empty field.
    public var canSubmit: Bool {
        !address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !token.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && phase != .checking
    }

    /// Take a discovered server's address. Nothing is stored and no credential is touched.
    public func choose(_ server: DiscoveredServer) {
        address = server.address
        phase = .idle
    }

    /// Show a sentence the caller learned elsewhere — the pairing verb's own refusal, for instance.
    public func refuse(_ why: String) {
        phase = .failed(why)
    }

    /// Back to the fields, with no sentence.
    public func forget() {
        phase = .idle
    }

    /// Check the fields against the server, then hand back what the pairing path needs.
    ///
    /// Order matters and is the contract: shape, credential, *then* the server. A request is never
    /// sent for an address that cannot be read, and the returned entry exists only when
    /// `/v1/health` answered as a Dunebot server. The caller pairs with what comes back and can
    /// create no record from raw text.
    public func validated() async -> ManualServerEntry? {
        guard phase != .checking else { return nil }
        let typedAddress = address.trimmingCharacters(in: .whitespacesAndNewlines)
        let typedToken = token.trimmingCharacters(in: .whitespacesAndNewlines)
        let typedDeviceID = deviceID.trimmingCharacters(in: .whitespacesAndNewlines)

        do {
            let base = try ServerAddress.parse(typedAddress)
            guard !typedToken.isEmpty else { throw ServerEntryError.missingToken }
            if requiresDeviceID, typedDeviceID.isEmpty { throw ServerEntryError.missingDeviceID }

            phase = .checking
            let answer = await DunebotHealth.probe(base)
            switch answer {
            case .unreachable(let why):
                phase = .failed(why)
                ClientLog.note("manual server entry refused: \(why)", level: .info, category: "discovery")
                return nil
            case .answering(let health):
                phase = .idle
                return ManualServerEntry(address: base.absoluteString,
                                         deviceID: typedDeviceID,
                                         token: typedToken,
                                         health: health)
            }
        } catch let error as ServerEntryError {
            phase = .failed(error.errorDescription ?? "That server cannot be used.")
            return nil
        } catch {
            phase = .failed(error.localizedDescription)
            return nil
        }
    }
}
