import Combine
import CryptoKit
import Darwin
import DuneKit
import Foundation

/// The Dunebot host, installed and run **on this Mac** — the "This Mac" half of the sign-in choice.
///
/// The host is one signed-off release binary and a state directory. On Linux `setup/install.sh`
/// puts them under `/opt/dune` and writes a systemd unit; this does the same job for a Mac without
/// an administrator:
///
/// * the binary comes from the newest `duned-v*` release of the public mirror, and its `SHA256SUMS`
///   entry is the trust anchor — a download that does not match is deleted and nothing is installed
///   (the same rule `setup/install.sh` and `duned`'s own updater follow);
/// * the state lives under `~/Library/Application Support/Dunebot/Host`, so "uninstall" is the
///   owner deleting a folder;
/// * the unit is a per-user LaunchAgent (`~/Library/LaunchAgents/dev.dunebot.host.plist`), loaded
///   with `launchctl bootstrap gui/<uid>`, so the host comes back at login and survives a crashed
///   process without a terminal.
///
/// What it never does: `sudo`, write outside the home folder, or start a host before the owner
/// presses the button. The app shows the press; this performs it.
///
/// The host listens on loopback only (`127.0.0.1:8788`). Other devices reach it when the owner
/// publishes it with `tailscale serve`, exactly as on a Linux host — that is a separate decision
/// from installing it here.
@MainActor
final class LocalHostInstaller: ObservableObject {

    /// What the press is doing. The words are the ones on screen, so the app and the log agree.
    enum Step: String, Equatable {
        case findingRelease
        case downloading
        case verifying
        case installing
        case starting

        var words: String {
            switch self {
            case .findingRelease: return "Finding the newest host build…"
            case .downloading: return "Downloading the host (about 23 MB)…"
            case .verifying: return "Checking the download…"
            case .installing: return "Installing the host…"
            case .starting: return "Starting the host…"
            }
        }
    }

    enum Phase: Equatable {
        case unknown
        /// No host here. The associated value is the sentence from a failed attempt, if any.
        case absent(String?)
        case installing(Step)
        /// A host binary is here but nothing answers on its port.
        case stopped(String?)
        case running(version: String?)
    }

    @Published private(set) var phase: Phase = .unknown

    /// The address every local sign-in and every probe uses: the host's default loopback port.
    static let address = "127.0.0.1:8788"
    static let origin = URL(string: "http://127.0.0.1:8788")!

    private static let label = "dev.dunebot.host"
    private static let releases =
        "https://api.github.com/repos/macblizzard/dunebot-releases/releases?per_page=40"

    /// The asset name the release workflow publishes for this Mac, or nil on a platform with none.
    static var assetName: String? {
        #if arch(arm64)
        return "duned-darwin-arm64"
        #elseif arch(x86_64)
        return "duned-darwin-x86_64"
        #else
        return nil
        #endif
    }

    var isRunning: Bool {
        if case .running = phase { return true }
        return false
    }

    var isBusy: Bool {
        if case .installing = phase { return true }
        return false
    }

    /// The failure sentence, or nil while everything is fine.
    var failureMessage: String? {
        switch phase {
        case .absent(let message), .stopped(let message):
            return message
        case .unknown, .installing, .running:
            return nil
        }
    }

    // MARK: - Where things live

    private var supportDirectory: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Dunebot/Host", isDirectory: true)
    }

    private var binaryURL: URL {
        supportDirectory.appendingPathComponent("bin/duned")
    }

    private var stateDirectory: URL {
        supportDirectory.appendingPathComponent("state", isDirectory: true)
    }

    private var logURL: URL {
        stateDirectory.appendingPathComponent("duned.log")
    }

    private var launchAgentURL: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/LaunchAgents/\(Self.label).plist")
    }

    private var domainLabel: String { "gui/\(getuid())/\(Self.label)" }

    private let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 30
        configuration.timeoutIntervalForResource = 180
        return URLSession(configuration: configuration)
    }()

    private struct CouldNot: LocalizedError {
        let sentence: String
        var errorDescription: String? { sentence }
    }

    // MARK: - Reading the current state

    /// What is here now: answering, installed but stopped, or absent.
    ///
    /// A health answer is the only proof a host is running — the binary on disk and a loaded agent
    /// both survive a crash — so "running" is never inferred from a file.
    func refresh() async {
        guard !isBusy else { return }
        if (try? await HostProbe(origin: Self.origin).check(timeout: 2)) != nil {
            phase = .running(version: installedVersion())
        } else if FileManager.default.isExecutableFile(atPath: binaryURL.path) {
            phase = .stopped(nil)
        } else {
            phase = .absent(nil)
        }
    }

    // MARK: - Install, on a press

    /// Download, verify, install and start. Re-running it is an upgrade: the agent is kicked, not
    /// duplicated, and the state directory is left alone.
    func install() async {
        guard !isBusy else { return }
        let hadBinary = FileManager.default.isExecutableFile(atPath: binaryURL.path)
        do {
            try makeDirectories()

            phase = .installing(.findingRelease)
            let release = try await newestRelease()

            phase = .installing(.downloading)
            let staged = supportDirectory.appendingPathComponent("duned.download")
            try await download(release.assetURL, to: staged)
            let sums = supportDirectory.appendingPathComponent("SHA256SUMS.download")
            try await download(release.sumsURL, to: sums)

            phase = .installing(.verifying)
            let expected = try expectedDigest(in: sums, for: release.assetName)
            let actual = try digest(of: staged)
            guard actual == expected else {
                try? FileManager.default.removeItem(at: staged)
                throw CouldNot(sentence:
                    "The download does not match the published checksum, so nothing was installed. "
                    + "Try again — a mirror or a proxy changed the file.")
            }

            phase = .installing(.installing)
            try installBinary(from: staged)
            try? FileManager.default.removeItem(at: sums)
            try writeLaunchAgent()

            phase = .installing(.starting)
            try loadAgent()
            guard await waitUntilAnswering() else {
                // Keep launchd from restarting a host that cannot bind in a tight loop; the log
                // names the reason (a port already held, a missing display, a bad state directory).
                try? run("/bin/launchctl", ["bootout", domainLabel])
                throw CouldNot(sentence:
                    "The host was installed but did not answer at \(Self.address). "
                    + "Its log is at \(logURL.path).")
            }
            phase = .running(version: installedVersion())
            ClientLog.note("installed host \(release.tag) on this Mac", category: "host")
        } catch {
            try? FileManager.default.removeItem(at: supportDirectory
                .appendingPathComponent("duned.download"))
            try? FileManager.default.removeItem(at: supportDirectory
                .appendingPathComponent("SHA256SUMS.download"))
            let sentence = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
            phase = hadBinary ? .stopped(sentence) : .absent(sentence)
        }
    }

    /// Start a host whose binary is already here (a stopped agent, or a launchd reload after login).
    func start() async {
        guard !isBusy, FileManager.default.isExecutableFile(atPath: binaryURL.path) else { return }
        do {
            phase = .installing(.starting)
            try makeDirectories()
            try writeLaunchAgent()
            try loadAgent()
            guard await waitUntilAnswering() else {
                try? run("/bin/launchctl", ["bootout", domainLabel])
                throw CouldNot(sentence:
                    "The host did not answer at \(Self.address). Its log is at \(logURL.path).")
            }
            phase = .running(version: installedVersion())
        } catch {
            let sentence = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
            phase = .stopped(sentence)
        }
    }

    // MARK: - One release

    private struct Release {
        let tag: String
        let assetName: String
        let assetURL: URL
        let sumsURL: URL
    }

    /// The newest release that carries a host binary for this Mac.
    ///
    /// `releases/latest` is the newest release of *anything*, and an app release has no host asset
    /// — the daemon's own updater walks the list for the same reason (`duned/src/update.rs`). A
    /// release without both the binary and its `SHA256SUMS` is skipped, not half-installed.
    private func newestRelease() async throws -> Release {
        guard let assetName = Self.assetName else {
            throw CouldNot(sentence: "This Mac's processor has no published host build.")
        }
        var request = URLRequest(url: URL(string: Self.releases)!)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.timeoutInterval = 15
        let data: Data
        do {
            (data, _) = try await session.data(for: request)
        } catch {
            throw CouldNot(sentence:
                "Could not reach GitHub for the host download (\(error.localizedDescription)). "
                + "Check this Mac's connection and try again.")
        }
        guard let list = try? JSONSerialization.jsonObject(with: data) as? [[String: Any]] else {
            throw CouldNot(sentence: "GitHub answered with something this app cannot read.")
        }
        for release in list {
            guard let tag = release["tag_name"] as? String, tag.hasPrefix("duned-v") else { continue }
            let assets = release["assets"] as? [[String: Any]] ?? []
            var urls: [String: URL] = [:]
            for asset in assets {
                guard let name = asset["name"] as? String,
                      let raw = asset["browser_download_url"] as? String,
                      let url = URL(string: raw) else { continue }
                urls[name] = url
            }
            guard let binary = urls[assetName], let sums = urls["SHA256SUMS"] else { continue }
            return Release(tag: tag, assetName: assetName, assetURL: binary, sumsURL: sums)
        }
        throw CouldNot(sentence: "No published host build was found for this Mac.")
    }

    private func download(_ url: URL, to destination: URL) async throws {
        let temporary: URL
        let response: URLResponse
        do {
            (temporary, response) = try await session.download(from: url)
        } catch {
            throw CouldNot(sentence:
                "Could not download the host (\(error.localizedDescription)). "
                + "Check this Mac's connection and try again.")
        }
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            throw CouldNot(sentence: "The host download was refused by the server.")
        }
        try? FileManager.default.removeItem(at: destination)
        try FileManager.default.moveItem(at: temporary, to: destination)
    }

    /// The digest `SHA256SUMS` records for one file, or a refusal: an unlisted asset has no trust
    /// anchor and is not installed.
    private func expectedDigest(in sums: URL, for name: String) throws -> String {
        guard let text = try? String(contentsOf: sums, encoding: .utf8) else {
            throw CouldNot(sentence: "The release's checksum file could not be read.")
        }
        for line in text.split(separator: "\n") {
            let parts = line.split(separator: " ", omittingEmptySubsequences: true)
            guard parts.count >= 2 else { continue }
            var listed = String(parts[1])
            if listed.hasPrefix("*") { listed.removeFirst() }
            if listed == name { return String(parts[0]).lowercased() }
        }
        throw CouldNot(sentence: "The release does not publish a checksum for \(name), so nothing was installed.")
    }

    /// SHA-256 of a file, read in chunks — a 23 MB asset does not need to become one `Data`.
    private func digest(of url: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        var hasher = SHA256()
        while true {
            let chunk = try handle.read(upToCount: 1 << 20) ?? Data()
            if chunk.isEmpty { break }
            hasher.update(data: chunk)
        }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    private func installBinary(from staged: URL) throws {
        let bin = binaryURL
        try FileManager.default.createDirectory(at: bin.deletingLastPathComponent(),
                                                withIntermediateDirectories: true)
        // Replacing a running binary is a rename on APFS: the old inode stays alive until launchd
        // restarts the process, which is what `kickstart` below does.
        if FileManager.default.fileExists(atPath: bin.path) {
            try FileManager.default.removeItem(at: bin)
        }
        try FileManager.default.moveItem(at: staged, to: bin)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: bin.path)
    }

    // MARK: - The LaunchAgent

    private func makeDirectories() throws {
        let states = stateDirectory
        try FileManager.default.createDirectory(at: binaryURL.deletingLastPathComponent(),
                                                withIntermediateDirectories: true)
        if !FileManager.default.fileExists(atPath: states.path) {
            try FileManager.default.createDirectory(at: states, withIntermediateDirectories: true)
        }
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: states.path)
        try FileManager.default.createDirectory(at: launchAgentURL.deletingLastPathComponent(),
                                                withIntermediateDirectories: true)
    }

    /// The unit, written where launchd's user domain reads it.
    private func writeLaunchAgent() throws {
        let state = stateDirectory.path
        let plist = """
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0">
        <dict>
          <key>Label</key><string>\(Self.label)</string>
          <key>ProgramArguments</key>
          <array><string>\(xml(binaryURL.path))</string></array>
          <key>EnvironmentVariables</key>
          <dict>
            <key>DUNE_HOME</key><string>\(xml(state))</string>
            <key>DUNED_PORT</key><string>8788</string>
            <key>DUNED_BROWSER_PORT</key><string>8790</string>
            <key>DUNED_PUBLIC_HOST</key><string>localhost</string>
          </dict>
          <key>RunAtLoad</key><true/>
          <key>KeepAlive</key><true/>
          <key>ThrottleInterval</key><integer>10</integer>
          <key>ProcessType</key><string>Background</string>
          <key>StandardOutPath</key><string>\(xml(logURL.path))</string>
          <key>StandardErrorPath</key><string>\(xml(logURL.path))</string>
        </dict>
        </plist>

        """
        try plist.write(to: launchAgentURL, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o644],
                                              ofItemAtPath: launchAgentURL.path)
    }

    private func xml(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
    }

    /// Load the agent into this login's domain, or kick it if it is already loaded. Both are the
    /// user-level equivalent of `systemctl restart`, and neither needs an administrator.
    private func loadAgent() throws {
        let domain = "gui/\(getuid())"
        if (try? run("/bin/launchctl", ["print", domainLabel])) != nil {
            _ = try? run("/bin/launchctl", ["kickstart", "-k", domainLabel])
            return
        }
        do {
            _ = try run("/bin/launchctl", ["bootstrap", domain, launchAgentURL.path])
        } catch {
            throw CouldNot(sentence:
                "macOS refused to start the host: \(error.localizedDescription)")
        }
        _ = try? run("/bin/launchctl", ["kickstart", "-k", domainLabel])
    }

    /// Ask the host until it answers. Fifteen seconds is the first boot's work: state directory,
    /// database, token, and the skill install the log shows before the listener opens.
    private func waitUntilAnswering() async -> Bool {
        for _ in 0..<60 {
            if (try? await HostProbe(origin: Self.origin).check(timeout: 1.5)) != nil {
                return true
            }
            try? await Task.sleep(nanoseconds: 250_000_000)
        }
        return false
    }

    /// `0.11.21`, read from the installed binary — not from the release we downloaded, so a rolled
    /// back or hand-replaced binary cannot lie about what is running.
    private func installedVersion() -> String? {
        guard let output = try? run(binaryURL.path, ["--version"]) else { return nil }
        let line = output.trimmingCharacters(in: .whitespacesAndNewlines)
        let prefix = "duned "
        return line.hasPrefix(prefix) ? String(line.dropFirst(prefix.count)) : line
    }

    /// One process, read to completion. The commands here are short-lived and print a line at most;
    /// they run on the main actor because the alternatives (a detached task per `launchctl` call)
    /// buy nothing and the ordering of bootstrap → kickstart matters.
    @discardableResult
    private func run(_ tool: String, _ arguments: [String]) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        let out = Pipe()
        let err = Pipe()
        process.standardOutput = out
        process.standardError = err
        do {
            try process.run()
        } catch {
            throw CouldNot(sentence: "Could not run \(tool): \(error.localizedDescription)")
        }
        process.waitUntilExit()
        let stdout = String(data: out.fileHandleForReading.readDataToEndOfFile(),
                            encoding: .utf8) ?? ""
        let stderr = String(data: err.fileHandleForReading.readDataToEndOfFile(),
                            encoding: .utf8) ?? ""
        guard process.terminationStatus == 0 else {
            let said = stderr.trimmingCharacters(in: .whitespacesAndNewlines)
            throw CouldNot(sentence: said.isEmpty
                ? "\(tool) exited \(process.terminationStatus)."
                : said)
        }
        return stdout
    }
}
