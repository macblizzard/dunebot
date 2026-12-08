import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Setting up a host and connecting to it: the steps a fresh install shows, and the steps
/// Settings → Connection repeats when the owner adds another host.
///
/// The iPhone walks both: it has nowhere to put a host, so the first thing it needs is the
/// instructions that produce one, and only then the address, the username and the password. The Mac
/// opens on the connect step alone, because **This Mac** installs the host from the app — the
/// shared flow still describes both steps so the phone can drive its two pages from one value.
///
/// There is no third case and no third door. A pairing code was the old first contact and is not
/// one any more: what a fresh install needs is a host that exists and an account on it.
///
/// This type is the state machine only — no view, no network, no stored property — so both shells
/// can drive their own screens off one answer to "which step is this?".
public enum OnboardingStep: String, Sendable, Equatable, CaseIterable {
    /// Tell the owner how to install the host and create the first account.
    case setUpHost
    /// Collect the address, the username and the password, and connect.
    case connect

    /// The heading on the screen.
    public var title: String {
        switch self {
        case .setUpHost: return "Set up your host"
        case .connect: return "Connect"
        }
    }

    /// The one line under the heading.
    public var subtitle: String {
        switch self {
        case .setUpHost:
            return "Run the Dunebot host on a machine you own. It asks you to create the first username and password — that account is what this app signs in with."
        case .connect:
            return "Enter the host's address and the account you created on it. Nothing is stored until the host answers."
        }
    }
}

/// Which step is on screen, and the two moves between them.
///
/// Kept as a value with mutating transitions so a preview, a test or a Settings sheet can walk the
/// phone's flow without a view, and so "Continue to connect" and "Back" are the same two functions there.
public struct OnboardingFlow: Equatable, Sendable {

    public private(set) var step: OnboardingStep

    /// Whether this run is only the connect step — Settings → Connection → **Add a host**. The host
    /// is already installed in that case; repeating the installation instructions there would be
    /// the app telling the owner something they just did.
    public let connectsOnly: Bool

    public init(step: OnboardingStep = .setUpHost, connectsOnly: Bool = false) {
        self.step = step
        self.connectsOnly = connectsOnly
    }

    /// A fresh install on the phone: step one, then step two. The Mac ignores the step and opens on
    /// the connect screen, because **This Mac** installs the host from the app.
    public static var freshInstall: OnboardingFlow { OnboardingFlow() }

    /// Adding a second host later: step two only.
    public static var anotherHost: OnboardingFlow {
        OnboardingFlow(step: .connect, connectsOnly: true)
    }

    /// Move from the host instructions to the connection form; this does not verify the host.
    public mutating func setupDone() {
        step = .connect
    }

    /// **Back** — second step only, and never available when this run *is* the second step.
    public mutating func back() {
        guard canGoBack else { return }
        step = .setUpHost
    }

    /// Whether a Back control belongs on screen. False on step one (there is nowhere behind it) and
    /// false when the run started at the connect step.
    public var canGoBack: Bool { step == .connect && !connectsOnly }

    /// Whether this is the phone's installation page — the one with the host instructions.
    public var showsInstallInstructions: Bool { step == .setUpHost }

    /// Whether this is the form — the one with the address field and **Connect**.
    public var showsConnectForm: Bool { step == .connect }
}

/// The words the phone's installation page puts on screen, and the strings its **Copy** buttons put
/// on the clipboard. The Mac reuses the command only for a host that runs on another machine.
///
/// One home for the commands, so the Mac and the phone cannot tell the owner two different stories
/// about how the host is installed, and so a test can read exactly what will be pasted.
public enum OnboardingGuide {

    /// The one command that runs a container host.
    ///
    /// Clones the repository and starts `deploy/docker/compose.yaml`, whose image is published, so
    /// this works on a machine with Docker and nothing else. No code is minted and nothing is
    /// printed to paste back: the host serves its own setup page.
    public static let composeCommand =
        "git clone https://github.com/macblizzard/dunebot && cd dunebot/deploy/docker && docker compose up -d"

    /// Where the host asks for the first username and password.
    ///
    /// A path, not an origin: it is opened on the same address the second step will take. The host
    /// shows this page only while it has no user at all — on a host that has one, it is a 404 and
    /// the account already exists.
    public static let setupPath = "/setup"

    /// The same path on the address a container publishes by default, which is the one a person
    /// installing the host on the machine in front of them can open immediately.
    public static let setupURL = "http://127.0.0.1:8788/setup"

    /// Step one's first paragraph, above the command.
    public static let installExplainer =
        "The host is one container. Run this on the machine that will keep your bots (Docker is the only requirement):"

    /// What happens the first time the host is opened.
    public static let firstOpenNote =
        "Then open the host in a browser at the address you will type on the next screen, plus `/setup`. With no user yet, the host shows that page and asks you to create the first username and password. Use those on the next screen."

    /// The same fact for a screen that is not a numbered next step: the address is already on it.
    public static let remoteSetupNote =
        "Open the host in a browser at its address, plus `/setup`. With no user yet, it asks for the first username and password — create them there, then sign in here."

    /// The tailnet option, in one line — the spec's own wording, and the whole of what the app says
    /// about it. The sidecar is optional; a host on the LAN works without it.
    public static let tailnetNote =
        "On your own network, LAN access works but uses unencrypted HTTP. Do not use it over untrusted Wi-Fi. For access from elsewhere, add the `tailscale` compose profile and use its HTTPS address."

    /// The honest limit of the second step, under the form.
    public static let reachabilityNote =
        "The address has to be reachable from this device: a LAN address works on your own network, and a tailnet address needs Tailscale running on this device too."

    /// The setup page for an origin the owner has typed, for a link beside the address field.
    public static func setupURL(for origin: URL) -> URL? {
        guard var components = URLComponents(url: origin, resolvingAgainstBaseURL: false) else { return nil }
        components.path = setupPath
        components.query = nil
        components.fragment = nil
        return components.url
    }
}

/// "Is what answered at that address a Dunebot host?"
///
/// `GET /v1/health` is the one route that needs no bearer, and `duned` answers
/// `{"status":"ok","protocol_version":N,"ws":true}`. So a 2xx that decodes is a Dunebot host, and
/// anything else — a proxy page, a router's admin screen, a captive portal, a 404 from some other
/// service — is not, and saying "the host refused the sign-in" about it would send the owner
/// looking at a password that was never the problem.
///
/// Checked before the password is sent, so a typo in the address never travels with a credential.
public struct HostProbe: Sendable {

    public enum Failure: Error, Sendable, Equatable, LocalizedError {
        /// Nothing answered at all: no DNS, no route, nothing listening.
        case unreachable(String)
        /// Something answered, but it is not a Dunebot host.
        case notDunebot(status: Int?)

        public var errorDescription: String? {
            switch self {
            case .unreachable(let why):
                return "Could not reach that address (\(why)). Check the host is running and that this device is on the same network — or the same tailnet."
            case .notDunebot(let status):
                if let status {
                    return "That address answers, but it is not a Dunebot host: `/v1/health` answered \(status), and a Dunebot host answers 200 there."
                }
                return "That address answers, but it is not a Dunebot host: `/v1/health` answered with something this app does not recognise."
            }
        }
    }

    /// The host's protocol version, read out of the health answer.
    public struct Answer: Sendable, Equatable {
        public let protocolVersion: Int?
        public init(protocolVersion: Int?) { self.protocolVersion = protocolVersion }
    }

    public let origin: URL
    public let session: URLSession

    public init(origin: URL, session: URLSession = .shared) {
        self.origin = origin
        self.session = session
    }

    /// One unauthenticated GET. Throws `Failure` with the sentence to show.
    public func check(timeout: TimeInterval = 8) async throws -> Answer {
        var request = URLRequest(url: origin.appendingPathComponent("v1/health"))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")

        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw Failure.unreachable(error.localizedDescription)
        }
        guard let http = response as? HTTPURLResponse else {
            throw Failure.notDunebot(status: nil)
        }
        guard (200..<300).contains(http.statusCode) else {
            throw Failure.notDunebot(status: http.statusCode)
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw Failure.notDunebot(status: http.statusCode)
        }
        // `status` is the field `duned` has always answered. A health page that is JSON but not
        // this is somebody else's.
        let status = (object["status"] as? String)?.lowercased()
        guard status == "ok" else {
            throw Failure.notDunebot(status: http.statusCode)
        }
        return Answer(protocolVersion: object["protocol_version"] as? Int)
    }
}
