import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// MARK: - Models

/// `GET /v1/desktop` — what the host has, and the one command that changes it.
///
/// Two questions that look alike and are not, which is why they share an answer. `botComputer` asks
/// whether the *image* carries a screen at all — Xvfb, x11vnc and Chromium are installed by the
/// container, not by a bot, so a host either has them or never will until the image changes.
/// `agentDesktop` asks whether the accessibility sidecar is wired, which is the difference between
/// a bot that clicks at coordinates and one that presses a real button by name.
///
/// `commands` is the host's, verbatim. The app can tell a person what to type on the host; it
/// cannot run it, and it must not paraphrase it — a command with one word changed is a command that
/// fails in a way nobody can see from here.
public struct DesktopReport: Decodable, Sendable, Equatable {

    /// What the shipping image carries. Any component absent is named by the pane, because "not
    /// installed" alone sends a person looking for the wrong fix.
    public struct BotComputer: Decodable, Sendable, Equatable {
        /// False when the host runs an image older than the one that began shipping a screen.
        public let installed: Bool
        public let chromium: Bool
        public let x11vnc: Bool
        public let xvfb: Bool

        public init(installed: Bool, chromium: Bool, x11vnc: Bool, xvfb: Bool) {
            self.installed = installed
            self.chromium = chromium
            self.x11vnc = x11vnc
            self.xvfb = xvfb
        }

        private enum CodingKeys: String, CodingKey {
            case installed, chromium, x11vnc, xvfb
        }

        /// Absent reads as *not there*: a host that did not say a component is installed has not
        /// promised it, and a screen drawn over a promise nobody made is the failure to avoid.
        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            installed = try container.decodeIfPresent(Bool.self, forKey: .installed) ?? false
            chromium = try container.decodeIfPresent(Bool.self, forKey: .chromium) ?? false
            x11vnc = try container.decodeIfPresent(Bool.self, forKey: .x11vnc) ?? false
            xvfb = try container.decodeIfPresent(Bool.self, forKey: .xvfb) ?? false
        }

        /// The components this image does **not** carry, in the order a person would look for them.
        /// Empty on a complete image, which is what the pane draws as a plain "Installed".
        public var missingComponents: [String] {
            var missing: [String] = []
            if !xvfb { missing.append("Xvfb") }
            if !x11vnc { missing.append("x11vnc") }
            if !chromium { missing.append("Chromium") }
            return missing
        }
    }

    /// The accessibility sidecar. `enabled` is the whole answer; `address` is where it listens when
    /// it is wired, and `nil` when it is not — which is why the pane shows the address only once
    /// there is one.
    public struct AgentDesktop: Decodable, Sendable, Equatable {
        public let enabled: Bool
        public let address: String?

        public init(enabled: Bool, address: String? = nil) {
            self.enabled = enabled
            self.address = address
        }

        private enum CodingKeys: String, CodingKey {
            case enabled, address
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            enabled = try container.decodeIfPresent(Bool.self, forKey: .enabled) ?? false
            let address = try container.decodeIfPresent(String.self, forKey: .address)
            // An empty address is the same as none: the pane prints it in monospace, and a blank
            // line there reads as a rendering fault rather than as "not wired".
            self.address = (address?.isEmpty ?? true) ? nil : address
        }
    }

    /// The installer's own lines. Empty strings rather than `nil` so a partial answer still draws
    /// the pane: the rows are readable without a command, and the command block says the host sent
    /// none instead of copying nothing to the clipboard.
    public struct Commands: Decodable, Sendable, Equatable {
        public let add: String
        public let remove: String
        public let upgrade: String

        public init(add: String, remove: String, upgrade: String) {
            self.add = add
            self.remove = remove
            self.upgrade = upgrade
        }

        private enum CodingKeys: String, CodingKey {
            case add, remove, upgrade
        }

        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            add = try container.decodeIfPresent(String.self, forKey: .add) ?? ""
            remove = try container.decodeIfPresent(String.self, forKey: .remove) ?? ""
            upgrade = try container.decodeIfPresent(String.self, forKey: .upgrade) ?? ""
        }
    }

    public let botComputer: BotComputer
    public let agentDesktop: AgentDesktop
    public let commands: Commands

    public init(botComputer: BotComputer, agentDesktop: AgentDesktop, commands: Commands) {
        self.botComputer = botComputer
        self.agentDesktop = agentDesktop
        self.commands = commands
    }

    private enum CodingKeys: String, CodingKey {
        case botComputer, agentDesktop, commands
    }

    /// A partial answer still draws. Each of the three is read on its own, so a host that adds a
    /// key later (or a proxy that drops one) leaves a readable pane rather than a failure over the
    /// rows it *did* answer — but an answer with none of the three is not a desktop report at all,
    /// and says so instead of drawing "not in this image" over a host that never spoke.
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        guard container.contains(.botComputer) || container.contains(.agentDesktop)
                || container.contains(.commands) else {
            throw DesktopReportError.malformedResponse
        }
        botComputer = try container.decodeIfPresent(BotComputer.self, forKey: .botComputer)
            ?? BotComputer(installed: false, chromium: false, x11vnc: false, xvfb: false)
        agentDesktop = try container.decodeIfPresent(AgentDesktop.self, forKey: .agentDesktop)
            ?? AgentDesktop(enabled: false)
        commands = try container.decodeIfPresent(Commands.self, forKey: .commands)
            ?? Commands(add: "", remove: "", upgrade: "")
    }

    /// The command for the state the host is *not* in — the one a person would type to change it.
    ///
    /// Derived rather than sent, because the host would then have to decide which of its three
    /// lines the app is showing, and the pane already knows: what is on gets taken off.
    public var flipCommand: String {
        agentDesktop.enabled ? commands.remove : commands.add
    }
}

// MARK: - Errors

/// Why `GET /v1/desktop` could not be read. One sentence per case, in the same shape as
/// `BotComputerError`, because the pane prints whichever one it gets and the person is looking at
/// a settings row, not a status code.
public enum DesktopReportError: Error, Equatable, LocalizedError {
    case notHTTP
    case rejected(status: Int, detail: String?)
    case malformedResponse

    public var errorDescription: String? {
        switch self {
        case .notHTTP:
            return "the host's desktop answer was not HTTP"
        case .rejected(let status, let detail):
            if let detail, !detail.isEmpty { return "the host refused the desktop report (\(status)): \(detail)" }
            return "the host refused the desktop report (\(status))"
        case .malformedResponse:
            return "the host's desktop answer was not readable"
        }
    }
}

// MARK: - Client

/// The settings half of the bridge: one read of `GET /v1/desktop`.
///
/// Built like its neighbours (`BotComputerClient`, `HostUpdateClient`): the caller resolves *where*
/// the host is and *which* access token to present at request time, so a re-pair or a 300-second
/// token refresh is never served from a stale copy. The route is device-authenticated exactly like
/// `/v1/bots`, and there is nothing to cache — the answer is a snapshot of the host's own state,
/// which changes when someone runs a command on the host.
public struct DesktopReportClient: Sendable {
    public typealias Endpoint = @Sendable () async throws -> (baseURL: URL, bearer: String)

    private let endpoint: Endpoint
    private let session: URLSession

    public init(endpoint: @escaping Endpoint, session: URLSession = .shared) {
        self.endpoint = endpoint
        self.session = session
    }

    public func get() async throws -> DesktopReport {
        let endpoint = try await endpoint()          // one token, one request
        // `appendingPathComponent` on the base the host gave: the same join `BotComputerClient`
        // uses, so a base with or without its trailing slash lands on one path.
        let url = endpoint.baseURL.appendingPathComponent("v1/desktop")
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        // A settings read, not a turn: short enough that a host which is not there leaves the row
        // in its error state instead of a spinner nobody can end.
        request.timeoutInterval = 12
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw DesktopReportError.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw DesktopReportError.rejected(status: http.statusCode, detail: Self.detail(from: data))
        }
        do {
            return try JSONDecoder().decode(DesktopReport.self, from: data)
        } catch {
            throw DesktopReportError.malformedResponse
        }
    }

    /// The host's own sentence, when it sent one. `detail` is the daemon's spelling; `error.message`
    /// and a bare `message` are tolerated because two other routes in this tree answer that way and
    /// the pane should print what the host said either way.
    private static func detail(from data: Data) -> String? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        if let detail = object["detail"] as? String { return detail }
        if let error = object["error"] as? [String: Any] {
            return (error["message"] as? String) ?? (error["detail"] as? String)
        }
        return object["message"] as? String
    }
}
