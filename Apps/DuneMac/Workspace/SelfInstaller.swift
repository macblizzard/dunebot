import AppKit
import Foundation

/// Install an update in place, from the disk image the feed names.
///
/// The Mac app has no store and no Sparkle, so "check for updates" used to open the `.dmg` in the
/// browser and stop there — the owner was left to drag it across himself, and said so plainly.
///
/// What this does, in order, and never more:
///   1. downloads the `.dmg` to a temporary file;
///   2. attaches it read-only at a private mount point;
///   3. copies the `.app` inside it to a staging directory (never over the running bundle — it is
///      executing, and replacing it underneath is how a half-written app happens);
///   4. writes a tiny script that waits for this process to exit, swaps the staged app into place,
///      strips the quarantine flag it just inherited from a download, and reopens it;
///   5. quits, so the script can do the swap.
///
/// If any step fails the app says so and opens the download in the browser instead — the old
/// behaviour, which still works, rather than an update that silently does nothing.
@MainActor
final class SelfInstaller {
    enum Step: String {
        case downloading = "Downloading"
        case mounting = "Mounting"
        case staging = "Staging"
        case swapping = "Installing"
    }

    enum Failure: LocalizedError {
        case download(String)
        case mount(String)
        case noApp(String)
        case copy(String)
        case script(String)

        var errorDescription: String? {
            switch self {
            case .download(let detail): return "the download failed: \(detail)"
            case .mount(let detail): return "the disk image could not be mounted: \(detail)"
            case .noApp(let detail): return "the disk image holds no app: \(detail)"
            case .copy(let detail): return "the app could not be staged: \(detail)"
            case .script(let detail): return "the installer could not be written: \(detail)"
            }
        }
    }

    /// Where the swap happens: beside the app, so the final move is on the same volume and is a
    /// rename rather than a copy across disks.
    static func stagingRoot(for bundle: URL) -> URL {
        bundle.deletingLastPathComponent()
            .appendingPathComponent(".dunebot-update-\(UUID().uuidString.prefix(8))", isDirectory: true)
    }

    private var task: Task<Void, Never>?

    /// Begin an install. `progress` is called on the main actor with each step; `failure` is called
    /// once if the install cannot start, after which the caller is expected to open the URL instead.
    func install(dmg url: URL,
                 progress: @escaping (Step) -> Void,
                 failure: @escaping (Failure) -> Void) {
        task?.cancel()
        task = Task { [weak self] in
            guard let self else { return }
            do {
                progress(.downloading)
                let file = try await Self.download(url)
                progress(.mounting)
                let mount = try Self.attach(file)
                defer { Self.detach(mount) }
                let source = try Self.app(in: mount)
                progress(.staging)
                let staged = try Self.stage(source)
                progress(.swapping)
                try Self.writeScript(staged: staged)
                // The swap script owns the rest; quitting is this app's last act.
                Self.launchScript()
                NSApp.terminate(nil)
            } catch let failureError as Failure {
                failure(failureError)
            } catch {
                failure(.download(error.localizedDescription))
            }
        }
    }

    // MARK: - The steps

    private static func download(_ url: URL) async throws -> URL {
        var request = URLRequest(url: url)
        request.timeoutInterval = 120
        do {
            let (temporary, response) = try await URLSession.shared.download(for: request)
            guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
                throw Failure.download("the server answered \((response as? HTTPURLResponse)?.statusCode ?? 0)")
            }
            let named = FileManager.default.temporaryDirectory
                .appendingPathComponent(url.lastPathComponent)
            try? FileManager.default.removeItem(at: named)
            try FileManager.default.moveItem(at: temporary, to: named)
            return named
        } catch let failure as Failure {
            throw failure
        } catch {
            throw Failure.download(error.localizedDescription)
        }
    }

    private static func run(_ tool: String, _ arguments: [String]) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: tool)
        process.arguments = arguments
        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        try process.run()
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        let text = String(decoding: data, as: UTF8.self)
        guard process.terminationStatus == 0 else { throw Failure.mount(text) }
        return text
    }

    private static func attach(_ image: URL) throws -> URL {
        // A private mount point, so nothing appears in Finder and nothing the owner has open moves.
        let mount = FileManager.default.temporaryDirectory
            .appendingPathComponent("DunebotUpdate", isDirectory: true)
        try? FileManager.default.createDirectory(at: mount, withIntermediateDirectories: true)
        _ = try run("/usr/bin/hdiutil",
                    ["attach", image.path, "-nobrowse", "-readonly", "-mountpoint", mount.path])
        return mount
    }

    private static func detach(_ mount: URL) {
        _ = try? run("/usr/bin/hdiutil", ["detach", mount.path, "-force"])
    }

    private static func app(in mount: URL) throws -> URL {
        let contents = (try? FileManager.default.contentsOfDirectory(at: mount,
                                                                    includingPropertiesForKeys: nil)) ?? []
        guard let found = contents.first(where: { $0.pathExtension == "app" }) else {
            throw Failure.noApp(mount.lastPathComponent)
        }
        return found
    }

    private static func stage(_ source: URL) throws -> URL {
        let root = stagingRoot(for: Bundle.main.bundleURL)
        do {
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
            let target = root.appendingPathComponent(source.lastPathComponent)
            try FileManager.default.copyItem(at: source, to: target)
            return target
        } catch {
            throw Failure.copy(error.localizedDescription)
        }
    }

    /// The script the swap runs after this process exits.
    ///
    /// `ditto` is the copy the platform recommends for a bundle: it preserves the extended
    /// attributes and the code signature the app was built with. `xattr -dr com.apple.quarantine` is
    /// what makes the reopened app launch without the gatekeeper prompt the download would otherwise
    /// leave on it.
    private static func writeScript(staged: URL) throws {
        let current = Bundle.main.bundleURL
        let pid = ProcessInfo.processInfo.processIdentifier
        let script = """
        #!/bin/sh
        # Written by Dunebot's own updater. It waits for the old app to exit, swaps the staged build
        # in, clears the download quarantine, and reopens the app.
        set -e
        while kill -0 \(pid) 2>/dev/null; do sleep 0.2; done
        rm -rf "\(current.path).old"
        mv "\(current.path)" "\(current.path).old"
        ditto "\(staged.path)" "\(current.path)"
        xattr -dr com.apple.quarantine "\(current.path)" 2>/dev/null || true
        rm -rf "\(staged.deletingLastPathComponent().path)"
        rm -rf "\(current.path).old"
        open "\(current.path)"
        """
        let url = scriptURL
        do {
            try script.write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        } catch {
            throw Failure.script(error.localizedDescription)
        }
    }

    private static var scriptURL: URL {
        FileManager.default.temporaryDirectory.appendingPathComponent("dunebot-swap.sh")
    }

    /// Start the script detached, so it outlives this process.
    private static func launchScript() {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/sh")
        process.arguments = [scriptURL.path]
        try? process.run()
    }
}
