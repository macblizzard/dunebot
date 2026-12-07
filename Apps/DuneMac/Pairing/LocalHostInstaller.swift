import AppKit
import Combine
import Darwin
import DuneKit
import Foundation

/// The Dunebot host, installed and run **on this Mac** — the "This Mac" half of the sign-in choice.
///
/// **The host is one container, on every platform.** On Linux `docker compose up -d` runs
/// `ghcr.io/macblizzard/dunebot:full`; on a Mac this does the same thing with the same image, so a
/// host installed here is not a second, smaller product:
///
/// * `duned` itself, running its Linux paths;
/// * the four ACP harnesses (`opencode`, `omp`, `codex` + `codex-acp`, `dsh`) at the image's pins;
/// * the bot computer — Xvfb and x11vnc inside the container, so each bot gets the screen
///   `duned/src/display_host.rs` would give it on a Linux host;
/// * the bot browser — the Chromium that lives on that screen and is driven over CDP.
///
/// That is why this installs a container and not the bare `duned-darwin-*` binary: the binary has
/// no X server, no Chromium and no harnesses, so "install the host here" would have produced a host
/// where a bot could not see, browse or start. The container is the whole bundle, and the app is only
/// the client that signs in to it.
///
/// The one prerequisite is Docker (Docker Desktop on macOS). Nothing needs an administrator: the
/// container is this user's, named `dunebot-local`, with its state in the `dunebot-local-data`
/// volume, published on `127.0.0.1:8788` only, and restarted by Docker at login.
///
/// `DUNED_ACCOUNT_BOOTSTRAP=1` is set on this container and only this one: the port mapping makes
/// every request arrive from the Docker gateway rather than loopback, so without it the first account
/// could only be made on `/setup` in a browser. The image's own `/setup` rule is unchanged for
/// container hosts an operator runs themselves.
@MainActor
final class LocalHostInstaller: ObservableObject {

    /// What the press is doing. The words are the ones on screen, so the app and the log agree.
    enum Step: String, Equatable {
        case checkingDocker
        case pullingImage
        case starting
        case waiting

        var words: String {
            switch self {
            case .checkingDocker: return "Checking Docker…"
            case .pullingImage: return "Downloading the host image (about 1.1 GB)…"
            case .starting: return "Starting the host…"
            case .waiting: return "Waiting for the host to answer…"
            }
        }
    }

    /// One of the three ways this Mac can run Linux containers. Any of them is enough; the app
    /// installs the chosen one so the owner never has to open Terminal or a browser.
    enum Runtime: String, Equatable, CaseIterable, Identifiable {
        case dockerDesktop
        case colima
        case orbstack

        var id: String { rawValue }

        var title: String {
            switch self {
            case .dockerDesktop: return "Docker Desktop"
            case .colima: return "Colima"
            case .orbstack: return "OrbStack"
            }
        }

        var detail: String {
            switch self {
            case .dockerDesktop: return "The official app. About 575 MB; macOS asks for your password once."
            case .colima: return "Lightweight, through Homebrew. No app, no licence prompt."
            case .orbstack: return "Small and fast. Free for personal use."
            }
        }

        var symbol: String {
            switch self {
            case .dockerDesktop: return "shippingbox"
            case .colima: return "terminal"
            case .orbstack: return "bolt.horizontal.circle"
            }
        }

        /// The official download, architecture-specific. `nil` for Colima, which comes from
        /// Homebrew instead of a disk image.
        var downloadURL: URL? {
            switch self {
            case .dockerDesktop:
                return URL(string:
                    "https://desktop.docker.com/mac/main/\(LocalHostInstaller.architecture)/Docker.dmg")
            case .orbstack:
                return URL(string:
                    "https://orbstack.dev/download/stable/latest/\(LocalHostInstaller.architecture)")
            case .colima:
                return nil
            }
        }
    }

    /// What the runtime install is doing, in the order the app does it. The screen shows these
    /// words, so a download that takes minutes does not look like a hang.
    enum RuntimeStep: String, Equatable {
        case downloading
        case installing
        case starting
        case waiting

        func words(for runtime: Runtime) -> String {
            switch self {
            case .downloading:
                return "Downloading \(runtime.title)…"
            case .installing:
                return "Installing \(runtime.title)…"
            case .starting:
                return "Starting \(runtime.title)…"
            case .waiting:
                return "Waiting for Docker to answer…"
            }
        }
    }

    enum Phase: Equatable {
        case unknown
        /// No Docker runtime (Docker Desktop, Colima or OrbStack) is installed yet.
        case dockerMissing(String?)
        /// Docker is installed but cannot run the host (daemon down, wrong container OS or arch,
        /// no disk, port held). The string says which, and what to change.
        case dockerProblem(String?)
        /// Docker is here and there is no host container yet. The string is a failure sentence.
        case absent(String?)
        case installing(Step)
        /// A runtime is being downloaded, installed or started. The host install comes after.
        case installingDocker(Runtime, RuntimeStep)
        /// The container exists but nothing answers on its port.
        case stopped(String?)
        case running(version: String?)
    }

    @Published private(set) var phase: Phase = .unknown

    /// Whether a running host still has no account: `/setup` answers 200 only before the first one.
    /// Nil until a running host has answered the check, so the connect button never claims an
    /// account is missing on a host the app has not asked.
    @Published private(set) var firstRun: Bool?

    /// The address every local sign-in and every probe uses: the host's published loopback port.
    static let address = "127.0.0.1:8788"
    static let origin = URL(string: "http://127.0.0.1:8788")!

    /// The architecture component of Docker Desktop's and OrbStack's downloads. A universal app
    /// runs the slice it was built for, so the build-time check is the running Mac's answer.
    nonisolated static var architecture: String {
        #if arch(arm64)
        return "arm64"
        #else
        return "amd64"
        #endif
    }

    /// The one image. `:full` is `duned` plus the four harnesses, the desktop and Chromium — the same
    /// reference `deploy/docker/compose.yaml` runs on Linux.
    static let image = "ghcr.io/macblizzard/dunebot:full"
    static let container = "dunebot-local"
    static let volume = "dunebot-local-data"

    /// Whether this Mac is running the container this app installs.
    ///
    /// Read by Settings → Connection to decide whether **Remove this host** belongs on the card:
    /// a host somebody runs by hand is not this app's to delete.
    static func localHostContainerExists() async -> Bool {
        await LocalHostInstaller().containerExists()
    }

    /// Remove the host this Mac installed — Settings → Connection → **Remove this host**.
    ///
    /// Everything this app put there goes: the container, the volume that holds its bots, account
    /// and transcripts, and the cached image. "Remove" that left a gigabyte of image and the state
    /// behind is a half-removal, and the owner asked for it all (2026-12-07) — a host installed
    /// again starts from nothing, which is also the only way to be sure old state cannot come back.
    /// The caller signs out and forgets the host afterwards: a saved row pointing at a container
    /// that is gone reads "can't reach the host" forever.
    static func removeInstalledHost() async throws {
        try await LocalHostInstaller().removeHost()
    }

    private func removeHost() async throws {
        guard let docker = dockerBinary else {
            throw CouldNot(sentence: "Docker is not installed on this Mac, so there is no host to remove.")
        }
        _ = try await shell(docker, ["rm", "-f", Self.container])
        // Docker answers 0 for a container it removed and for one it never had; the check is what
        // makes this a removal rather than a command that printed nothing.
        if await containerExists() {
            throw CouldNot(sentence: "Docker still lists \(Self.container). Try again, or remove it "
                        + "with `docker rm -f \(Self.container)`.")
        }
        // The state is the half that matters: bots, the account, every transcript. It is deleted
        // with the same press, and a failure here is reported rather than swallowed — a "removed"
        // host that still holds the old bots is exactly what this control must not leave behind.
        if (try? await shell(docker, ["volume", "inspect", Self.volume])) != nil {
            _ = try await shell(docker, ["volume", "rm", Self.volume])
            if (try? await shell(docker, ["volume", "inspect", Self.volume])) != nil {
                throw CouldNot(sentence: "\(Self.volume) is still there — another container is using "
                            + "it. Stop that container and press Remove again.")
            }
        }
        // The image is 1.1 GB nobody needs once the host is gone. Best effort on purpose: another
        // container of the owner's may share it, and that is not this press's business to break.
        _ = try? await shell(docker, ["rmi", Self.image])
        phase = .absent(nil)
        ClientLog.note("removed the host from this Mac: container \(Self.container), volume \(Self.volume), image \(Self.image)",
                       category: "host")
    }

    /// Whether the button that opens Docker Desktop has something to open. A Docker CLI from
    /// Homebrew, Colima or OrbStack is not a `.app`, and "Open Docker Desktop" would be a dead end.
    var canOpenDockerApp: Bool {
        Self.installedApplication(named: "Docker.app") != nil
    }

    /// The runtime install in progress, if any. The screen reads this to show one sentence at a
    /// time instead of a card full of controls that would do nothing while a download runs.
    var dockerInstall: (runtime: Runtime, step: RuntimeStep)? {
        if case .installingDocker(let runtime, let step) = phase { return (runtime, step) }
        return nil
    }

    var isInstallingDocker: Bool { dockerInstall != nil }


    /// The LaunchAgent an earlier build of this app could have written. Removed on a press so the
    /// bare host cannot keep port 8788 while the full container tries to publish it.
    private static let legacyAgent = "dev.dunebot.host"

    var isRunning: Bool {
        if case .running = phase { return true }
        return false
    }

    var isBusy: Bool {
        switch phase {
        case .installing, .installingDocker: return true
        default: return false
        }
    }

    /// The failure sentence, or nil while everything is fine.
    var failureMessage: String? {
        switch phase {
        case .dockerMissing(let message), .dockerProblem(let message),
             .absent(let message), .stopped(let message):
            return message
        case .unknown, .installing, .installingDocker, .running:
            return nil
        }
    }

    var needsDocker: Bool {
        if case .dockerMissing = phase { return true }
        return false
    }

    var dockerProblem: Bool {
        if case .dockerProblem = phase { return true }
        return false
    }

    // MARK: - Where Docker is

    /// Docker Desktop puts the CLI in one of three places and only some of them are on the app's
    /// PATH; an app launched from Finder does not inherit a shell's `/usr/local/bin` profile either —
    /// the binary is checked where it actually lives.
    private var dockerBinary: String? {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        var candidates = [
            "/usr/local/bin/docker",
            "/opt/homebrew/bin/docker",
            "\(home)/.docker/bin/docker",
            // OrbStack and Colima provide a Docker-compatible CLI as well; a person who uses one
            // of them should not be told Docker is missing.
            "\(home)/.orbstack/bin/docker",
            "\(home)/.colima/bin/docker",
            "/Applications/Docker.app/Contents/Resources/bin/docker",
            "\(home)/Applications/Docker.app/Contents/Resources/bin/docker",
        ]
        for directory in (ProcessInfo.processInfo.environment["PATH"] ?? "").split(separator: ":") {
            candidates.append("\(directory)/docker")
        }
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    /// Homebrew's own location on Apple silicon and Intel, plus PATH for a custom prefix. Colima
    /// is a brew formula; the app never runs the brew installer without this binary.
    private var brewBinary: String? {
        var candidates = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
        for directory in (ProcessInfo.processInfo.environment["PATH"] ?? "").split(separator: ":") {
            candidates.append("\(directory)/brew")
        }
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    private var colimaBinary: String? {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        var candidates = [
            "/opt/homebrew/bin/colima",
            "/usr/local/bin/colima",
            "\(home)/.colima/bin/colima",
        ]
        for directory in (ProcessInfo.processInfo.environment["PATH"] ?? "").split(separator: ":") {
            candidates.append("\(directory)/colima")
        }
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    /// A `.app` installed for everyone or only this user. Docker Desktop and OrbStack both put
    /// themselves in `/Applications`; a non-admin account gets `~/Applications` as the fallback.
    static func installedApplication(named name: String) -> URL? {
        let home = FileManager.default.homeDirectoryForCurrentUser
        let candidates = [
            URL(fileURLWithPath: "/Applications", isDirectory: true).appendingPathComponent(name),
            home.appendingPathComponent("Applications", isDirectory: true)
                .appendingPathComponent(name),
        ]
        return candidates.first { FileManager.default.fileExists(atPath: $0.path) }
    }

    // MARK: - Reading the current state

    /// What is here now: answering, container stopped, or nothing yet.
    ///
    /// A health answer is the only proof a host is running — a stopped container and a loaded
    /// container both exist — so "running" is never inferred from `docker inspect` alone.
    func refresh() async {
        guard !isBusy else { return }
        firstRun = nil
        if (try? await HostProbe(origin: Self.origin).check(timeout: 2)) != nil {
            phase = .running(version: await containerVersion())
            firstRun = await setupPending()
            return
        }
        guard dockerBinary != nil else {
            phase = .dockerMissing(nil)
            return
        }
        if let problem = await preflight() {
            phase = .dockerProblem(problem)
            return
        }
        if await containerExists() {
            phase = .stopped(nil)
        } else {
            phase = .absent(nil)
        }
    }

    // MARK: - Install, on a press

    /// Pull, run and wait. Re-running it is an upgrade: the image is pulled again and the container
    /// is recreated on the same volume, so bots and accounts survive.
    func install() async {
        guard !isBusy else { return }
        firstRun = nil
        do {
            guard let docker = dockerBinary else {
                phase = .dockerMissing(nil)
                return
            }

            phase = .installing(.checkingDocker)
            if let problem = await preflight() {
                phase = .dockerProblem(problem)
                return
            }

            // An earlier build installed a bare macOS host under LaunchAgent. It would hold 8788 and
            // make the container's port publish fail, so it is stopped before the run — its state
            // directory is left alone.
            await stopLegacyHost()

            phase = .installing(.pullingImage)
            _ = try await shell(docker, ["pull", Self.image])

            phase = .installing(.starting)
            _ = try? await shell(docker, ["rm", "-f", Self.container])
            _ = try await shell(docker, [
                "run", "-d",
                "--name", Self.container,
                "--restart", "unless-stopped",
                "-p", "127.0.0.1:8788:8788",
                "-v", "\(Self.volume):/data",
                "-e", "DUNED_PUBLIC_HOST=localhost",
                // See the type comment: published ports arrive from the Docker gateway, not from
                // loopback, and the first account has to be creatable from this Mac's sign-in.
                "-e", "DUNED_ACCOUNT_BOOTSTRAP=1",
                Self.image,
            ])

            phase = .installing(.waiting)
            guard await waitUntilAnswering() else {
                let logs = (try? await shell(docker, ["logs", "--tail", "20", Self.container])) ?? ""
                throw CouldNot(sentence:
                    "The host container was started but did not answer at \(Self.address). "
                    + (logs.isEmpty ? "" : "Its last lines: \(logs.suffix(600))"))
            }
            phase = .running(version: await containerVersion())
            firstRun = await setupPending()
            ClientLog.note("installed the full host container on this Mac", category: "host")
        } catch {
            let sentence = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
            phase = .absent(sentence)
        }
    }

    /// Start the existing container (Docker Desktop was quit, or the container was stopped).
    func start() async {
        guard !isBusy else { return }
        firstRun = nil
        guard let docker = dockerBinary else {
            phase = .dockerMissing(nil)
            return
        }
        do {
            phase = .installing(.checkingDocker)
            if let problem = await preflight() {
                phase = .dockerProblem(problem)
                return
            }
            phase = .installing(.starting)
            _ = try await shell(docker, ["start", Self.container])
            phase = .installing(.waiting)
            guard await waitUntilAnswering() else {
                throw CouldNot(sentence:
                    "The host did not answer at \(Self.address). Check Docker Desktop is running.")
            }
            phase = .running(version: await containerVersion())
            firstRun = await setupPending()
        } catch {
            let sentence = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
            phase = .stopped(sentence)
        }
    }

    // MARK: - Install a Docker runtime, on a press

    /// Install and start the runtime the owner chose. The screen shows one step at a time; when the
    /// daemon answers, this falls through to the same status the rest of the card uses, so the next
    /// press is the host install.
    func installDocker(_ runtime: Runtime) async {
        guard !isBusy else { return }
        firstRun = nil
        do {
            phase = .installingDocker(runtime, .downloading)
            switch runtime {
            case .dockerDesktop:
                try await installApplicationRuntime(runtime, app: "Docker.app", dmgName: "Docker.dmg")
            case .orbstack:
                try await installApplicationRuntime(runtime, app: "OrbStack.app", dmgName: "OrbStack.dmg")
            case .colima:
                try await installColima()
            }

            phase = .installingDocker(runtime, .starting)
            try await startDockerRuntime(runtime)

            phase = .installingDocker(runtime, .waiting)
            guard await waitUntilDockerReady() else {
                throw CouldNot(sentence: "\(runtime.title) was installed, but Docker did not answer. "
                    + "Open \(runtime.title) once — macOS may ask for your password — then check again.")
            }
            phase = .unknown
            await refresh()
            ClientLog.note("installed the \(runtime.rawValue) Docker runtime", category: "host")
        } catch {
            let sentence = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
            phase = .dockerMissing(sentence)
        }
    }

    /// Disk image → mounted app → `/Applications` (or `~/Applications`). Both Docker Desktop and
    /// OrbStack ship this way; neither needs a shell command from the owner.
    private func installApplicationRuntime(_ runtime: Runtime,
                                           app: String,
                                           dmgName: String) async throws {
        // Already installed — a CLI that was not on PATH, or a launch that needs a retry. Starting
        // it is the whole job; downloading 575 MB again would be the app doing work for nothing.
        if Self.installedApplication(named: app) != nil { return }
        guard let url = runtime.downloadURL else {
            throw CouldNot(sentence: "No download is known for \(runtime.title).")
        }
        let workspace = FileManager.default.temporaryDirectory
            .appendingPathComponent("duned-\(runtime.rawValue)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: workspace) }

        let dmg = workspace.appendingPathComponent(dmgName)
        _ = try await shell("/usr/bin/curl", [
            "-fL", "--retry", "3", "--connect-timeout", "20", "--max-time", "1800",
            "-o", dmg.path, url.absoluteString,
        ])

        phase = .installingDocker(runtime, .installing)
        let mount = workspace.appendingPathComponent("mount", isDirectory: true)
        try FileManager.default.createDirectory(at: mount, withIntermediateDirectories: true)
        _ = try await shell("/usr/bin/hdiutil", [
            "attach", "-nobrowse", "-readonly", "-quiet", "-mountpoint", mount.path, dmg.path,
        ])
        do {
            let source = mount.appendingPathComponent(app)
            guard FileManager.default.fileExists(atPath: source.path) else {
                throw CouldNot(sentence: "\(dmgName) did not contain \(app).")
            }
            try await installApplication(source, named: app)
            _ = try? await shell("/usr/bin/hdiutil", ["detach", mount.path, "-quiet"])
        } catch {
            _ = try? await shell("/usr/bin/hdiutil", ["detach", mount.path, "-quiet"])
            throw error
        }
    }

    /// Copy an app out of its mounted image. `/Applications` is tried first — that is where both
    /// runtimes expect to live — and the per-user Applications folder is the fallback for a Mac
    /// whose account is not an administrator.
    private func installApplication(_ source: URL, named app: String) async throws {
        if Self.installedApplication(named: app) != nil { return }
        let home = FileManager.default.homeDirectoryForCurrentUser
        let destinations = [
            URL(fileURLWithPath: "/Applications", isDirectory: true).appendingPathComponent(app),
            home.appendingPathComponent("Applications", isDirectory: true).appendingPathComponent(app),
        ]
        var refusal = "no writable Applications folder"
        for destination in destinations {
            do {
                try FileManager.default.createDirectory(at: destination.deletingLastPathComponent(),
                                                        withIntermediateDirectories: true)
                if (try? await shell("/usr/bin/ditto", [source.path, destination.path])) != nil {
                    return
                }
                refusal = "ditto could not write \(destination.path)"
            } catch {
                refusal = error.localizedDescription
            }
        }
        throw CouldNot(sentence: "Could not install \(app): \(refusal).")
    }

    /// Colima is a Homebrew formula: brew installs the command and the Docker CLI, then Colima
    /// starts a lightweight Linux VM. No administrator prompt and no licence dialog.
    private func installColima() async throws {
        guard let brew = brewBinary else {
            throw CouldNot(sentence: "Colima is installed with Homebrew, and Homebrew is not on this "
                + "Mac. Choose Docker Desktop or OrbStack instead.")
        }
        _ = try await shell("/usr/bin/env",
                            ["HOMEBREW_NO_AUTO_UPDATE=1", brew, "install", "colima", "docker"])
    }

    private func startDockerRuntime(_ runtime: Runtime) async throws {
        switch runtime {
        case .dockerDesktop:
            guard let app = Self.installedApplication(named: "Docker.app") else {
                throw CouldNot(sentence: "Docker Desktop was installed but its app was not found.")
            }
            _ = try await shell("/usr/bin/open", [app.path])
        case .orbstack:
            guard let app = Self.installedApplication(named: "OrbStack.app") else {
                throw CouldNot(sentence: "OrbStack was installed but its app was not found.")
            }
            _ = try await shell("/usr/bin/open", [app.path])
        case .colima:
            guard let colima = colimaBinary else {
                throw CouldNot(sentence: "Colima was installed but its command was not found.")
            }
            _ = try await shell(colima, ["start", "--cpu", "2", "--memory", "2"])
        }
    }

    /// Six minutes, two seconds apart. The first start of Docker Desktop can sit behind its own
    /// first-run dialog; the sentence on screen says so rather than pretending the wait is ours.
    private func waitUntilDockerReady() async -> Bool {
        for _ in 0..<180 {
            if let docker = dockerBinary,
               (try? await shell(docker, ["version", "--format", "{{.Server.Version}}"])) != nil {
                return true
            }
            try? await Task.sleep(nanoseconds: 2_000_000_000)
        }
        return false
    }

    // MARK: - Will this container run?

    /// Open Docker Desktop when the runtime is installed but not answering. Best effort: the app is
    /// what the card's sentence asks for, and opening it is the one step of that sentence the Mac
    /// can take itself. A Docker CLI that is not Docker Desktop has no `.app` and gets no button.
    func openDocker() {
        guard let app = Self.installedApplication(named: "Docker.app") else { return }
        NSWorkspace.shared.openApplication(at: app,
                                          configuration: NSWorkspace.OpenConfiguration()) { _, _ in }
    }

    /// Whether the host still has no account. The wizard is served at `/setup` only while the store
    /// has no user — after the first account it is a 404 — so the status is the whole answer.
    private func setupPending() async -> Bool? {
        var request = URLRequest(url: Self.origin.appendingPathComponent("setup"))
        request.httpMethod = "GET"
        request.timeoutInterval = 3
        request.cachePolicy = .reloadIgnoringLocalCacheData
        guard let (_, response) = try? await URLSession.shared.data(for: request),
              let http = response as? HTTPURLResponse else { return nil }
        return http.statusCode == 200
    }

    /// Everything that has to be true before `docker run` can succeed, in the order that fails
    /// cheapest. Nil means "go ahead"; a string is the sentence the card shows.
    ///
    /// Only real blockers live here — Linux containers, a supported architecture, room for the
    /// image and its volume, and port 8788 free. Memory is **advice**, not a gate: a Docker VM with
    /// less than 2 GB still runs the host, and refusing it would be the app overriding the owner.
    private func preflight() async -> String? {
        guard let docker = dockerBinary else { return "Docker is not installed." }
        do {
            _ = try await shell(docker, ["version", "--format", "{{.Server.Version}}"])
        } catch {
            if canOpenDockerApp {
                return "Docker is installed but not running. Open Docker Desktop, wait until it says "
                    + "\"Docker Desktop is running\", then check again."
            }
            return "Docker is installed but not running. Start Colima or OrbStack, then check again."
        }

        let raw = (try? await shell(docker, [
            "info", "--format", "{{.OSType}}|{{.Architecture}}",
        ]))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let parts = raw.split(separator: "|").map(String.init)
        guard parts.count == 2 else {
            return "Docker answered, but not with the details this app checks. Try again."
        }
        let osType = parts[0].lowercased()
        guard osType == "linux" else {
            return "Docker is set to \(osType) containers. The host image is a Linux container, so "
                + "switch Docker back to Linux containers."
        }
        let architecture = parts[1].lowercased()
        guard ["arm64", "aarch64", "x86_64", "amd64"].contains(architecture) else {
            return "Docker runs on \(architecture), and the host image is published for arm64 and "
                + "amd64 only."
        }
        if let free = freeDiskBytes(), free < 3 * 1024 * 1024 * 1024 {
            let gb = free / (1024 * 1024 * 1024)
            return "This Mac has \(gb) GB free. The host image and its data need about 3 GB."
        }
        // Our own container holds the port when it is running; anything else holding it will make
        // the publish fail after the pull.
        if !(await containerRunning()), portOpen(8788) {
            return "Something is already listening on 127.0.0.1:8788 — another Dunebot host, or "
                + "another app. Quit it, then check again."
        }
        return nil
    }

    private func freeDiskBytes() -> UInt64? {
        let home = FileManager.default.homeDirectoryForCurrentUser
        guard let values = try? home.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]),
              let bytes = values.volumeAvailableCapacityForImportantUsage else { return nil }
        return UInt64(bytes)
    }

    private nonisolated func portOpen(_ port: UInt16) -> Bool {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { return false }
        defer { close(descriptor) }
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = port.bigEndian
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        return withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) { socketAddress in
                connect(descriptor, socketAddress, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
            }
        }
    }

    // MARK: - Docker queries

    private func containerExists() async -> Bool {
        guard let docker = dockerBinary else { return false }
        return (try? await shell(docker, ["inspect", "-f", "{{.State.Running}}", Self.container]))
            != nil
    }

    private func containerRunning() async -> Bool {
        guard let docker = dockerBinary else { return false }
        let raw = try? await shell(docker, ["inspect", "-f", "{{.State.Running}}", Self.container])
        return raw?.trimmingCharacters(in: .whitespacesAndNewlines) == "true"
    }

    /// `0.11.23`, read from the running binary inside the container — not from the image tag, so a
    /// container started from an older image cannot lie about what is serving.
    private func containerVersion() async -> String? {
        guard let docker = dockerBinary else { return nil }
        guard let output = try? await shell(docker, ["exec", Self.container, "duned", "--version"]) else {
            return nil
        }
        let line = output.trimmingCharacters(in: .whitespacesAndNewlines)
        let prefix = "duned "
        return line.hasPrefix(prefix) ? String(line.dropFirst(prefix.count)) : line
    }

    /// Ask the host until it answers. Three minutes is the first boot: the container's entrypoint
    /// writes skills and mints a local token before the listener opens, and Docker Desktop may still
    /// be starting its VM.
    private func waitUntilAnswering() async -> Bool {
        for _ in 0..<180 {
            if (try? await HostProbe(origin: Self.origin).check(timeout: 1.5)) != nil {
                return true
            }
            try? await Task.sleep(nanoseconds: 1_000_000_000)
        }
        return false
    }

    /// Boot out the LaunchAgent a pre-container build wrote. Best effort, and only this app's own
    /// label: a host the owner runs another way is not this code's to stop.
    private func stopLegacyHost() async {
        guard (try? await shell("/bin/launchctl",
                                ["print", "gui/\(getuid())/\(Self.legacyAgent)"])) != nil else {
            return
        }
        _ = try? await shell("/bin/launchctl",
                             ["bootout", "gui/\(getuid())/\(Self.legacyAgent)"])
        let plist = FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/LaunchAgents/\(Self.legacyAgent).plist")
        try? FileManager.default.removeItem(at: plist)
        ClientLog.note("stopped the bare host an earlier build installed", category: "host")
    }

    // MARK: - Running a command

    private struct CouldNot: LocalizedError {
        let sentence: String
        var errorDescription: String? { sentence }
    }

    /// Run `tool` with `arguments` and return what it printed.
    ///
    /// Off the main actor, and redirected to a file rather than read through pipes: `docker pull`
    /// prints progress for a 1.1 GB image, and a pipe nobody drains would block the child. A failing
    /// exit carries the tool's own last words, which is what the card shows.
    private nonisolated func shell(_ tool: String, _ arguments: [String]) async throws -> String {
        try await Task.detached(priority: .userInitiated) {
            let log = FileManager.default.temporaryDirectory
                .appendingPathComponent("duned-docker-\(UUID().uuidString).log")
            FileManager.default.createFile(atPath: log.path, contents: nil)
            defer { try? FileManager.default.removeItem(at: log) }
            guard let handle = try? FileHandle(forWritingTo: log) else {
                throw CouldNot(sentence: "Could not open a log file for \(tool).")
            }
            defer { try? handle.close() }

            let process = Process()
            process.executableURL = URL(fileURLWithPath: tool)
            process.arguments = arguments
            process.standardOutput = handle
            process.standardError = handle
            do {
                try process.run()
            } catch {
                throw CouldNot(sentence: "Could not run \(tool): \(error.localizedDescription)")
            }
            process.waitUntilExit()
            let output = (try? String(contentsOf: log, encoding: .utf8)) ?? ""
            guard process.terminationStatus == 0 else {
                let said = output.trimmingCharacters(in: .whitespacesAndNewlines)
                throw CouldNot(sentence: said.isEmpty
                    ? "\(tool) exited \(process.terminationStatus)."
                    : String(said.suffix(600)))
            }
            return output
        }.value
    }
}
