import AppKit
import Foundation
import DuneAppKit
import DuneKit
import SwiftUI

/// A frozen host for the macOS UI tests, and the only place one can be built.
///
/// **How it can be reached.** Only by launching the app with *both*
/// `-uiTestFixture` and `-uiTestFixtureToken <the token below>`. There is no default, no
/// environment variable, no `UserDefaults` key and no "am I under XCTest?" sniffing: with the
/// arguments absent `storeForLaunch()` returns the ordinary `WorkspaceStore()` and nothing else
/// in this file runs at all. Typing the flag without the token is inert too, so a stray or
/// half-copied argument cannot put a fake conversation in front of a real user.
///
/// **What it cannot touch.** The fixture branch never constructs the real store:
/// `WorkspaceStore(model:pairing:)` deliberately skips `PairingStore.savedAddress()`, the only
/// keychain read in the app, so the pair record is never read or written. The address it does
/// hold is ticket-only (empty `deviceID`), which is the shape `WorkspaceStore` already refuses
/// to use for bot icons (`loadBotFaces` returns early, `saveBotFace` throws
/// `devicePairingRequired`) — so even the one path that would build a URL has nothing to dial.
/// The `AppModel` still gets a map of its HTTP+SSE wire (`model.botEvents`), but that client uses
/// a fixture-only ephemeral `URLSession` whose `FixtureURLProtocol` answers `/v1/health`,
/// `/v1/bots`, `/v1/bots/{bot}/messages`, `/turn` and `/events` in process. Every read answers
/// from constants and the event stream is written locally, so no route reaches a socket or DNS.
/// The other `HostClientProtocol` reads also answer from constants; anything that would change a
/// host is left to the protocol defaults, which refuse rather than pretending a host agreed.
///
/// **Preferences.** `WorkspaceStore` and `AppModel` read `UserDefaults.standard` directly, so a
/// suite cannot be injected without changing both (and the geometry keys are private to
/// `WorkspaceStore`). Rather than betting on defaults-domain ordering, the fixture reaches the
/// same three facts through the app's public API after `start()`:
/// `setSidebarWidth` (wide list, so the bot block is drawn), `showsContext` (panel shown) and
/// `togglePin` (Assistant first). The only keys it ever names are the `dunebot-fixture`-suffixed
/// AppModel caches (`pinnedBots`, `botActivity`, `hiddenBots`, `lastRead`, `botCategories`,
/// `contextUsage`, `roomRead`, notification mute) — `dunebot-fixture` is not a host any real
/// pairing can produce (`displayHost` is a DNS label), so the developer's own state and window
/// geometry are neither read nor overwritten.
enum UITestFixture {

    /// Both are required; either one alone does nothing.
    static let launchArgument = "-uiTestFixture"
    static let tokenArgument = "-uiTestFixtureToken"

    /// The exact token the UI tests pass. A different value is refused, not ignored-and-run.
    static let launchToken = "dunebot-mac-uitest-fixture"

    /// True while this process is the offline UI-test fixture. Launch-time optional services
    /// (Sparkle's scheduled check, prefetch) skip themselves on this flag so the visual suite
    /// never meets a system network prompt or real outbound traffic.
    static var isFixtureLaunch: Bool { isActive }

    /// The host name every fixture key is namespaced under.
    static let hostName = "dunebot-fixture"

    /// The bot that starts pinned.
    static let pinnedBotID = "assistant"

    /// The one session the fixture serves, and the one the transcript lives in. A harness bot's
    /// stored conversation is always filed under `harness-<bot>` by the daemon — and by
    /// `AppModel`'s harness routes — so the fixture uses that same identity.
    static let sessionID: SessionID = BotEventsClient.transcriptSession(for: pinnedBotID)

    /// The reply delivered after launch through `AppModel`'s own `.messageComplete` path —
    /// see `deliverLateReply`. It is what makes the unread dot real rather than injected.
    static let lateReply = "Backup verified while you were in the bot list."

    /// Set by `storeForLaunch`; read by `attachFixtureHostIfNeeded`.
    fileprivate(set) static var isActive = false
    fileprivate(set) static var didAttach = false
    /// Mirrors the late reply into the fixture host's roster, so a roster sweep that lands after
    /// `.messageComplete` confirms the unread count instead of erasing it.
    fileprivate(set) static var hasLateReply = false
    fileprivate static var client: FixtureHostClient?

    /// `@StateObject`'s autoclosure is not contractually once-only, and a second fixture store
    /// would own a second client — the late reply would go to a wire nothing is listening on.
    /// So the fixture store is built once and handed out again.
    private static var cachedStore: WorkspaceStore?

    // MARK: Launch gate

    /// `true` only when both arguments are present, adjacent, and the token is the expected one.
    static func requestsFixture(_ arguments: [String] = ProcessInfo.processInfo.arguments) -> Bool {
        guard let flag = arguments.firstIndex(of: launchArgument),
              arguments.indices.contains(flag + 1),
              arguments[flag + 1] == tokenArgument,
              let token = arguments.firstIndex(of: tokenArgument),
              arguments.indices.contains(token + 1),
              arguments[token + 1] == launchToken
        else { return false }
        return true
    }

    // MARK: Store

    /// The workspace this launch should use: the frozen one when both launch arguments are
    /// present, the ordinary one otherwise.
    ///
    /// `hostName` is passed through so `AppModel`'s per-host keys
    /// (`pinnedBots.<host>`, `botActivity.<host>`) point at the fixture namespace.
    @MainActor
    static func storeForLaunch(_ arguments: [String] = ProcessInfo.processInfo.arguments) -> WorkspaceStore {
        guard requestsFixture(arguments) else { return WorkspaceStore() }
        if let cached = cachedStore { return cached }

        FixtureDefaults.reset(hostName: hostName)
        let client = FixtureHostClient()
        self.client = client
        isActive = true
        hasLateReply = false
        let model = AppModel(client: client, hostName: hostName)
        model.botEvents = FixtureHostTransport.makeBotEventsClient()
        let store = WorkspaceStore(model: model,
                                   pairing: PairingAddress(baseURL: "wss://dunebot-fixture.invalid",
                                                           deviceID: "",
                                                           refreshToken: "fixture-only"))
        cachedStore = store
        return store
    }
}

// MARK: - Attach

@MainActor
extension WorkspaceStore {
    /// Connect the fixture host, arrange the workspace, then deliver the one live event.
    ///
    /// `attachPreviewHost()` is the app's existing preview path: `model.start()` over an offline
    /// client plus "open the first session". Idempotent here because the window may re-run
    /// `.task` when it comes back.
    func attachFixtureHostIfNeeded() async {
        guard UITestFixture.isActive, !UITestFixture.didAttach else { return }
        UITestFixture.didAttach = true

        await attachPreviewHost()

        // After `start()`, through the same setters the UI uses — so this is the app's own
        // state, not a mock of it. Nothing here writes a preference: `setSidebarWidth` and
        // `showsContext` only persist from `endSidebarDrag` / `toggleContextPanel`.
        setSidebarWidth(280)
        // The context panel defaults to visible; setting the published property directly avoids
        // `toggleContextPanel`, which would write `dunebot.workspace.showsContext` to the user's
        // real preferences from a test launch.
        showsContextPanel = true
        if !model.isPinned(botID: UITestFixture.pinnedBotID) {
            model.togglePin(botID: UITestFixture.pinnedBotID)
        }

        UITestFixture.deliverLateReply(on: model)
    }
}

extension UITestFixture {
    /// A reply that lands while the bot list is showing.
    ///
    /// This is the only way an unread dot can exist: `AppModel` inserts one in
    /// `.messageComplete` exactly when `visibleBotID != selectedBotID`. So the fixture does what
    /// the app does when the user is looking at the list — `setVisibleBot(nil)`, public API, on
    /// the main actor — and then yields the event through the same stream a live client uses.
    /// Nothing inside `AppModel` is poked from outside.
    @MainActor
    fileprivate static func deliverLateReply(on model: AppModel) {
        guard let client = UITestFixture.client else { return }
        Task { @MainActor in
            // Wait for the conversation pane's `.onAppear` to claim the bot instead of guessing
            // with a fixed sleep. That is the state a real reply lands in, and it follows a slow
            // or fast launch rather than racing it. The 10 s ceiling keeps a missing pane from
            // leaving the reply queued forever.
            let deadline = Date().addingTimeInterval(10)
            while model.visibleBotID != pinnedBotID, Date() < deadline, !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 20_000_000)
            }
            model.setVisibleBot(nil)
            hasLateReply = true
            client.emit(.messageComplete(session: sessionID, text: lateReply))
        }
    }
}

// MARK: - Window presentation

/// Opens the workspace window for a fixture launch when SwiftUI's automatic scene launch leaves
/// only the menu-bar extra on screen. Hosted XCTest can finish launch with the process foreground
/// and no window; this asks the explicit `WindowGroup` id for the same real window a user gets.
/// The view is only mounted for fixture launches, and never duplicates an already-open window.
@MainActor
struct FixtureWindowOpener: View {
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .onAppear {
                guard UITestFixture.isActive else { return }
                presentWorkspaceWindowIfNeeded()
                Task { @MainActor in
                    try? await Task.sleep(nanoseconds: 800_000_000)
                    presentWorkspaceWindowIfNeeded()
                }
            }
    }

    private func presentWorkspaceWindowIfNeeded() {
        let hasWorkspaceWindow = NSApplication.shared.windows.contains { window in
            window.canBecomeMain && !(window is NSPanel)
        }
        if !hasWorkspaceWindow {
            openWindow(id: DuneMacWindowID.workspace)
        }
    }
}

// MARK: - Isolated defaults

/// The fixture's own corner of the app's defaults, and the only defaults this file touches.
///
/// Every key here is suffixed with the fixture host name. `reset()` exists so a second launch on
/// the same machine starts from the same state: a pin left behind by an earlier run would make
/// `togglePin` unpin instead of pin, and the sidebar assertion would fail for the wrong reason.
enum FixtureDefaults {

    /// Every key is suffixed with the fixture host name. Nothing outside `dunebot-fixture` is
    /// named, so a real host's state is untouched, and each launch starts from the same document.
    static func keys(hostName: String) -> [String] {
        [
            "dunebot.pinnedBots.\(hostName)",           // AppModel.pinnedBotsKey
            "dunebot.botActivity.\(hostName)",          // AppModel.botActivityKey
            "dunebot.hiddenBots.\(hostName)",           // AppModel.hiddenKey
            "dunebot.lastRead.\(hostName)",             // AppModel.lastReadKey
            "dunebot.botCategories.\(hostName)",        // AppModel.botCategoriesKey
            "dunebot.contextUsage.\(hostName)",         // AppModel.contextUsageKey
            "dunebot.roomRead.\(hostName)",             // AppModel.roomReadKey
            "dunebot.notifications.muted.\(hostName)",  // AppModel.mutedNotificationsKey
        ]
    }

    static func reset(hostName: String, defaults: UserDefaults = .standard) {
        for key in keys(hostName: hostName) { defaults.removeObject(forKey: key) }
    }
}

// MARK: - Content

/// Everything the fixture host says, in one place, frozen.
///
/// The transcript exercises the three renderings the conversation pane exists for: a markdown
/// **table**, a fenced **code block**, and a **long paragraph** — plus a tool row, so the card
/// path is on screen too. The prose is fixed so a search count is a fact, not a race.
enum FixtureContent {

    /// Fixed, not `Date()`: a relative timestamp would make two runs differ. Ordering in the
    /// sidebar is pinned-first, then the host's own order — no activity is seeded, because the
    /// pin is the affordance under test.
    static let bots: [Bot] = [
        Bot(id: "assistant", displayName: "Assistant", description: "Runs the workshop"),
        Bot(id: "ops", displayName: "Ops", description: "Reads the archives"),
        Bot(id: "charlie", displayName: "Scribe", description: "Keeps the minutes"),
        Bot(id: "archivist", displayName: "Archivist of the Long-Term Records",
            description: "Catalogues every snapshot and keeps the index"),
    ]

    static let sessions: [SessionSummary] = [
        SessionSummary(id: UITestFixture.sessionID,
                       title: "Vault backup + docs audit",
                       updatedAt: Date(timeIntervalSince1970: 1_767_225_600),
                       preview: "1,204 files copied · 3 docs changed"),
    ]

    static let longParagraph = """
    I take the first snapshot before touching anything else, because a cold vault is 1.2 GB and every later pass is a delta against it — paying that cost once keeps the rest of the run cheap. The copy finished with 1,204 files in the backup and no errors. The diff is deliberately scoped to docs, the one tree I wrote into, so a changed attachment or note cannot hide behind an unchanged file count. Nothing was deleted from either side; the source tree was only read. If the numbers below disagree with what you expect, the place to look first is the attachments folder, which is unchanged on purpose and therefore proves the filter worked.
    """

    /// Ids are stable strings so a test can speak about a row without depending on order.
    static let transcript: [TranscriptEntry] = [
        TranscriptEntry(id: "fixture-row-1", role: .user,
                        text: "Audit the vault backup and tell me which files changed."),
        TranscriptEntry(id: "fixture-row-2", role: .assistant, text: """
        # Vault backup audit

        \(longParagraph)

        | Folder | Files | Delta |
        | --- | --- | --- |
        | vault/notes | 812 | +12 |
        | vault/attachments | 331 | 0 |
        | docs/ | 61 | -3 |

        ```sh
        rsync -a --delete ~/vault/ ~/backup/vault/
        diff -rq ~/vault/docs ~/backup/vault/docs
        ```

        The only tree I wrote into is docs, and the three changed files are listed above.
        """),
        TranscriptEntry(id: "fixture-row-3", role: .tool,
                        text: "bash · rsync -a --delete ~/vault/ ~/backup/vault/ · 0.8s · exit 0",
                        tool: TranscriptEntry.ToolDetail(
                            name: "bash",
                            context: "rsync -a --delete ~/vault/ ~/backup/vault/",
                            args: "{\"command\": \"rsync -a --delete ~/vault/ ~/backup/vault/\"}",
                            content: "sent 1,204 files · 1.2G · exit 0")),
        TranscriptEntry(id: "fixture-row-4", role: .assistant,
                        text: "Diff is scoped to docs: three files changed, none removed."),
        // A closing note tall enough that the transcript scrolls past the floating header even on
        // the default 840 pt window. Without it the fixture fits the viewport and the header-fade
        // test cannot move the long paragraph into the fade band. Its words avoid the search terms
        // the search-count test pins (`vault`, `attachments`).
        TranscriptEntry(id: "fixture-row-5", role: .assistant, text: """
        The archive checklist is complete. Every folder's timestamp matches the copy, the checksums agree from start to finish, and the run log shows no retries or skipped steps. The summary is short on purpose: a long report would bury the one question this pass answers, which is whether the copy is clean enough to trust for the next pass. Nothing else changed, so the follow-up can start from the quiet state left behind.
        """),
    ]

    /// The roster in `GET /v1/bots`'s own shape, so the fixture reaches the model through the
    /// same decode a live host uses.
    static var rosterRows: [[String: Any]] {
        bots.map { bot -> [String: Any] in
            [
                "bot": bot.id,
                "name": bot.displayName,
                "harness": "fixture",
                "bound": true,
                "live": true,
                "answering": false,
                "unread": bot.id == UITestFixture.pinnedBotID && UITestFixture.hasLateReply ? 1 : 0,
                "session_id": BotEventsClient.transcriptSession(for: bot.id),
                "last": [
                    "text": (bot.id == UITestFixture.pinnedBotID && UITestFixture.hasLateReply) ? UITestFixture.lateReply : "Ready when you are.",
                    "role": "assistant",
                    "at": 1_767_225_600.0,
                ],
            ]
        }
    }

    /// The transcript in `GET /v1/bots/{bot}/messages`'s own shape.
    static var transcriptRows: [[String: Any]] {
        transcript.enumerated().map { index, entry -> [String: Any] in
            [
                "id": index + 1,
                "role": entry.role.rawValue,
                "text": entry.text,
                "at": 1_767_225_600.0 + Double(index),
            ]
        }
    }
}

// MARK: - Client

/// The offline wire. Every answer is a constant; anything that would change a host is refused by
/// `HostClientProtocol`'s own defaults, so a screen that thinks it talked to something is a test
/// failure rather than a fiction.
final class FixtureHostClient: HostClientProtocol, @unchecked Sendable {

    /// Push one reply through the same `message.done` SSE frame a live daemon writes. The app's
    /// `BotEventsClient` decodes it and publishes it on its event stream, which `AppModel.apply`
    /// folds into the transcript and unread state — no view receives a second path.
    func emit(_ event: ClientEvent) {
        guard case .messageComplete(_, let text) = event else { return }
        let payload = (try? JSONSerialization.data(withJSONObject: ["text": text])) ?? Data("{}".utf8)
        let json = String(decoding: payload, as: UTF8.self)
        FixtureSSEHub.shared.broadcast(Data("event: message.done\ndata: \(json)\n\n".utf8))
    }

    func previews() async throws -> [String: BotConversationPreview] {
        var rows: [String: BotConversationPreview] = [:]
        for bot in FixtureContent.bots {
            rows[bot.id] = BotConversationPreview(text: "Ready when you are.",
                                                  role: "assistant",
                                                  timestamp: 1_767_225_600)
        }
        return rows
    }
}

// MARK: - Offline HTTP + SSE transport

/// Builds the fixture's `BotEventsClient` on an ephemeral session whose only protocol is
/// `FixtureURLProtocol`. Nothing in this session resolves the fixture hostname or opens a socket.
enum FixtureHostTransport {
    static let origin = URL(string: "https://dunebot-fixture.invalid")!

    static func makeBotEventsClient() -> BotEventsClient {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [FixtureURLProtocol.self]
        let session = URLSession(configuration: configuration)
        let credential = HostCredential.seeded(origin: origin,
                                               accessToken: "fixture-only",
                                               expiresIn: 86_400,
                                               session: session)
        return BotEventsClient(endpoint: {
            HostEndpoint(baseURL: origin, credential: credential)
        }, origin: { origin }, session: session)
    }
}

/// The route table behind the fixture's `BotEventsClient`. Every URL still names the deliberately
/// invalid fixture host; the protocol answers it from constants before any transport sees it.
final class FixtureURLProtocol: URLProtocol {
    private let sendQueue = DispatchQueue(label: "dev.dunebot.fixture.sse")
    private let stateLock = NSLock()
    private var active = false
    private var heartbeat: DispatchSourceTimer?

    override class func canInit(with request: URLRequest) -> Bool {
        request.url?.host == "dunebot-fixture.invalid"
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url else {
            fail(URLError(.badURL))
            return
        }
        let parts = url.pathComponents.filter { $0 != "/" }
        let method = request.httpMethod ?? "GET"
        switch (method, parts) {
        case ("GET", ["v1", "health"]):
            respond(status: 200, json: ["status": "ok"])
        case ("GET", let p) where p.count == 2 && p[0] == "v1" && p[1] == "bots":
            respond(status: 200, json: ["harness": true, "bots": FixtureContent.rosterRows])
        case ("GET", let p) where p.count == 4 && p[0] == "v1" && p[1] == "bots"
            && p[3] == "messages":
            let bot = p[2]
            let rows = bot == UITestFixture.pinnedBotID ? FixtureContent.transcriptRows : []
            respond(status: 200, json: [
                "session_id": BotEventsClient.transcriptSession(for: bot),
                "total": rows.count,
                "cursor": NSNull(),
                "messages": rows,
            ])
        case ("GET", let p) where p.count == 4 && p[0] == "v1" && p[1] == "bots"
            && p[3] == "turn":
            respond(status: 200, json: ["running": false])
        case ("GET", let p) where p.count == 4 && p[0] == "v1" && p[1] == "bots"
            && p[3] == "events":
            startEventStream(url: url)
        default:
            respond(status: 404,
                    json: ["detail": "the fixture host has no route for \(method) \(url.path)"])
        }
    }

    override func stopLoading() {
        stateLock.lock()
        active = false
        heartbeat?.cancel()
        heartbeat = nil
        stateLock.unlock()
        FixtureSSEHub.shared.detach(self)
    }

    /// Send one SSE chunk from any caller (the hub's reply or the stream's heartbeat).
    func sendEvent(_ data: Data) {
        sendQueue.async { [weak self] in
            guard let self else { return }
            self.stateLock.lock()
            let isActive = self.active
            self.stateLock.unlock()
            guard isActive else { return }
            self.client?.urlProtocol(self, didLoad: data)
        }
    }

    private func startEventStream(url: URL) {
        guard let response = HTTPURLResponse(url: url,
                                             statusCode: 200,
                                             httpVersion: "HTTP/1.1",
                                             headerFields: [
                                                "Content-Type": "text/event-stream",
                                                "Cache-Control": "no-cache",
                                             ]) else {
            fail(URLError(.badServerResponse))
            return
        }
        stateLock.lock()
        active = true
        stateLock.unlock()
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        sendEvent(Data(": keepalive\n\n".utf8))
        let timer = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .utility))
        timer.schedule(deadline: .now() + 10, repeating: 10)
        timer.setEventHandler { [weak self] in
            self?.sendEvent(Data(": keepalive\n\n".utf8))
        }
        stateLock.lock()
        heartbeat = timer
        stateLock.unlock()
        timer.resume()
        FixtureSSEHub.shared.attach(self)
    }

    private func respond(status: Int, json: Any) {
        guard let url = request.url,
              let response = HTTPURLResponse(url: url,
                                             statusCode: status,
                                             httpVersion: "HTTP/1.1",
                                             headerFields: ["Content-Type": "application/json"]),
              let body = try? JSONSerialization.data(withJSONObject: json) else {
            fail(URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        if !body.isEmpty { client?.urlProtocol(self, didLoad: body) }
        client?.urlProtocolDidFinishLoading(self)
    }

    private func fail(_ error: Error) {
        client?.urlProtocol(self, didFailWithError: error)
    }
}

/// The open `/events` connections and the one late reply queued before the stream dialled.
/// Connections register in `startLoading` and unregister in `stopLoading`; a frame emitted with no
/// live connection waits for the next one instead of being dropped.
final class FixtureSSEHub {
    static let shared = FixtureSSEHub()
    private let lock = NSLock()
    private var connections: [ObjectIdentifier: FixtureURLProtocol] = [:]
    private var pending: [Data] = []

    func attach(_ connection: FixtureURLProtocol) {
        lock.lock()
        connections[ObjectIdentifier(connection)] = connection
        let queued = pending
        pending.removeAll()
        lock.unlock()
        for frame in queued { connection.sendEvent(frame) }
    }

    func detach(_ connection: FixtureURLProtocol) {
        lock.lock()
        connections.removeValue(forKey: ObjectIdentifier(connection))
        lock.unlock()
    }

    func broadcast(_ frame: Data) {
        lock.lock()
        let targets = Array(connections.values)
        if targets.isEmpty { pending.append(frame) }
        lock.unlock()
        for target in targets { target.sendEvent(frame) }
    }
}
