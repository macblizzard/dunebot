import Combine
import DuneKit
import Foundation

/// What `/v1/health` answers, as far as a person choosing a server needs to know.
///
/// The route is the one endpoint that answers without a bearer (`docs/DUNED.md`), so it is the only
/// question a client may ask a server it has no credential for. It answers a liveness fact, not an
/// authorisation: finding a server is not pairing with it.
public struct ServerHealth: Equatable, Sendable {
    /// `protocol_version` as the server reported it. Optional because a server older than the field
    /// still answers `status: ok`, and that is a working server.
    public let protocolVersion: Int?
    /// Whether the server says its socket is mounted. Nothing acts on it yet — it is what the row
    /// can say when a server is up but not relaying.
    public let webSocket: Bool

    public init(protocolVersion: Int?, webSocket: Bool = false) {
        self.protocolVersion = protocolVersion
        self.webSocket = webSocket
    }
}

/// The two things a probe can answer. Never an error type: "no answer" is information about a
/// candidate, and the copy on the row is the whole of it.
public enum HealthAnswer: Equatable, Sendable {
    case answering(ServerHealth)
    case unreachable(String)
}

/// `GET /v1/health` against one candidate address.
///
/// Static and value-only on purpose: the browser owns discovery, the model owns the form, and both
/// ask this one question through here so "is it a Dunebot server" has a single answer.
public enum DunebotHealth {
    /// The health URL for a base such as `https://name.ts.net` or `http://127.0.0.1:8788`.
    public static func healthURL(for base: URL) -> URL {
        base.appendingPathComponent("v1/health")
    }

    /// Ask the server, once. The request is the only network work in this feature.
    ///
    /// Runs off the main actor by construction: this is a `nonisolated` async function, so awaiting
    /// it from a `@MainActor` browser suspends that browser rather than blocking it. A 5 s deadline
    /// keeps an unreachable address from holding a row at "Checking…" for a whole minute.
    public static func probe(_ base: URL, session: URLSession = .shared) async -> HealthAnswer {
        let url = healthURL(for: base)
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 5
        request.setValue("application/json", forHTTPHeaderField: "Accept")

        do {
            let (data, response) = try await session.data(for: request)
            guard let http = response as? HTTPURLResponse else {
                return .unreachable("No HTTP answer at /v1/health.")
            }
            guard http.statusCode == 200 else {
                return .unreachable("The server answered \(http.statusCode) at /v1/health.")
            }
            struct Body: Decodable {
                let status: String?
                let protocolVersion: Int?
                let webSocket: Bool?

                enum CodingKeys: String, CodingKey {
                    case status
                    case protocolVersion = "protocol_version"
                    case webSocket = "ws"
                }
            }
            guard let body = try? JSONDecoder().decode(Body.self, from: data),
                  body.status == "ok" else {
                return .unreachable("Something answered, but it is not a Dunebot server.")
            }
            return .answering(ServerHealth(protocolVersion: body.protocolVersion,
                                           webSocket: body.webSocket ?? false))
        } catch {
            // The address is a candidate a person typed; a refused connection is ordinary. One line
            // at info, with the URL, because "nothing is advertised" reports are answered by it.
            ClientLog.note("health probe \(url.absoluteString) did not answer: \(error.localizedDescription)",
                           level: .info,
                           category: "discovery")
            return .unreachable("No answer at /v1/health. Check the address, and that the server is running.")
        }
    }
}

/// One server found on the local network, before anybody has tapped it.
///
/// A value, with no credential in it: discovery reads what Bonjour advertises and nothing else.
/// Nothing here is persisted — the row exists for as long as the browser holds it, and the pairing
/// record is created only by the pairing path, from what the person chose.
public struct DiscoveredServer: Identifiable, Equatable, Sendable {
    /// Whether the server answered `/v1/health`, and if not, the one line the row prints.
    public enum Reach: Equatable, Sendable {
        case checking
        case answering(ServerHealth)
        case unreachable(String)
    }

    /// The service name as advertised — `duned on box`, `dunebot`, a container's hostname.
    public let name: String
    /// The resolved host, without Bonjour's trailing dot.
    public let host: String
    /// The port the service advertises (`0` when it did not say).
    public let port: Int
    /// The base URL this row would pair with: the service's own `url=` address when it advertises
    /// one (a tailnet name, a TLS front door), otherwise `http://host:port`.
    public let address: String
    public var reach: Reach

    public init(name: String,
                host: String,
                port: Int,
                address: String,
                reach: Reach = .checking) {
        self.name = name
        self.host = host
        self.port = port
        self.address = address
        self.reach = reach
    }

    /// Stable for as long as the service is: a row is replaced, never duplicated.
    public var id: String {
        port > 0 ? "\(name)|\(host):\(port)" : "\(name)|\(host)"
    }

    /// `host:port`, the shape a person can retype.
    public var endpoint: String {
        port > 0 ? "\(host):\(port)" : host
    }

    /// The health line under the name. Short declaratives: what was asked, and what came back.
    public var statusLine: String {
        switch reach {
        case .checking:
            return "Checking /v1/health…"
        case .answering(let health):
            if let version = health.protocolVersion {
                return "Answers /v1/health · protocol \(version)"
            }
            return "Answers /v1/health"
        case .unreachable(let why):
            return why
        }
    }

    /// Whether the advertised address is plain HTTP to somewhere other than this machine.
    ///
    /// The pairing path refuses that shape on purpose (`PairingAddress`, `PairedHost`): the ticket
    /// and every frame after it are a credential, so plaintext is loopback only. The row says so
    /// before a tap, instead of letting a pairing fail later with a socket error.
    public var needsSecureAddress: Bool {
        guard let components = URLComponents(string: address),
              (components.scheme ?? "").lowercased() == "http" else { return false }
        return !LoopbackHost.isLoopback(components.host)
    }
}

/// Finds Dunebot servers advertised on the local network.
///
/// Two service types are browsed, because a daemon may advertise either:
///
/// * `_dunebot._tcp.` — Dunebot's own type. Any service of this type is a candidate.
/// * `_http._tcp.` — every plain web server on the network. Only one whose TXT record carries the
///   `dunebot` marker is added, and only names that look like the product are resolved at all, so a
///   house full of printers is not resolved one by one.
///
/// The class is `@MainActor` because `NetServiceBrowser` delivers its delegate callbacks on the run
/// loop it was scheduled on, and this one is scheduled on the main run loop. Everything that writes
/// published state therefore happens on the main actor, and the one slow thing — the `/v1/health`
/// probe — is awaited inside a `Task` instead of being waited on (`DispatchSemaphore`, `Thread.sleep`
/// and a background `DispatchQueue` are deliberately absent; `Tests/test_connect_server_ui.py` guards
/// that).
///
/// Nothing is stored. `stop()` forgets every row, and pairing is a different verb on a different
/// object.
@MainActor
public final class DunebotServerBrowser: NSObject, ObservableObject {
    /// Dunebot's own Bonjour type. A daemon that advertises it needs no TXT marker to be listed.
    public static let serviceType = "_dunebot._tcp."
    /// The generic web type, for a daemon that only advertises what it is: an HTTP server.
    public static let webServiceType = "_http._tcp."
    /// The TXT key that makes an `_http._tcp.` service a Dunebot server.
    public static let txtMarker = "dunebot"
    /// The TXT key carrying the address a client should pair with, when the advertised port is not
    /// the one a person can reach (a tailnet front door, a TLS terminator).
    public static let txtAddressKey = "url"

    /// Every candidate, health-checked as it arrives. Sorted by name, one row per service.
    @Published public private(set) var servers: [DiscoveredServer] = []
    @Published public private(set) var isSearching = false
    /// One sentence about discovery itself, when there is something to say: nothing advertised, or
    /// a search that could not run. The list prints it under itself, and the form is still there.
    @Published public private(set) var note: String?

    private var browsers: [NetServiceBrowser] = []
    private var resolving: [String: NetService] = [:]
    private var probing: [String: Task<Void, Never>] = [:]

    public override init() {
        super.init()
    }

    // MARK: Browsing

    /// Begin browsing. Idempotent: a second appearance of the settings tab does not mount a second
    /// search.
    public func start() {
        guard browsers.isEmpty else { return }
        note = nil
        isSearching = true
        for type in [Self.serviceType, Self.webServiceType] {
            let browser = NetServiceBrowser()
            browser.delegate = self
            browser.searchForServices(ofType: type, inDomain: "local.")
            browsers.append(browser)
        }
    }

    /// Stop browsing and forget every row. Called when the surface goes away, so a settings tab left
    /// open for an afternoon is not resolving the network behind the owner's back.
    public func stop() {
        for browser in browsers { browser.stop() }
        browsers.removeAll()
        for service in resolving.values { service.stop() }
        resolving.removeAll()
        for task in probing.values { task.cancel() }
        probing.removeAll()
        servers = []
        isSearching = false
    }

    /// Ask one row again — the answer a server that just started deserves.
    public func refresh(_ server: DiscoveredServer) {
        guard let base = URL(string: server.address) else { return }
        apply(.checking, to: server.id)
        probe(server.id, base: base)
    }

    // MARK: Rows

    private static func key(for service: NetService) -> String {
        "\(service.name)|\(service.type)|\(service.domain)"
    }

    private static func host(_ raw: String?) -> String {
        var name = raw ?? ""
        while name.hasSuffix(".") { name.removeLast() }
        return name
    }

    private static func text(of service: NetService) -> [String: String] {
        guard let data = service.txtRecordData() else { return [:] }
        return NetService.dictionary(fromTXTRecord: data).reduce(into: [:]) { into, pair in
            if let value = String(data: pair.value, encoding: .utf8) { into[pair.key] = value }
        }
    }

    private func apply(_ reach: DiscoveredServer.Reach, to id: String) {
        var rows = servers
        guard let index = rows.firstIndex(where: { $0.id == id }) else { return }
        rows[index].reach = reach
        servers = rows
    }

    private func insert(_ server: DiscoveredServer) {
        var rows = servers.filter { $0.id != server.id }
        rows.append(server)
        rows.sort { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        servers = rows
    }

    /// Probe one row. The task inherits the main actor, so the row is written where it is read; the
    /// request itself is awaited, never blocked on.
    private func probe(_ id: String, base: URL) {
        probing[id]?.cancel()
        probing[id] = Task { [weak self] in
            let answer = await DunebotHealth.probe(base)
            guard let self, !Task.isCancelled else { return }
            switch answer {
            case .answering(let health):
                self.apply(.answering(health), to: id)
            case .unreachable(let why):
                self.apply(.unreachable(why), to: id)
            }
            self.probing[id] = nil
        }
    }

    private func remove(name: String) {
        let prefix = "\(name)|"
        servers = servers.filter { !$0.id.hasPrefix(prefix) }
        let dead = probing.keys.filter { $0.hasPrefix(prefix) }
        for id in dead {
            probing[id]?.cancel()
            probing[id] = nil
        }
    }
}

// MARK: - NetServiceBrowserDelegate

extension DunebotServerBrowser: NetServiceBrowserDelegate {
    public func netServiceBrowserWillSearch(_ browser: NetServiceBrowser) {
        isSearching = true
    }

    public func netServiceBrowserDidStopSearch(_ browser: NetServiceBrowser) {
        isSearching = false
    }

    public func netServiceBrowser(_ browser: NetServiceBrowser,
                                  didNotSearch errorDict: [String: NSNumber]) {
        isSearching = false
        let code = errorDict[NetService.errorCode]?.intValue
        ClientLog.note("bonjour search stopped (code \(code.map { String($0) } ?? "none"))",
                       level: .info,
                       category: "discovery")
        note = "This network does not answer a Bonjour search. Add a server by address instead."
    }

    public func netServiceBrowser(_ browser: NetServiceBrowser,
                                  didFind service: NetService,
                                  moreComing: Bool) {
        // `_http._tcp.` is every web server on the network. Resolving each one costs a round trip,
        // so only a name that says the product is resolved; the TXT marker then decides.
        if service.type == Self.webServiceType {
            let name = service.name.lowercased()
            guard name.contains(Self.txtMarker) || name.contains("duned") else { return }
        }
        let key = Self.key(for: service)
        guard resolving[key] == nil else { return }
        service.delegate = self
        resolving[key] = service
        service.resolve(withTimeout: 4)
    }

    public func netServiceBrowser(_ browser: NetServiceBrowser,
                                  didRemove service: NetService,
                                  moreComing: Bool) {
        let key = Self.key(for: service)
        resolving[key]?.stop()
        resolving[key] = nil
        remove(name: service.name)
    }
}

// MARK: - NetServiceDelegate

extension DunebotServerBrowser: NetServiceDelegate {
    public func netServiceDidResolveAddress(_ sender: NetService) {
        let key = Self.key(for: sender)
        resolving[key] = nil
        let text = Self.text(of: sender)

        // A generic web service is only ours when its own TXT record says so. The marker's value is
        // the product name; an empty value still counts, because presence is the claim.
        if sender.type == Self.webServiceType, text[Self.txtMarker] == nil {
            return
        }

        let host = Self.host(sender.hostName)
        guard !host.isEmpty else {
            note = "A server advertised on this network did not resolve to an address."
            return
        }

        // The advertised `url=` wins: a tailnet name or a TLS front door is the address a client can
        // actually pair with, and it is the one the daemon's own documentation tells it to publish.
        let advertised = text[Self.txtAddressKey].flatMap { $0.isEmpty ? nil : $0 }
        let address = advertised ?? (sender.port > 0 ? "http://\(host):\(sender.port)" : "http://\(host)")

        let server = DiscoveredServer(name: sender.name,
                                      host: host,
                                      port: sender.port,
                                      address: address)
        insert(server)
        if let base = URL(string: address) {
            probe(server.id, base: base)
        } else {
            apply(.unreachable("That server's address cannot be read."), to: server.id)
        }
        note = nil
    }

    public func netService(_ sender: NetService, didNotResolve errorDict: [String: NSNumber]) {
        resolving[Self.key(for: sender)] = nil
        note = "A server advertised on this network did not answer the lookup. Add it by address instead."
    }
}
