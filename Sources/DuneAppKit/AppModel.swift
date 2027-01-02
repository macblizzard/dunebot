#if canImport(Combine)
import Foundation
import Combine
import CryptoKit
import DuneKit
#if canImport(os)
import os
#endif

/// A turn the host reported as finished, with the reply it produced.
///
/// Published as one value rather than inferred from `transcript.count` or `isStreaming`, because
/// the hands-free voice loop has to know *which* turn ended and what it said — speaking the wrong
/// row, or speaking a turn that was interrupted, is the difference between a conversation and a
/// machine that talks to itself. Both shells observe this one property.
/// A remote mutation refused by the client's own readiness gate (not by the host). Carries the
/// user-facing reason so callers can show it without inventing a generic failure sentence.
public struct RemoteActionUnavailable: LocalizedError, Equatable, Sendable {
    public let message: String
    public init(_ message: String) { self.message = message }
    public var errorDescription: String? { message }
}

/// Outcome of a turn the host confirmed ended. Emitted only from authoritative terminal paths —
/// never from selection changes, disconnects or cached restores.
public enum LiveTurnOutcome: String, Equatable, Sendable {
    case completed, cancelled, failed, interrupted, unknown

    /// Human label used by notification previews and retained Live Activity cards.
    public var label: String {
        switch self {
        case .completed: return "Completed"
        case .cancelled: return "Cancelled"
        case .failed: return "Failed"
        case .interrupted: return "Interrupted"
        case .unknown: return "Unknown"
        }
    }
}

/// The turn an iOS Live Activity represents, with an immutable id so a late progress update cannot
/// overwrite a terminal state or a newer turn.
public struct LiveTurnActivity: Equatable, Sendable {
    public let id: UUID
    public let botID: String
    public let sessionID: SessionID?
    public let startedAt: Date

    public init(id: UUID = UUID(), botID: String, sessionID: SessionID?, startedAt: Date) {
        self.id = id
        self.botID = botID
        self.sessionID = sessionID
        self.startedAt = startedAt
    }
}

public struct CompletedLiveTurn: Equatable, Sendable {
    public let id: UUID
    public let botID: String
    public let sessionID: SessionID?
    public let outcome: LiveTurnOutcome
    public let endedAt: Date
    /// The actual assistant text for this turn when already known/streamed. The coordinator
    /// prefers the persisted transcript row and falls back to this rather than a placeholder.
    public let text: String?

    public init(id: UUID, botID: String, sessionID: SessionID?, outcome: LiveTurnOutcome,
                endedAt: Date = Date(), text: String? = nil) {
        self.id = id
        self.botID = botID
        self.sessionID = sessionID
        self.outcome = outcome
        self.endedAt = endedAt
        self.text = text
    }
}

public struct TurnCompletion: Equatable, Sendable {
    public let session: SessionID
    public let text: String
    public let at: Date

    public init(session: SessionID, text: String, at: Date = Date()) {
        self.session = session
        self.text = text
        self.at = at
    }
}

/// Shared application state for both apps.
///
/// One `AppModel` per window (macOS) or per app (iOS). It owns *what the user sees*:
/// the connection chip, the session list, the open transcript, the live approval.
/// It owns no sockets and no JSON — all of that is `HostClientProtocol`.
///
/// Ownership note: this file is the contract between the macOS and iOS screens. Add
/// to it freely; do not rename or remove members without updating both apps.
@MainActor
public final class AppModel: ObservableObject {

    // MARK: Connection

    public enum Connection: Equatable {
        case idle, connecting, connected, reconnecting(attempt: Int), failed(String), offline

        public var label: String {
            switch self {
            case .idle: return "not connected"
            case .connecting: return "connecting"
            case .connected: return "direct"
            case .reconnecting(let n): return "reconnecting (\(n))"
            case .failed(let why): return why
            case .offline: return "offline"
            }
        }

        public var isLive: Bool { self == .connected }

        /// The socket, or the first read over it, gave up. Distinct from "still dialling": a failure
        /// carries a reason, and the launch gate hands the app's own UI the moment one exists rather
        /// than waiting out its deadline for a host that has already answered "no".
        public var isFailed: Bool {
            if case .failed = self { return true }
            return false
        }
    }

    public enum HostAuthorization: Equatable, Sendable {
        /// A health 200 only proves the daemon is up; no authenticated route has answered yet.
        case unknown
        /// An authenticated host route has answered for this scope.
        case authorized
        /// The host answered 401/403 for the current credential. Stop automatic retries; the
        /// account sign-in flow owns recovery. Cached reading stays off for private content.
        case authRequired
    }

    @Published public private(set) var connection: Connection = .idle
    @Published public private(set) var hostAuthorization: HostAuthorization = .unknown
    @Published public private(set) var hostName: String = "dunebot"
    /// Round-trip time of the last `ping`, for the connection chip.
    @Published public private(set) var latencyMS: Int?

    // MARK: Bots

    /// Every bot (Dunebot profile) this host serves, in the host's own order.
    ///
    /// Empty until `loadBots()` succeeds. A host that predates `profiles.list` leaves this empty
    /// and the app falls back to one unscoped session list — degraded, but not broken.
    @Published public private(set) var bots: [Bot] = []
    @Published public private(set) var botsLoading = false
    /// Whether `profiles.list` has *answered* this launch attempt — including answering with an empty
    /// list, and including failing.
    ///
    /// `bots.isEmpty` cannot tell "this host serves no bots" from "nobody has asked yet", and the
    /// launch screen has to know the difference: the first is a usable app, the second is a splash
    /// that should still be up. Reset by `start()`, so a reconnect starts a fresh question.
    @Published public private(set) var rosterAnswered = false
    /// Whether the local device cache has been consulted for this launch/host, so the shell can
    /// appear with whatever this device already holds without waiting for the network.
    @Published public private(set) var localRosterLoaded = false
    /// True when `bots` is the cached roster, not a fresh host answer. Cleared by a fresh roster.
    @Published public private(set) var rosterFromCache = false
    /// When the cached roster was last written, when known — shown beside offline cached data.
    @Published public private(set) var cachedRosterSavedAt: Date?
    /// When the transcript currently painted from disk was saved, when known.
    @Published public private(set) var cachedTranscriptSavedAt: Date?
    /// When the bounded reconnect coordinator will next probe, if it is waiting out a cooldown.
    @Published public private(set) var nextReconnectAt: Date?
    private var probeWasPermanentFailure = false
    /// The bot whose sessions and transcript are on screen. `nil` means "not chosen yet", which
    /// is also what an unscoped `session.list` means.
    @Published public private(set) var selectedBotID: String? {
        didSet {
            guard selectedBotID != oldValue else { return }
            botEpoch &+= 1
            navigationEpoch &+= 1
            // A switch not initiated by beginOpen supersedes its open, even after the watchdog
            // cleared the opening marker while leaving the original host read in flight.
            if openingBotID == nil || openingBotID != selectedBotID {
                openTask?.cancel()
                openTask = nil
                openGeneration &+= 1
                openingBotID = nil
                openStartedAt = nil
                openFailure = nil
                isOpeningConversation = false
            }
            // Drafts belong to the bot they were typed for: park the text for the bot being left
            // and put back whatever is stored for the bot being entered.
            storeDraft(draft, for: oldValue)
            draft = storedDraft(for: selectedBotID)
            // **Every door that changes the selection settles the pill.** There are several of them —
            // `selectBot`, a restore, a reconnect, a delete — and the one that forgot is why the pill
            // printed its fallback word after a switch while the log showed a correct label for the
            // bot before it. Doing it here makes the refresh a property of the selection itself: the
            // remembered name goes up synchronously, then the host is asked again.
            applyCachedModelName(for: selectedBotID)
            modelLabelEpoch &+= 1
            modelLabelTask?.cancel()
            modelLabelTask = nil
            let epoch = modelLabelEpoch
            Task { [weak self] in
                guard let self, self.modelLabelEpoch == epoch else { return }
                await self.loadModelLabel()
            }
        }
    }
    /// The bot whose rows `transcript` currently holds — the model's answer to "whose messages are
    /// these?", which nothing used to ask.
    ///
    /// One transcript serves whichever bot is on screen. Every write that *replaces* it states its
    /// bot and is refused when the answer disagrees, so a late resume for the bot the user left can
    /// no longer be drawn inside the bot they moved to — the report that a bot's window showed
    /// another bot's messages until the app was relaunched. The guard is in the model, not the view:
    /// a window is drawn from `transcript`, and no view can tell whose rows it was handed.
    @Published public private(set) var transcriptOwner: String?
    /// Why the bot directory could not be read. The bot pane says so rather than "no bots".
    @Published public private(set) var botsError: String?
    /// What `GET /v1/bots` answered this launch: the host's own harness-backed bots.
    ///
    /// The engine's roster (`profiles.list`) is one source; this is the other, and it is the only
    /// one that answers on a host with no engine at all. It is *merged* into `bots`, never used to
    /// replace it, so a mixed host shows both and a bot the route lists is sent to over HTTP
    /// (`turnRoutes[bot] = .harness`).
    @Published public private(set) var harnessRoster: [HarnessBot] = []
    /// `GET /v1/harness` as last read: one row per driver, with the version it reports and whether
    /// the image's pin has moved past it.
    ///
    /// **Empty is not "no harnesses".** A host that could not be read leaves this empty *and*
    /// `harnessBoardError` set, and the pane draws that sentence instead of numbers: a version
    /// under a fresh heading is a claim, and an invented claim is worse than no board.
    @Published public private(set) var harnessBoard: [HostHarness] = []
    /// Why the board could not be read, in one line — or `nil` when it was read.
    @Published public private(set) var harnessBoardError: String?
    /// True only after an authoritative harness board arrived for this host. The Settings summary
    /// must not infer "no updates" from a board that was never fetched.
    @Published public private(set) var harnessBoardMeasured = false
    /// A read is in flight. The guard that makes `refreshHarnesses()` cheap to spam.
    @Published public private(set) var harnessBoardLoading = false
    /// Per driver, what the row is doing about its version. Absent is `idle`, so the ordinary state
    /// costs nothing to hold.
    @Published public private(set) var harnessUpdates: [String: HarnessUpdateState] = [:]
    /// The poll behind each running install, kept so closing the pane can stop it.
    private var harnessPollTasks: [String: Task<Void, Never>] = [:]
    /// Whether the host answered `GET /v1/health` — the connection's own question now.
    ///
    /// The relay socket is a channel, not the gate: a host with no engine never sends
    /// `gateway.ready`, so a client that waited for it painted "Not connected" over a host that was
    /// answering HTTP the whole time.
    @Published public private(set) var hostReachable = false

    // MARK: Sessions

    @Published public private(set) var sessions: [SessionSummary] = []
    @Published public private(set) var sessionsLoading = false
    /// Whether `session.list` has answered for the bot that was selected when it was asked.
    ///
    /// The second half of "the app is usable": a roster of names with no session list behind it is
    /// the bot list as it looks while it is still assembling, which is what the launch screen covers.
    @Published public private(set) var sessionsAnswered = false
    @Published public var selectedSessionID: SessionID? {
        didSet {
            if oldValue != selectedSessionID { navigationEpoch &+= 1 }
            // The count describes exactly one conversation. A different id means a different chat —
            // a new one, a re-minted one, a pick in All Sessions — and the number on screen was
            // measured on the previous one, so it goes rather than describing the wrong chat.
            // `nil` is not evidence of a change (a switch clears the id before the new bot's own is
            // restored), so only a concrete, different id drops anything.
            guard let shown = contextUsageSession,
                  let now = selectedSessionID, now != shown else { return }
            contextUsed = nil
            contextMax = nil
            contextUsageSession = nil
            forgetContextUsage(for: selectedBotID, keeping: now)
        }
    }
    /// Sessions this app created that the host has not persisted yet (see `newSession`).
    ///
    /// `session.create` deliberately writes no row until the first prompt, so a draft cannot be
    /// resumed: the host answers `4007 session not found` and the pane used to paint that as a
    /// dead host. Drafts are adopted locally and leave this set once `prompt.submit` has persisted
    /// the row.
    @Published public private(set) var draftSessionIDs: Set<SessionID> = []
    @Published public private(set) var transcript: [TranscriptEntry] = [] {
        didSet { transcriptDidChange(from: oldValue) }
    }
    /// Where "load earlier" continues from, and how many rows the whole conversation holds.
    ///
    /// A long conversation is paged: the host ships only its newest page, because one 3.4 MB
    /// `session.resume` frame is a message iOS refuses to deliver ("Message too long") and the bot
    /// chat then never opens. `earlierCursor` is nil when the transcript on screen is the whole
    /// conversation, so the UI only offers the row when there is something behind it.
    @Published public private(set) var earlierCursor: Int?
    @Published public private(set) var historyTotal = 0
    @Published public private(set) var loadingEarlier = false
    /// Bumped on every prepend, so a view can tell "older rows arrived" from "a new turn landed"
    /// and keep the reading position instead of jumping to the bottom.
    @Published public private(set) var earlierLoads = 0
    /// The row the reader was looking at when a page was prepended (the fold), for re-anchoring.
    @Published public private(set) var earlierAnchor: TranscriptEntry.ID?
    @Published public private(set) var runningSessions: Set<SessionID> = []

    // MARK: Live turn

    /// Live reply/thought frames have their own observation surface. Keep the instance stable
    /// for this window; never forward its objectWillChange to the shared model.
    public let liveTurn = LiveTurnStore()
    public var streamingText: String { liveTurn.streamingText }
    var streamedText: String { liveTurn.streamedText }

    /// Turn/segment keys of the interim commentaries already written into the transcript, so a
    /// re-sent seal does not become a second bubble.
    private var sealedInterimKeys = Set<String>()
    @Published public private(set) var isStreaming = false
    @Published public private(set) var liveActivityTurn: LiveTurnActivity?
    @Published public private(set) var completedLiveActivityTurn: CompletedLiveTurn?
    private var liveTurnLedger = LiveTurnLedger()
    /// Bumped on every new live turn/fresh visit; a late `/turn` snapshot from an older serial
    /// must not clear or overwrite the newer turn's streaming state.
    private var turnSerial = 0

    /// The newest turn the host reported as finished, and the reply it produced.
    ///
    /// The voice loop speaks only this: a completion for a turn it sent, arriving after it asked for
    /// one. Nothing else — not a streamed delta, not a re-open of history — can make the app talk.
    @Published public private(set) var lastCompletion: TurnCompletion?

    /// What each bot is doing, reduced from the events this client already receives.
    ///
    /// One tracker for the whole app: the roster, the chat header, the bot panel and every
    /// transcript row read the same answer through `activity(forBot:)`, so no two of them can
    /// disagree — and none of them re-derives the precedence from `isStreaming` and a tool name.
    /// Live per-bot activity for the avatar. Kept apart from `botActivity` below, which is the
    /// ordering clock (last message per bot) and has nothing to do with what a bot is doing now.
    public let botActivityStore = BotActivityStore()

    /// Read-only compatibility view of the tracker; updates arrive through `botActivityStore`.
    public var botActivityTracker: BotActivityTracker { botActivityStore.tracker }

    /// The wake-up that ends a bot's `done` hold.
    ///
    /// The tracker decides that a finished turn reads `done` for four seconds; nothing redraws when
    /// those seconds pass, so one task per bot clears the hold and publishes the fall to `idle`. It
    /// is cancelled when the next turn starts, which is why a new turn never inherits a stale timer.
    private var doneExpiry: [BotID: Task<Void, Never>] = [:]

    /// Which bot a session belongs to, as far as this launch has seen.
    ///
    /// `apply(_:)` maps an event's session back to its bot with this, so a turn on a bot the user is
    /// *not* looking at still moves that bot's face in the list instead of being dropped by the
    /// "is this the open conversation" guard every branch below applies.
    private var sessionBots: [SessionID: BotID] = [:]

    /// Bot → how many assistant turns wait since this device's mark, as `GET /v1/bots` counted them.
    ///
    /// Kept apart from `unreadCounts` because the engine's preview feed replaces that whole map every
    /// sweep (`readPreviews`), and a harness bot is not in that feed at all: without this the badge a
    /// harness bot had just earned was erased by the next sweep and refilled a moment later.
    private var harnessUnread: [String: Int] = [:]

    /// Session ids the host has used for a conversation this app holds, and the id this model files
    /// that conversation under.
    ///
    /// `session.resume` answers with the host's **runtime** id, which is minted per attach, while the
    /// app stores the durable one. An event can therefore name the conversation this window is
    /// showing by a name it has never seen — the report behind B3, "the sidebar knows, the window
    /// does not": the message was received, previewed and badged, and every branch of `apply(_:)`
    /// returned early because that id was not `selectedSessionID`.
    private var sessionAliases: [SessionID: SessionID] = [:]

    /// The **durable** id for each id this model has held a conversation under.
    ///
    /// A reaction is filed by the durable id — the one the session list shows and a later resume
    /// accepts — because that is the only id both devices know. The runtime id is minted per attach:
    /// the Mac and the phone are attached at different moments, so the same conversation reaches
    /// them under two different strings, and a reaction filed under a runtime id is one the other
    /// device's read can never find.
    ///
    /// Normally `selectedSessionID` is already durable and this lookup is the identity. It is not
    /// after the window adopts a *moved* conversation from an event, whose id is the runtime one.
    private var durableIDs: [SessionID: SessionID] = [:]

    /// Moved session ids already asked about, so one idle id cannot cost a resume per event.
    private var adoptAttempted: Set<SessionID> = []

    /// What this bot is doing, for `BotAvatarView`. The one accessor both shells call.
    public func activity(forBot botID: BotID) -> BotAvatarActivity {
        botActivityTracker.activity(for: botID)
    }

    /// How long the bot's current turn has been going — the clock beside its state word.
    ///
    /// `nil` when there is no turn to time. The start is the tracker's own, anchored to the host's
    /// `started_at` whenever this app learns it (a resume, a foreground return, a reconnect), so the
    /// number is the turn's length and not the time since this window last heard from it.
    public func turnClock(forBot botID: BotID) -> TurnClock? {
        botActivityTracker.turnClock(for: botID)
    }

    /// The model's reasoning for the turn in flight, accumulated **separately** from the reply.
    ///
    /// `thinking.delta` is its own stream on the wire (`{"text"}` — plus an empty `{"text":""}`
    /// heartbeat while the model is still deliberating) and never appears in `message.delta`.
    /// Appending it to `streamingText` would print the model's notes inside the answer, which is
    /// why it was dropped instead of merged; dropping it left reasoning invisible.
    public var reasoningText: String { liveTurn.reasoningText }

    /// Tools called during the turn on screen, in the order they started.
    ///
    /// `tool.start` and `tool.complete` are separate events and a turn can be interrupted between
    /// them, so a start with no matching complete stays `isRunning`. The cards are only *live*
    /// state: at the end of the turn they are flushed into `transcript` as `.tool` rows
    /// (`flushLiveTools`), which is what makes them survive the next resume and keeps them above
    /// the answer instead of under it.
    public let liveToolStore = LiveToolStore()
    public var liveTools: [LiveTool] { liveToolStore.tools }

    /// One step of the running turn in the order it actually happened: a reasoning stretch, or a
    /// tool call. The transcript draws these inline (Thought blocks between tool rows) instead of
    /// parking all reasoning in one block after every tool.
    public enum LiveTurnStep: Identifiable, Equatable {
        case thought(ThoughtSegment)
        case tool(String)

        public var id: String {
            switch self {
            case .thought(let segment): return segment.id
            case .tool(let id): return "tool-\(id)"
            }
        }
    }

    public struct ThoughtSegment: Identifiable, Equatable {
        public let id: String
        public var text: String
        public init(id: String, text: String) {
            self.id = id
            self.text = text
        }
    }

    public var liveTurnSteps: [LiveTurnStep] { liveTurn.liveTurnSteps }

    func noteActivityTool(_ callID: String) { liveTurn.noteActivityTool(callID) }

    public struct LiveTool: Identifiable, Equatable {
        /// `tool_id` from the wire — the identity `tool.complete` matches against.
        public let id: String
        public var name: String
        public var input: String
        public var output: String?
        public var isRunning: Bool
        public var durationMS: Int?

        /// One line of present-tense words for this call, e.g. "running npm test" or
        /// "reading package.json" — what the status row beside the bot's face says right now.
        public var phrase: String { ToolPhrase.phrase(name: name, input: input) }

        public init(id: String,
                    name: String,
                    input: String = "",
                    output: String? = nil,
                    isRunning: Bool = true,
                    durationMS: Int? = nil) {
            self.id = id
            self.name = name
            self.input = input
            self.output = output
            self.isRunning = isRunning
            self.durationMS = durationMS
        }
    }

    // MARK: Model and context

    /// What the host says it is running, for the header chip.
    ///
    /// `model.options` names the running model at the top level (`model` + `provider`:
    /// `deepseek-v4.1-flash` / `opencode-go`); `providers[0].models[0]` is only the first entry of
    /// the menu, and on this host that is an Anthropic model the app was never using.
    @Published public private(set) var modelLabel: String?

    /// The provider beside it (`opencode-go` for `deepseek-v4.1-flash`), as the host named it.
    ///
    /// Kept apart from the label because the composer's chrome prints `provider/model`, and the
    /// label the host sends is the model alone. Nil whenever `modelLabel` is: a provider with no
    /// model is not a model name, and the line shows nothing rather than half of one.
    @Published public private(set) var modelProvider: String?

    /// What the pill last learned about each bot, so a switch never has to show nothing.
    ///
    /// The read is async and the switch is not: `modelLabel` is cleared the instant the pane resets,
    /// and the answer for the newly selected bot only arrives a round trip later — with the pill
    /// printing its fallback word in between, and, if the read is refused at that moment, for good.
    /// Remembering the answer per bot makes the switch synchronous: the pill shows what this bot's
    /// model was the last time anyone asked, and the fresh read only corrects it. Keyed by bot id, so
    /// two bots never share an answer — the bug that started this.
    private var cachedModelNames: [String: (label: String?, provider: String?)] = [:]

    /// Why the pill shows what it shows, when the answer was not simply the host's binding — the
    /// reason the binding could not be read, or which fallback spoke. Drawn as the pill's tooltip.
    @Published public private(set) var modelLabelNote: String?

    /// Tokens the context held after the last completed turn, and the window it is filling.
    ///
    /// The only place the host reports this is `message.complete`'s `usage` — no call the app makes
    /// when it *opens* a bot carries it (`session.resume` decodes rows, an inflight turn, requests,
    /// a cursor and a total; `session.list` rows carry a title, a preview and a message count). So a
    /// fresh launch used to show the model with no count until a turn finished, which is the
    /// complaint this pair answers: the last number the host gave is kept per bot on disk and put
    /// back the instant the bot opens (see `restoreContextUsage`), never computed from anything.
    @Published public private(set) var contextUsed: Int?
    @Published public private(set) var contextMax: Int?

    /// Tokens this conversation has spent, as the host totals them (`GET /v1/bots/{bot}/usage` and
    /// the `usage` block on a turn's final frame). `nil` means "the host has not said"; `0` is a
    /// measurement the host made ("nothing has run here yet"), and the row prints it — a measured
    /// zero that stands from the first paint is what keeps the count from appearing out of nowhere
    /// and nudging the row when the first turn lands.
    ///
    /// Kept apart from `contextUsed`/`contextMax` on purpose: those are a *window* (how full the
    /// context is, against a limit), and this pair is a *sum* (what the conversation has cost). A
    /// harness host reports one and not the other, so merging them would make one of the two a lie.
    @Published public private(set) var sessionTokens: Int?
    /// The turn that just landed, so the composer can show `+1.2k` beside the conversation's total.
    /// Cleared when the next send starts: a `+` that outlived its turn would describe the wrong one.
    @Published public private(set) var turnTokens: Int?

    /// The last `usage` the host reported for a bot, with the conversation it described.
    ///
    /// The session id travels with the numbers on purpose: a count restored for a conversation the
    /// bot no longer owns would describe a different chat, so a restored value is only shown while
    /// the session on screen is still the one it was measured on (`contextUsageSession`), and the
    /// record is dropped the moment a different conversation is selected.
    private struct ContextUsageRecord: Codable, Equatable {
        var session: SessionID
        var used: Int
        /// 0 when the host sent no `context_max` — the row then reads `394k Tokens` rather than
        /// claiming a limit it was never given.
        var max: Int
    }

    /// Per bot, so a number can never appear under another bot's name.
    private var contextUsageRecords: [String: ContextUsageRecord] = [:]
    /// The conversation the pair on screen describes. Nil when nothing is being claimed.
    private var contextUsageSession: SessionID?

    /// A compaction is running on the host. It is a real model turn, so the UI shows a quiet note
    /// rather than a spinner — and nothing may start a second one while it runs.
    @Published public private(set) var isCompressing = false
    /// One-line outcome of the last compaction, for the conversation header. Not an error, so it
    /// does not go in `lastSendError`.
    @Published public private(set) var compactionNotice: String?

    /// A compaction whose answer never reached this process because the socket went away first.
    ///
    /// Compacting is **host work**, not a phone-side request: measured 74 s, 123 s and 163 s on this
    /// profile. iOS suspends the socket the moment the app leaves the foreground (the bridge logs
    /// `client_closed` / 1001 about 200 ms after the request), so a compaction asked for and then put
    /// in a pocket threw `Software caused connection abort` at the user while the host was happily
    /// working. This record is what makes the difference between "the host refused" and "the answer
    /// had nowhere to land": it keeps the state alive across the reconnect and is settled by the next
    /// transcript that differs, or by patience running out.
    private struct CompactionWait {
        let session: SessionID
        let entriesBefore: Int
        let totalBefore: Int
        let startedAt: Date
    }
    private var compactionWait: CompactionWait?
    /// True while the running compaction's answer is known to have been lost with its socket, so a
    /// reconnect settles it. A refresh during a *live* request must never settle anything: the
    /// transcript may change for other reasons and the compaction has not started yet.
    private var compactionAnswerLost = false
    private var compactionWatchdog: Task<Void, Never>?

    /// How long a compaction may stay unaccounted for before the app stops pretending it knows.
    ///
    /// The slowest measured compaction on this host is 163 s; five minutes is comfortably past it and
    /// still short enough that nobody stares at a spinner for an afternoon.
    public static let compactionPatience: TimeInterval = 300

    /// Cached rows for `visibleTranscript`, maintained instead of rebuilt.
    ///
    /// The transcript is read on every body pass — the list, the search field, the context gauge —
    /// and re-filtering it each time showed up as avoidable work on long conversations. A page
    /// landing invalidates it, and the invalidation used to cost three whole-array filters over the
    /// 6,400 rows already on screen; the cache now splices the page on (see
    /// `TranscriptVisibilityCache`). The flags are part of its key, so a switch that hides tool
    /// calls does not keep serving the old rows.
    private var visibleTranscriptCache = TranscriptVisibilityCache()

    /// The ids in `transcript`, maintained on every change.
    ///
    /// `loadEarlierHistory` de-duplicates a page against what is already drawn, and it used to
    /// build `Set(transcript.map(\.id))` for every page — 6,400 string hashes on the main actor for
    /// each 400-row page that landed. The set is now a row of bookkeeping in `transcriptDidChange`.
    private var transcriptIDs: Set<String> = []

    /// What the last change to `transcript` was. Read by the views' caches so they can skip a walk
    /// of the whole conversation; see `TranscriptSplices`.
    public private(set) var transcriptSplice: TranscriptSplice = .replaced

    /// Bumped every time the transcript's rows are *replaced* in place — a resume's re-read of the
    /// open conversation, an attachment-decoration pass, a cache paint with missing attachments
    /// filled in. Ids alone cannot see such a rewrite: it can keep the count, the first id and the
    /// last id, and a transcript classified `.unchanged` would leave every cache (`visibleTranscript`
    /// and both shells' row caches) serving the old, undecorated rows forever — which is why a
    /// picture sent from one device could fail to appear on the other after a paged resume.
    public private(set) var transcriptGeneration: UInt64 = 0
    /// What `transcriptDidChange` last saw, so the next change can tell a bump from the ordinary
    /// appends and page loads that arrive in between without one.
    private var transcriptGenerationSeen: UInt64 = 0

    /// Write rows the model has just rewritten in place, and say so.
    ///
    /// Every replacement of the transcript — as opposed to a turn appending to its end or a page
    /// landing in front of it — goes through this, so the bump and the assignment cannot drift apart
    /// and no adopt site can quietly skip the generation.
    private func replaceTranscript(_ entries: [TranscriptEntry]) {
        transcriptGeneration &+= 1
        transcript = entries
    }

    /// Keeps the derived state in step with `transcript` in one place, so no call site has to
    /// remember which caches exist.
    private func transcriptDidChange(from old: [TranscriptEntry]) {
        historicalTaskBoardMemo.invalidate()
        let sameGeneration = transcriptGeneration == transcriptGenerationSeen
        let splice = TranscriptSplices.detect(previous: old, entries: transcript,
                                              sameGeneration: sameGeneration)
        transcriptGenerationSeen = transcriptGeneration
        transcriptSplice = splice
        switch splice {
        case .appended(let count):
            for entry in transcript.suffix(count) { transcriptIDs.insert(entry.id) }
        case .prepended(let count):
            for entry in transcript.prefix(count) { transcriptIDs.insert(entry.id) }
        case .unchanged:
            break
        case .replaced:
            transcriptIDs = Set(transcript.map(\.id))
        }
    }

    /// Bumped every time a reconnect re-reads the open transcript in place.
    ///
    /// The rows are *replaced*, not cleared and refilled, so the scroll view keeps its offset — which
    /// is why a foreground left the reader somewhere in the middle of a chat instead of at its end.
    /// The shell watches this and lands at the newest message, the same rule as opening the thread.
    @Published public private(set) var transcriptReloads = 0

    /// The last transcript this process saw for each session, painted the instant a chat is opened.
    ///
    /// Opening a conversation resumes it on the host, and on this box a long one is ~4 s of agent
    /// spin-up before a single row arrives — during which the screen used to be empty. These rows are
    /// what the user was just looking at, so drawing them first (and replacing them with the host's
    /// answer when it lands) turns that wait into a refresh rather than a blank pane. Memory only:
    /// the host is the authority, and a stale cache must never survive a launch.
    private var recentTranscripts: [SessionID: RecentTranscript] = [:]
    /// LRU order for `recentTranscripts`. The cache must stay small: entries carry whole
    /// transcripts, and the attachment vault already owns the image bytes a row needs to draw.
    private var recentTranscriptOrder: [SessionID] = []

    /// Rows kept per session: enough to fill a screen and its scroll-back, nothing more.
    private struct RecentTranscript {
        let entries: [TranscriptEntry]
        /// The host's own paging cursor (`session.history` takes a row id), kept so a cached page can
        /// still load its older half before the resume lands.
        let earlierCursor: Int?
        let total: Int
    }

    // MARK: Preferences

    /// Every one of these is persisted under its own key so the two apps and every window agree.
    @Published public var showReasoning: Bool {
        didSet { Self.defaults.set(showReasoning, forKey: Keys.showReasoning) }
    }
    /// Whether the chat draws a card for every command the bot runs — and the card's output with it.
    ///
    /// Off means the cards are not rows of the conversation at all. It used to hide only the body,
    /// which read as the switch doing nothing. The defaults key keeps its old name so an existing
    /// install's choice is honoured rather than silently reset.
    @Published public var showToolCalls: Bool {
        didSet { Self.defaults.set(showToolCalls, forKey: Keys.showToolCalls) }
    }

    /// **Settings → "Start a new chat after"**: the ceiling a bot's one conversation is rolled at.
    ///
    /// Stored as the raw choice (`0` = Never, see ``BotChatCeiling``) so the settings row can show
    /// exactly what the owner picked. Written straight through on change — the roll reads this
    /// property at the moment of the open, so a new value takes effect on the next open with no
    /// restart, and no other state has to be told about it.
    @Published public var botChatCeiling: Int {
        didSet {
            let settled = BotChatCeiling.sanitised(botChatCeiling)
            Self.defaults.set(settled, forKey: Keys.botChatCeiling)
            if settled != botChatCeiling {
                // Refused rather than written: a value the row cannot show is one the owner cannot
                // undo, so the picker snaps back to a real choice.
                botChatCeiling = settled
            }
        }
    }

    /// The ceiling the roll actually applies, `nil` when the owner chose Never.
    var botChatLimit: Int? { BotChatCeiling.limit(from: botChatCeiling) }
    enum Keys {
        static let showReasoning = "dunebot.showReasoning"
        static let reasoningExpanded = "dunebot.showReasoningExpanded"
        static let showToolCalls = "dunebot.showToolOutput"
        /// One stored session id per bot — the endless-chat contract (`docs/ENDLESS-CHAT.md` §2).
        static let endlessSessionPrefix = "dunebot.endlessSession."
        /// The archived Bot Chats rolled out of the way, one JSON document per bot, newest first.
        ///
        /// Per bot and per device: the host's own `session.list` hides an archived row, so this
        /// document is the only index of the conversations a roll moved aside. It is written by the
        /// roll and never by anything else, and it has no delete.
        static let previousChatsPrefix = "dunebot.previousChats."
        /// "Start a new chat after" — the owner's ceiling, per app (see `BotChatCeiling`).
        ///
        /// A `UserDefaults` value rather than a host one on purpose: it is a preference about how
        /// *this* app behaves, and the phone is allowed a smaller chat than the Mac.
        static let botChatCeiling = BotChatCeiling.key
        /// A roll this device has begun but not finished recording, per bot (see `beginRollJournal`).
        static let rollJournalPrefix = "dunebot.rollJournal."
        /// The id this device reset, until something newer is published. The bridge's PUT has no
        /// "clear" (`bot_sessions.py`: a null is a 422, "never a delete"), so without this a reset
        /// device would adopt the very conversation it just forgot on its next open.
        static let endlessResetPrefix = "dunebot.endlessSessionReset."
        /// Banners for a reply in a chat that is not on screen. Stored as an object, not a bool:
        /// an unset key must mean "on" for a fresh install, and `defaults.bool` answers `false`.
        static let replyNotifications = "dunebot.notifications.enabled"
        static let notifiedPrefix = "dunebot.notified."
        /// One bot list per host: a bot quieted on the Mac is not necessarily quiet on the phone,
        /// but the same bot has to stay quiet on the device that muted it.
        static let mutedNotificationPrefix = "dunebot.notifications.muted."
    }

    /// The one defaults store both apps and the phone's background refresh read.
    ///
    /// Public because `ReplyBackgroundRefresh` runs with no window and no `AppModel`: the marks it
    /// compares against are the very ones the model wrote, so it must not keep a second copy.
    public static let defaults = UserDefaults.standard

    // MARK: Cache

    /// What this device keeps on this host, and how much of it there really is.
    ///
    /// Both apps read these three values from here, so the Mac's Caching tab and the phone's Caching
    /// screen cannot disagree about a switch or a number. The store itself is `DuneKit`'s — the
    /// model only publishes what it says, because the state that matters lives on disk.
    @Published public private(set) var cachePreferences = CachePreferences.standard
    @Published public private(set) var cacheUsage = CacheUsage.empty
    /// Whether `cacheUsage` is a real measurement for the current host. A fresh or host-switched
    /// model shows unknown rather than pretending the disk total is zero.
    @Published public private(set) var cacheUsageMeasured = false
    private var cacheStateLoading = false
    /// Which cache store owns the in-flight measurement. A host switch starts its own instead of
    /// joining (or being dropped by) the previous host's read.
    private var cacheStateLoadingStore: ObjectIdentifier?
    private var cacheGeneration = 0
    private var harnessBoardLoadingGeneration: Int?
    private var lastCacheMeasure: Date?
    /// True while a reset is being applied; the screen disables the destructive button rather than
    /// letting a second reset race the first. The switches and the limit are not gated: they are
    /// absolute writes that the store serialises, and dropping one would lose the user's choice.
    @Published public private(set) var cacheBusy = false

    /// The device's copy of what the host already said. Read-through only: the host stays the
    /// authority, so this is consulted when a read fails and refreshed whenever one succeeds.
    ///
    /// **Per host.** A phone can hold more than one saved host, and the directory this points at is
    /// chosen when one is opened: two hosts mean two copies, and a transcript from one can never be
    /// painted over the other's. `pointCache(at:)` is the one move between them.
    private var diskCache: DuneCacheStore
    /// Scope for local preferences/pins/read marks/drafts (origin+account via pointCache; the
    /// hostName in unit tests). Kept separate from the editable display label.
    private var storageScope: String
    private var localRosterHydrated = false
    private var localRosterGeneration = 0
    private var rosterReadFailed = false
    private var rosterAnswerWasAuthoritative = false
    /// A destination includes the host cache instance, not just a session id. Pending writes for
    /// one destination replace older snapshots; writes and discards still serialize across hosts.
    private struct CacheWriteKey: Hashable {
        let store: ObjectIdentifier
        let session: SessionID
    }
    private let cacheWrites = LatestCacheWriteQueue<CacheWriteKey>()

    // MARK: Questions the agent is blocked on

    @Published public private(set) var pendingRequests: [ServerRequest] = []

    /// True while a conversation is being resumed from the host and there is nothing to show yet.
    ///
    /// Switching bots used to clear the pane and then wait for a round trip, which the view painted
    /// as "Start the conversation with …" — a lie about a conversation that exists. This flag lets
    /// the pane say what is actually happening, and it is false the moment anything is on screen.
    @Published public private(set) var isOpeningConversation = false

    // MARK: One open at a time

    /// The bot whose open is in flight, or `nil`.
    ///
    /// A row tap starts an open; the row reads this to show that its tap landed, and a second tap on
    /// the *same* row while this is set is nothing at all. That is the whole answer to "if I keep
    /// tapping it crashes": a tap storm used to start one `Task` per tap, each of them pushing its
    /// own screen and each of them capturing/resetting/resuming the one shared transcript.
    @Published public private(set) var openingBotID: String?

    /// Why the last open did not finish, for the conversation to say out loud beside a Retry.
    ///
    /// The host answers `session.resume` on a 120-second timer, and a resume that queues behind a
    /// launch sweep (or an agent build) can be silent for longer than anyone will wait without
    /// pressing something. A deadline and this value are how that wait stops being a frozen pane.
    public struct OpenFailure: Equatable {
        public var botID: String
        public var message: String
        public var timedOut: Bool
    }
    @Published public private(set) var openFailure: OpenFailure?

    /// The open in flight, so a newer open can cancel it and a disappearing screen can too.
    private var openTask: Task<SessionID?, Never>?
    /// When each bot was last asked to pre-warm, so one conversation asks once.
    ///
    /// Every open of a conversation and every return to the foreground calls the route, and without
    /// this a minute of ordinary use asked a dozen times for the same bot: twelve requests whose
    /// only product was a log line, while the host answered `already_warm` behind them. The window is
    /// the daemon's own comfort zone (`DUNE_HARNESS_WARM_IDLE`, five minutes), so a repeat inside it
    /// could not have opened anything anyway.
    private var prewarmedAt: [String: Date] = [:]
    /// How long one bot's pre-warm is taken as still holding. See `prewarmedAt`.
    static let prewarmRepeatWindow: TimeInterval = 300
    /// Which open the state above belongs to. A late answer from a superseded open must not clear
    /// the newer one's state.
    private var openGeneration = 0
    /// Bumped by every user open, so the launch sweep can tell that somebody is waiting.
    private var userOpenGeneration = 0
    /// The launch sweep's own task, so a tap can stand the walk down immediately.
    ///
    /// The sweep is not an annoyance that can simply be skipped for one iteration: it is a chain of
    /// `session.resume` calls on the one socket, and the host answers those one at a time. Cancelling
    /// the task is the closest a client can get to a priority queue — an open never queues behind
    /// the *rest* of the roster, only behind the single warm already on the wire, which the sweep's
    /// own measurements put at 0.03–0.7 s. Nothing is lost by abandoning the walk: every bot it has
    /// not reached is just a bot whose cache stays as it was.
    private var prefetchTask: Task<Void, Never>?
    /// The background fill of older pages after a windowed resume (see `scheduleHistoryBackfill`).
    private var backfillTask: Task<Void, Never>?
    /// The bot the fill belongs to, so a screen going away only stops *its own* fill.
    private var backfillBotID: String?
    /// Bumped whenever the transcript is replaced outright, so a decoration pass computed against
    /// older rows cannot land on newer ones.
    private var decorationGeneration = 0
    /// How long the host gets before the pane offers a Retry.
    ///
    /// Short on purpose: the cached rows are already on screen, so a wait longer than this is
    /// indistinguishable from a broken screen. Nothing is abandoned — the call is left running and
    /// a late answer still fills the chat — but the screen stops looking frozen and says so.
    public static let openDeadline: TimeInterval = 12

    /// When the open on screen began, so the pane can say how long it has been waiting.
    ///
    /// A resume of a long conversation is a real wait — the host builds the whole transcript
    /// (measured 6.2 s and 7.5 MiB for 6,778 rows) and its own retries used to queue behind each
    /// other. A spinner with no number is indistinguishable from a frozen app, so the pane counts.
    @Published public private(set) var openStartedAt: Date?

    /// How long a wait is "normal" before the pane explains itself in words as well as a spinner.
    public static let slowOpenNotice: TimeInterval = 4

    /// What a bot's conversation looked like the last time it was on screen.
    ///
    /// Switching bots has to clear everything the previous bot left behind (its transcript under
    /// another bot's name is worse than a blank pane), so the old behaviour was: wipe, then wait
    /// for `resumeSession` to answer — 1–2 s of an empty chat every single time, including going
    /// back to a conversation that was on screen five seconds earlier. Almost none of that state
    /// changed while it was away. Keeping one snapshot per bot turns the switch into a paint, with
    /// the round trip demoted to a silent refresh that replaces it when it lands.
    public struct ConversationSnapshot {
        public var sessionID: SessionID
        public var entries: [TranscriptEntry]
        public var earlierCursor: Int?
        public var historyTotal: Int
        public var openRequests: [ServerRequest]
        public var contextUsed: Int?
        public var contextMax: Int?
    }

    private var conversationCache: [String: ConversationSnapshot] = [:]
    /// Which session the host calls each bot's Bot Chat, so a switch is a resume and not a lookup plus a
    /// resume.
    private var canonicalChatIDCache: [String: SessionID] = [:]
    private var canonicalChatIDStamp: [String: Date] = [:]
    /// Long enough for the taps in one sitting, short enough that a Bot Chat retired on another device
    /// is picked up within the minute.
    static let canonicalChatIdentityFreshness: TimeInterval = 60
    /// One sweep at a time: a second launch trigger while the first is still walking the roster would
    /// read every bot twice.
    private var isPrefetching = false
    /// When each snapshot was taken, so a return visit inside `conversationCacheFreshness` can be
    /// answered from the cache without asking the host at all.
    private var conversationCacheStamp: [String: Date] = [:]
    /// How long a cached conversation is trusted without a round trip.
    ///
    /// Returning to a chat you left seconds ago should be instant, and the live socket already
    /// appends anything the bot says while you are away — so a resume inside this window buys
    /// nothing and costs a visible reload. Longer than this, the host is asked and the snapshot is
    /// refreshed in place.
    public static let defaultCacheFreshness: TimeInterval = 120
    /// The instance's window; a test sets it to zero to exercise the resume path, and a future
    /// setting could let a person choose it.
    public var conversationCacheFreshness: TimeInterval = AppModel.defaultCacheFreshness
    /// Bots in the order they were last *left*, so the cache can shed the oldest instead of growing
    /// with every bot the user ever clicked. Eight transcripts of a few hundred rows is small;
    /// unbounded is not.
    private var conversationCacheOrder: [String] = []
    /// A warmed snapshot costs one page of rows, so the cache covers a whole roster rather than the
    /// first eight bots: with eight, half of a sixteen-bot roster cold-started on every launch and
    /// switching to one of them still cost a full load.
    private static let conversationCacheLimit = 24

    /// The cache's bound, for the test that proves it is enforced — read from here so a change to the
    /// limit cannot silently stop the test from exercising eviction.
    static var conversationCacheLimitForTesting: Int { conversationCacheLimit }

    /// The host's newest-message stamp each snapshot already contained, per bot.
    ///
    /// Two clocks are compared all over this model — the device's and the host's — and comparing
    /// them is how a fast phone ends up either pinned to its cache for good or reloading every bot
    /// on every look. This map holds a *host* stamp and is only ever compared with another host
    /// stamp, which makes "has the host written since I took this snapshot?" a question with an
    /// honest answer.
    private var conversationCacheHostStamp: [String: Date] = [:]

    /// Whether each snapshot was read off the host (the launch sweep) rather than captured from a
    /// transcript already on screen.
    ///
    /// The difference is what licenses keeping a cached conversation without a resume. A sweep read
    /// is the host's state at the moment it was taken, so an unreported preview stamp does not mean
    /// "something new". A captured transcript carries only the stamp of the rows it contains, so an
    /// unknown host stamp means the host *may* have written since — and a reply that arrived while
    /// the owner was away then stays invisible for the whole freshness window, which is the reported
    /// "message arrived, the thread does not show it until I switch away and back".
    private var conversationCacheReadFromHost: [String: Bool] = [:]
    private var lastCacheMissBot: String?
    private var lastCacheMissVisit = -1
    private var lastRestoreAttemptBot: String?
    private var lastRestoreAttemptVisit = -1

    /// The host's newest-message stamp the transcript on screen already contains, per bot.
    ///
    /// The same fact for the open conversation: the re-read in `reconcileOpenChatWithHost` happens
    /// exactly when a sweep reports a stamp newer than this one.
    private var transcriptHostStamp: [String: Date] = [:]

    /// Sessions the host has said something about while this client was looking elsewhere.
    ///
    /// Every live branch in `apply(_:)` returns early for a session that is not on screen, and that
    /// is right — the transcript belongs to one bot. What was missing is the *record* that the other
    /// session moved. Without it a cached conversation could not tell "nothing has happened since I
    /// left" from "a reply landed and the event was dropped", and it answered the second case with a
    /// two-minute-old snapshot while the list row and the banner had already announced the reply
    /// (reported 2026-11-16: "the bot list and the notification know, the chat loads much later").
    private var unseenSessions: Set<SessionID> = []
    /// A queued re-read of the open conversation, triggered by a content event for a session this app
    /// could not place (see `apply`). One at a time: a burst of deltas must not become a burst of reads.
    private var pendingOpenRefresh: Task<Void, Never>?
    /// Whether a re-read of the open conversation is in flight (`refreshOpenConversation`). A second
    /// request is dropped rather than queued: the read that is running answers the same question.
    private var openRefreshInFlight = false
    private var unseenSessionOrder: [SessionID] = []
    /// Bounded: an app left running must not accumulate every session the host ever mentioned.
    private static let unseenSessionLimit = 32

    // MARK: Composer

    /// Last message exchanged per bot, so the list can order by real activity rather than by
    /// whichever chat was merely opened. Persisted per host: it is a UI fact, not host state.
    @Published public private(set) var botActivity: [String: Date] = [:]
    /// The bot whose conversation is on screen right now; `nil` while the list is showing.
    @Published public private(set) var visibleBotID: String?
    /// Bots with a reply the user has not looked at yet. Local, like the rest of the list state.
    @Published public private(set) var unreadBots: Set<String> = []

    /// The first line of each bot's newest message, for the bot list's third line.
    ///
    /// Only the host knows this: a bot the user has not opened has no transcript on this device,
    /// and `session.list` answers a `preview` — the newest message, flattened. Keyed by bot id so
    /// a switch never shows one bot's line under another's name.
    @Published public private(set) var botPreviews: [String: String] = [:]
    /// Raw newest-message text for the attributed iOS preview; `botPreviews` stays the plain
    /// accessible/search/notification projection.
    @Published public private(set) var botPreviewRaw: [String: String] = [:]

    /// How many turns each bot wrote after this device last looked at it.
    ///
    /// Absent and zero are the same thing: nothing waiting. The count comes from the host (it reads
    /// the profile's message table), so it survives the app being closed — a badge that only counted
    /// what this device happened to witness would be empty every morning.
    @Published public private(set) var unreadCounts: [String: Int] = [:]

    /// Whether a reply on a bot that is not on screen earns a banner and a Dock/app-icon badge.
    ///
    /// Default on: the whole point of the badge is to be told. A user who turns it off keeps the
    /// in-app counts and loses only the platform layer — the two are deliberately separate, so
    /// silencing banners does not also blind the bot list.
    @Published public private(set) var replyNotificationsEnabled: Bool = true

    /// Bots the user quieted. Per host, because a bot's name means nothing on another host.
    @Published public private(set) var mutedNotificationBots: Set<String> = []

    /// Where a platform posts the banner: set by each shell (a `UNUserNotificationCenter`
    /// wrapper on macOS and iOS), nil in tests and previews.
    ///
    /// Delivery, not decision: whether a reply is worth a banner is `ReplyNotificationPolicy`'s
    /// call, made here, so the Mac and the phone cannot disagree about it.
    public var replyNotificationSink: ((ReplyNotification) -> Void)?
    /// The shell reports foreground/active scene state. A selected chat in a backgrounded or
    /// locked app is not being read: completion notifications still fire for it.
    public var isAppActive: Bool = true
    /// Called when a conversation is actually read/marked read so delivered local alerts clear.
    public var replyNotificationRead: ((String) -> Void)?
    /// A request just landed for a bot (the phone posts an actionable notification when inactive).
    public var pendingRequestRaised: ((ServerRequest, BotID) -> Void)?
    /// A request was answered, declined or withdrawn on any surface (the phone clears its notice).
    public var pendingRequestCleared: ((ServerRequestID) -> Void)?

    /// Identities already handed to the sink, newest last and bounded. A reply reported twice —
    /// by the previews sweep and again by a later refresh — must not buzz twice.
    private var notifiedIdentities: [String] = []

    /// When each bot's newest message landed, by the host's clock. The list shows it beside the
    /// third line: without a time, "the brief from 06:30" and "the one from last Tuesday" look
    /// identical in a row that has room for one sentence.
    @Published public private(set) var botPreviewTimes: [String: Date] = [:]
    /// Hidden bots disappear from the list without touching the host: this is a view preference.
    @Published public private(set) var hiddenBots: Set<String> = []

    /// Bots the user pinned to the top of the list on this host. Like activity this is a UI
    /// preference, not host state, so it is persisted per host in UserDefaults. Several pins keep
    /// the host's order among themselves; anything unpinned stays in activity order.
    @Published public private(set) var pinnedBots: Set<String> = []

    /// Unsent composer text. The text lives in its own observable store so a keystroke does not
    /// invalidate every view observing this model; the composer's host view is its only subscriber.
    /// Per-bot parking still runs through `storeDraft` via the store's change callback.
    public let composerDraft = ComposerDraftStore()

    /// Read and restore the draft without publishing `AppModel.objectWillChange`. Programmatic
    /// writers keep using this accessor; SwiftUI binds through `composerDraft`.
    public var draft: String {
        get { composerDraft.draft }
        set {
            guard composerDraft.draft != newValue else { return }
            composerDraft.draft = newValue
        }
    }
    /// Picked but not yet sent. Held locally so a cancelled composer leaves nothing on the host.
    @Published public private(set) var pendingAttachments: [PendingAttachment] = []
    @Published public private(set) var sending = false

    /// Set when a send failed, so the UI can offer "retry" instead of losing the draft.
    @Published public private(set) var lastSendError: String?

    // MARK: Queue action state (I01)

    public enum QueueActionKind: String, Sendable, Equatable {
        case edit, delete, promote
    }

    public struct QueueOperationInFlight: Equatable, Sendable {
        public let kind: QueueActionKind
        public let row: Int64
        public let entryID: String
        public let token: UUID
    }

    /// A queue operation's own failure/notice state. Never placed in `lastSendError`, whose Retry
    /// sends the composer draft: one failed removal must never turn into a duplicate send.
    public struct QueueActionFailure: Identifiable, Equatable, Sendable {
        public let id: UUID
        public let kind: QueueActionKind
        /// Human-readable primary sentence, never truncated by the view.
        public let message: String
        /// The host's own sentence, kept separate and readable.
        public let detail: String?
        /// Label for an explicitly safe retry, e.g. "Retry removal"; nil means no retry button.
        public let retryLabel: String?
        public let canRefresh: Bool
        /// Text the person may explicitly copy into the composer as a new message (never automatic).
        public let copyText: String?
        public init(id: UUID = UUID(), kind: QueueActionKind, message: String, detail: String?,
                    retryLabel: String?, canRefresh: Bool, copyText: String?) {
            self.id = id
            self.kind = kind
            self.message = message
            self.detail = detail
            self.retryLabel = retryLabel
            self.canRefresh = canRefresh
            self.copyText = copyText
        }
        public var canRetry: Bool { retryLabel != nil }
    }

    @Published public private(set) var queueActionFailure: QueueActionFailure?
    @Published public private(set) var queueOperationInFlight: QueueOperationInFlight?
    /// Set only after a queued row was definitively removed by Edit; the screen owns draft safety.
    @Published public private(set) var queuedEditedText: String?

    private struct QueueTarget: Equatable, Sendable {
        let bot: String
        let row: Int64
        let entryID: String
        let text: String
        let session: String
        let cacheGeneration: Int
        let botEpoch: Int
        let openGeneration: Int
        let navigationEpoch: Int
    }

    private enum QueueReconcileOutcome: String {
        case stillQueued, promoted, gone, failed, stale, unknown
    }

    private var lastQueueTarget: QueueTarget?
    private var lastQueueKind: QueueActionKind?
    /// Test hook: reads the authoritative transcript page for queue reconciliation without a
    /// live `botEvents` connection. Production leaves this nil and uses `botEvents.transcript`.
    var queueTranscriptReader: ((String, Int) async throws -> HarnessTranscript)?
    // Deterministic suspension points for send recovery tests; production uses the host routes.
    var sendTurnWriter: ((SessionID, String) async throws -> Void)?
    var sendAttachmentUploader: ((PendingAttachment, String) async throws -> HarnessAttachment)?
    private var sessionActivityRevision: [SessionID: UInt64] = [:]
    private var sendOperationID: UUID?

    func applySendEventForTesting(_ event: ClientEvent) async { await apply(event) }

    /// Test-only seed for queue operations. Sets the visible route/transcript coherently so the
    /// failure and retry paths can be exercised against a scripted host.
    func installQueueFixtureForTesting(bot: String, session: SessionID,
                                       entries: [TranscriptEntry]) {
        selectedBotID = bot
        selectedSessionID = session
        transcript = entries
        transcriptOwner = bot
        transcriptReloads += 1
    }

    private let client: HostClientProtocol
    /// The slow clock that asks the host what the bots nobody is looking at have said.
    private var unreadSweepTask: Task<Void, Never>?
    /// Bumped whenever the selected bot changes. An in-flight `session.list` compares it before
    /// publishing, so a slow answer for the bot we left cannot overwrite the bot we are on.
    private var botEpoch = 0
    /// Also advance when the selected session changes: equality of bot IDs alone does not
    /// distinguish A → B → A while an old request is suspended.
    private var navigationEpoch = 0

    private func navigationOwns(_ epoch: Int, bot: BotID?) -> Bool {
        epoch == navigationEpoch && bot == selectedBotID
    }

    private func navigationIsCurrent(_ epoch: Int, bot: BotID?) -> Bool {
        !Task.isCancelled && navigationOwns(epoch, bot: bot)
    }

    /// The same rule for the composer's model pill: one counter per `loadModelLabel` call, and an
    /// answer is published only by the newest one. Two bots means two catalogue reads in flight, and
    /// the slower one arriving last used to print bot A's model on bot B's pill.
    private var modelLabelEpoch = 0
    private var modelLabelTask: Task<Void, Never>?

    // MARK: Reactions

    /// The open conversation's reactions, keyed by ``ReactionKey/storageKey``.
    ///
    /// The host owns these now, so a reaction set on the Mac appears on the phone (`reaction.updated`
    /// on the socket) instead of living in one device's `@AppStorage` under a menu that offered to
    /// remove a "**local** reaction". Only the conversation on screen is held: one map, replaced
    /// when the bot or the session changes.
    @Published public private(set) var reactions: [String: String] = [:]
    /// The device's own document, kept for the one job it still has — the unpaired app.
    private let reactionLocal: ReactionLocalStore
    /// The read that fills `reactions`, cancelled when the conversation moves.
    private var reactionsTask: Task<Void, Never>?
    /// Conversations whose local reactions have already been handed to the host. One import, then
    /// the host is the truth: re-sending one every open would resurrect a reaction the other device
    /// has since removed.
    private var reactionsImported: Set<String> = []
    /// The name this device gives itself on a reaction, so the other device can say whose it is.
    ///
    /// Resolved only when a reaction actually needs it, from the local computer name rather than
    /// `ProcessInfo.hostName`/`Host.current()`: those resolve through Bonjour and raise the Local
    /// Network prompt simply by existing at launch.
    private var resolvedDeviceName: String?
    public var deviceName: String {
        get { resolvedDeviceName ?? DeviceName.local() }
        set { resolvedDeviceName = newValue }
    }

    /// The `@AppStorage` key each app already wrote, so an upgrade finds the reactions a device had
    /// instead of losing them. `mac.messageReactions.v1` / `mobile.messageReactions.v1`.
    public static var defaultReactionLocalKey: String {
        #if os(macOS)
        return "mac.messageReactions.v1"
        #else
        return "mobile.messageReactions.v1"
        #endif
    }

    /// - Parameter cache: the device cache, injectable so a preview or a test can point it at a
    ///   throwaway directory instead of this machine's Application Support.
    /// - Parameter localReactions: the device-local reaction document, injectable so a test never
    ///   writes this machine's `UserDefaults`. The default is the key each app already used.
    public init(client: HostClientProtocol,
                hostName: String = "dunebot",
                cache: DuneCacheStore? = nil,
                localReactions: ReactionLocalStore? = nil) {
        self.client = client
        self.hostName = hostName
        self.diskCache = cache ?? DuneCacheStore(host: hostName)
        self.storageScope = hostName
        self.reactionLocal = localReactions ?? ReactionLocalStore(key: Self.defaultReactionLocalKey)
        // A default only applies to a key nobody wrote: `defaults.bool(forKey:)` answers `false`
        // for an unset key, which would ship reasoning and tool output hidden on first launch.
        let defaults = Self.defaults
        showReasoning = defaults.object(forKey: Keys.showReasoning) as? Bool ?? true
        reasoningExpandedByDefault = defaults.object(forKey: Keys.reasoningExpanded) as? Bool ?? true
        showToolCalls = defaults.object(forKey: Keys.showToolCalls) as? Bool ?? true
        // "Start a new chat after". Read as the raw choice and sanitised: an unset key means the
        // shipped default (2,000), and a value no picker can show falls back to it rather than
        // silently disabling the roll.
        botChatCeiling = BotChatCeiling.sanitised(defaults.object(forKey: Keys.botChatCeiling) as? Int)
        // Read here, not on connect: Settings can be opened before a host answers, and a toggle
        // that shows "on" until the socket comes up would be a lie about a stored choice.
        loadNotificationSettings()
        // The groups are the host's, but the last document read is cached per host: a launch with
        // no wire still draws the list the owner is used to instead of one Uncategorized bucket.
        loadCachedBotCategories()
        // The last context this host reported per bot, so the composer can show it on the first
        // frame of a launch instead of only after a turn.
        loadContextUsage()
        composerDraft.onChange = { [weak self] text in
            guard let self else { return }
            self.storeDraft(text, for: self.selectedBotID)
        }
    }

    // MARK: Cache controls

    /// Read the stored switches and measure what is actually on disk.
    ///
    /// Cheap enough to call when the Caching screen appears, and the only place `cacheUsage` is
    /// refreshed: counting files on every turn would be I/O for a number nobody is looking at.
    public func loadCacheState(force: Bool = false) async {
        let cache = diskCache
        let storeID = ObjectIdentifier(cache)
        let generation = cacheGeneration
        // Single-flight is scoped to this store/host: a new host must not be dropped because the
        // old host's read is still in flight.
        guard cacheStateLoadingStore != storeID else { return }
        if !force, cacheUsageMeasured, let lastCacheMeasure,
           Date().timeIntervalSince(lastCacheMeasure) < 3 { return }
        cacheStateLoadingStore = storeID
        cacheStateLoading = true
        defer {
            if cacheStateLoadingStore == storeID {
                cacheStateLoadingStore = nil
                cacheStateLoading = false
            }
        }
        let preferences = await cache.preferences()
        guard diskCache === cache, generation == cacheGeneration else { return }
        let usage = await cache.usage()
        guard diskCache === cache, generation == cacheGeneration else { return }
        cachePreferences = preferences
        cacheUsage = usage
        cacheUsageMeasured = true
        lastCacheMeasure = Date()
    }

    /// Point the device cache — and the name the shell calls this host — at one host.
    ///
    /// Called when the app switches hosts. Everything already written stays where it is — the old
    /// host's directory is untouched, and opening that host again reads its own copy — and this
    /// process reads and writes only the named host's from here. The key is the host's **origin**,
    /// so two hosts are two directories even when their first label is the same; `name` is the
    /// display name the banner and About print, which is a different thing and is kept apart.
    public func pointCache(at host: String, name: String? = nil) {
        diskCache = DuneCacheStore(host: host)
        storageScope = host
        cachePreferences = .standard
        cacheUsage = CacheUsage()
        cacheUsageMeasured = false
        lastCacheMeasure = nil
        harnessBoard = []
        harnessBoardError = nil
        harnessBoardMeasured = false
        hostAuthorization = .unknown
        queueActionFailure = nil
        queueOperationInFlight = nil
        lastQueueTarget = nil
        lastQueueKind = nil
        queuedEditedText = nil
        harnessBoardLoadingGeneration = nil
        harnessBoardLoading = false
        cacheStateLoadingStore = nil
        cacheStateLoading = false
        cacheGeneration &+= 1
        // Another host must never inherit this one's local roster, cache status or conversations.
        localRosterGeneration &+= 1
        localRosterHydrated = false
        localRosterLoaded = false
        rosterFromCache = false
        cachedRosterSavedAt = nil
        cachedTranscriptSavedAt = nil
        rosterAnswered = false
        rosterReadFailed = false
        rosterAnswerWasAuthoritative = false
        botsLoading = false
        liveTurnLedger = LiveTurnLedger()
        liveActivityTurn = nil
        completedLiveActivityTurn = nil
        // Group chats belong to this host/account too: forget active room, roster, badges, drafts
        // and rename signals before any stale async answer can land.
        roomListGeneration &+= 1
        roomUnreadRevision.removeAll()
        roomUnreadRequest.removeAll()
        roomCountedSeq.removeAll()
        rooms = []
        roomUnreadCounts = [:]
        roomReadSeq = [:]
        activeRoom = nil
        renameRequest = nil
        loadRoomReadSeq()
        bots = []
        botsError = nil
        botPreviews = [:]
        botPreviewTimes = [:]
        selectedBotID = nil
        selectedSessionID = nil
        transcript = []
        transcriptOwner = nil
        recentTranscripts.removeAll()
        recentTranscriptOrder.removeAll()
        conversationCache.removeAll()
        conversationCacheOrder.removeAll()
        conversationCacheStamp.removeAll()
        conversationCacheHostStamp.removeAll()
        conversationCacheReadFromHost.removeAll()
        pendingRequests = []
        pendingAttachments = []
        isStreaming = false
        runningSessions = []
        pinnedSessionPicks = [:]
        // Attachment bytes and sent-file records live outside DuneCacheStore; namespace them to
        // the same origin+account scope and clear their in-memory tiers so no old-account image
        // can be drawn or uploaded under the new host.
        AttachmentImageStore.setScope(host)
        SentAttachmentVault.setScope(host)
        if let name, !name.isEmpty { hostName = name }
    }

    /// Call this host by a new name, without rebuilding anything.
    ///
    /// `hostName` is what the banners, About and the log call the host. A renamed saved host must
    /// not wait for the next reconnect to be called by its new name, and a rename has no reason to
    /// touch the cache or the socket — which is why this is not `pointCache`.
    public func nameHost(_ name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        hostName = trimmed
    }

    /// Turn one section of the cache on or off. Turning it off deletes what it kept, in the store,
    /// before this returns — and never touches anything on the host.
    public func setCacheSection(_ section: CacheSection, enabled: Bool) async {
        let cache = diskCache
        let generation = cacheGeneration
        let preferences = await cache.setSection(section, enabled: enabled)
        let usage = await cache.usage()
        // A host/account switch while the store answered owns the new scope; the late old result
        // must not overwrite its preferences or usage summary.
        guard diskCache === cache, cacheGeneration == generation else { return }
        cachePreferences = preferences
        cacheUsage = usage
        cacheUsageMeasured = true
        lastCacheMeasure = Date()
    }

    /// Set how many chats are kept — one of `CacheChatLimit.options`; anything else lands on the
    /// nearest, because the picker and the store must never disagree about the number.
    ///
    /// Lowering it evicts immediately (chat list and transcripts both), so the Usage numbers move
    /// with the choice instead of at the next open.
    public func setCacheChatLimit(_ chats: Int) async {
        let cache = diskCache
        let generation = cacheGeneration
        let preferences = await cache.setChatLimit(chats)
        let usage = await cache.usage()
        guard diskCache === cache, cacheGeneration == generation else { return }
        cachePreferences = preferences
        cacheUsage = usage
        cacheUsageMeasured = true
        lastCacheMeasure = Date()
    }

    /// Delete everything this device cached. Switches and the limit stay as the user left them,
    /// because Reset is about storage, not preferences.
    public func resetCache() async {
        guard !cacheBusy else { return }
        cacheBusy = true
        defer { cacheBusy = false }
        let cache = diskCache
        let name = hostName
        // No pending snapshot may repopulate the cache after a user reset.
        await cacheWrites.flush()
        await cache.reset()
        if diskCache === cache {
            cacheUsage = await cache.usage()
            cacheUsageMeasured = true
            lastCacheMeasure = Date()
            // Downloaded room assets are disposable; drafts, outbox rows and their staged files
            // are unsent user data and are deliberately NOT erased by a cache reset.
            RoomAssetStore.clearScope(storageScope)
        }
        ClientLog.note("cache reset on \(name)", level: .info, category: "cache")
    }

    // MARK: Host update

    /// The host service's own next version, as the bell's first row draws it.
    ///
    /// `nil` is the normal state and covers three different situations on purpose: no update is
    /// published, no host is paired, or the host is too old to have `GET /v1/update`. All three draw
    /// nothing and say nothing — an error line for "this host has no updater" would be a permanent
    /// complaint about a healthy app.
    @Published public private(set) var hostUpdate: HostUpdate?

    /// The last successful answer from `GET /v1/update`, whether or not a row is drawn from it.
    ///
    /// Settings ▸ About reads it for "which host build am I talking to", and `nil` is the honest
    /// answer to that question when the host has never replied.
    @Published public private(set) var hostStatus: HostUpdateStatus?

    /// Why the last check could not be answered, in the words the About row prints.
    ///
    /// `nil` after a check that answered. This is what a press shows instead of doing nothing: the
    /// two silent exits that used to sit in `checkHostUpdate` (no client built, and a 404 swallowed
    /// as "this host has no updater") are now a sentence on the row and a line in the log.
    @Published public private(set) var hostCheckFailure: String?

    /// The version the host reported on the last successful check. Derived from `hostStatus`, so the
    /// row, the bell and About cannot disagree about which build is running.
    public var hostVersion: String? { hostStatus?.current }

    /// The HTTP client, injected by each app once a host is paired. One freshly minted ticket per
    /// call, exactly like `BotComputerClient`.
    public var hostUpdateClient: HostUpdateClient?

    // MARK: Provider usage

    /// What each provider has left this period, as the host last answered. `nil` until the pane has
    /// asked — the check costs a request and, on the host, a short-lived opencode server.
    @Published public private(set) var providerUsage: ProviderUsage?

    /// Why the last usage check could not be answered, in the words the pane prints. `nil` after an
    /// answer, so a provider with no limits is never painted as a fault.
    @Published public private(set) var providerUsageFailure: String?

    /// A check is on the wire: the pane's refresh reads it and refuses a second press.
    @Published public private(set) var providerUsageLoading = false

    /// The client for `GET /v1/providers/usage`, injected by each app like `hostUpdateClient`.
    public var providerUsageClient: ProviderUsageClient?

    /// Ask the host what each provider has left.
    ///
    /// One press, one answer: the host caches the opencode half for a minute and the codex half is
    /// the newest snapshot its own sessions wrote, so this is not a request per keystroke.
    public func loadProviderUsage() async {
        if providerUsageLoading { return }
        guard let client = providerUsageClient else {
            providerUsageFailure = "no usage client for this window"
            return
        }
        providerUsageLoading = true
        defer { providerUsageLoading = false }
        do {
            providerUsage = try await client.load()
            providerUsageFailure = nil
        } catch {
            providerUsageFailure = (error as? LocalizedError)?.errorDescription
                ?? error.localizedDescription
            ClientLog.note("provider usage check failed: \(providerUsageFailure ?? "")",
                           level: .info, category: "providers")
        }
    }

    /// The bytes of an attachment the host holds — a picture, a PDF, a Word document, a
    /// spreadsheet — over one freshly minted device ticket per request. Injected by each app for
    /// the same reason `hostUpdateClient` is: the model owns no pairing and mints nothing.
    public var attachmentClient: AttachmentFileClient?

    /// The host's own categories (`GET|POST|PATCH|DELETE /v1/categories`, and a bot's `category`
    /// through `PATCH /v1/bots/{bot}`), over the device's access token.
    ///
    /// Injected by each app like `attachmentClient`. `nil` — a preview, a test double, a host too old
    /// to have the route — means the engine's `bots.categories` is the only source, which is how the
    /// app behaved before categories were host-owned.
    public var hostCategories: HostCategoriesClient?

    /// Where Settings → View log's "Send log to host" posts. Injected by each app for the same
    /// reason `hostUpdateClient` is, and deliberately *not* routed over the relay socket: a busy
    /// conversation must not be able to delay a log upload, and an upload must not take a slot.
    public var clientLogUploader: ClientLogUploadClient?

    /// The daemon's HTTP turn path (`Sources/DuneKit/BotEventsClient.swift`): a server-sent event
    /// stream in, a message out, an approval answer back.
    ///
    /// Injected by each app like `attachmentClient`, for the same reason: the model owns no pairing
    /// and mints no tickets. `nil` — the unpaired preview, a test double, a host too old to have the
    /// routes — means every bot stays on the relay path, which is what it was before this existed.
    public var botEvents: BotEventsClient?

    /// `GET /v1/bots` answered `harness: true`: this host lists its own bots.
    @Published public private(set) var hostServesHarness = false

    // MARK: - Which route a capability takes

    /// Where a call for `route` goes. Every bot on a Dunebot host is served over HTTP.
    public func path(for route: HostRoute, bot: BotID? = nil) -> HostRoute.Path {
        _ = bot
        return route.path()
    }

    /// A capability never has a second door: kept for the few bot-less questions in the app.
    public func hostPath(for route: HostRoute) -> HostRoute.Path {
        route.path()
    }

    /// Whether `route` can be used right now.
    public func isAvailable(_ route: HostRoute, bot: BotID? = nil) -> Bool {
        _ = bot
        if case .unavailable = route.path() { return false }
        return true
    }

    /// How a shell should draw the control for `route`.
    public func presentation(of route: HostRoute) -> HostRoute.Presentation {
        route.presentation()
    }

    /// One short sentence for a capability this host cannot serve, or `nil` when it can.
    public func unavailableReason(_ route: HostRoute) -> String? {
        if case .unavailable(let reason) = route.path() { return reason }
        return nil
    }

    /// Refuse before a call is composed: the typed error a route with no path throws.
    private func requireRoute(_ route: HostRoute, bot: BotID? = nil) throws {
        _ = bot
        if case .unavailable = route.path() { throw HostRouteRefusal(route) }
    }

    /// The frame feed from `botEvents`, consumed for as long as this model lives.
    private var harnessEventTask: Task<Void, Never>?

    /// The bot the harness stream is open for, so a bot switch closes the old one before opening
    /// the new. One bot at a time: the app draws one at a time.
    private var harnessStreamBot: BotID?

    /// Cards a harness turn is waiting on, kept per bot.
    ///
    /// `select` clears `pendingRequests` — for an engine turn a resume answers with `open_requests`,
    /// so nothing is lost. A harness stream sends `server_request` once and does not repeat it, so
    /// without this a person who glanced at another bot came back to a card that had vanished while
    /// the harness was still blocked on it. A withdrawal removes it from here too.
    private var harnessPending: [BotID: [ServerRequest]] = [:]

    /// A local file a viewer can open, for a file the chat names.
    ///
    /// An upload never changes, so its cached bytes answer immediately — the copy was written when
    /// it was sent, and it opens with no round trip even offline. A bot-made workspace file can be
    /// rewritten between two presses, so that one is fetched every time: the row exists to show
    /// what is on disk *now*. A 404 is `AttachmentFetchError.notReady` rather than an empty file —
    /// a bot that announced a document a moment before writing it has not failed, and the row says
    /// so quietly and offers to look again.
    public func attachmentFile(for location: AttachmentLocation) async throws -> URL {
        if case .uploaded = location,
           let cached = AttachmentFileCache.cachedURL(for: location) { return cached }
        guard let client = attachmentClient else { throw AttachmentFetchError.notConfigured }
        let data = try await client.bytes(for: location)
        guard let url = AttachmentFileCache.store(data, for: location) else {
            throw AttachmentFetchError.cacheUnavailable
        }
        return url
    }

    /// A manual check is in flight. Settings ▸ About's button reads it for its own word ("Checking…")
    /// and disables itself: a second press would put two questions on the wire and could paint the
    /// older answer over the newer one. Launch and reconnect checks never set it — they are not a
    /// press anyone is waiting on.
    @Published public private(set) var hostCheckRunning = false

    /// When a **press** on `Check now` last finished, on this device's clock.
    ///
    /// The host's answer is already on screen — the version, and what is published — so when that
    /// answer does not change, a press that worked is indistinguishable from one that never left.
    /// The row prints this stamp beside the answer, and the stamp is what makes the press visible.
    /// Only a manual refresh sets it: a launch or a reconnect is not a press anyone is watching.
    @Published public private(set) var hostCheckedAt: Date?

    private var updateTracker = HostUpdateTracker()
    private var updatePoll: Task<Void, Never>?

    /// Ask the host what it is and what is published.
    ///
    /// Called on launch, on every reconnect, and by the poll a press starts. The answer is cached on
    /// the host for six hours, so this is cheap; `refresh` asks the host to re-read its feed and is
    /// used only by Settings ▸ About's explicit check.
    public func checkHostUpdate(refresh: Bool = false) async {
        if refresh {
            // One press at a time, and the flag is what the button reads to say "Checking…".
            guard !hostCheckRunning else { return }
            hostCheckRunning = true
        }
        // Cleared on every exit from here, including a thrown request: `defer` must live in the
        // function's scope, not inside the `if` above, or it would run the moment that block ended.
        // The stamp is set whatever the answer — a press that failed still happened, and the row
        // says "checked …" beside the reason rather than looking like it was never pressed.
        defer { if refresh { hostCheckRunning = false; hostCheckedAt = Date() } }

        // No client is a press that cannot be answered, not a press that never happened. It used to
        // be `return` — a button that says Check now and does and says nothing at all.
        guard let client = hostUpdateClient else {
            let why = "no update client for this window"
            hostCheckFailure = why
            if refresh {
                ClientLog.note("host update check now: \(why)",
                               level: .warning, category: "update")
            }
            return
        }
        do {
            let status = try await client.status(refresh: refresh)
            // The host's own `current`, kept whatever `available` says: the version a host reports
            // is never overwritten by a stored or earlier value, and never held back because the
            // feed was an older one.
            hostStatus = status
            hostCheckFailure = nil
            updateTracker.checked(status, at: Date(), socketDropped: !connection.isLive)
        } catch {
            let reason = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
            // A host that answered 404 has no updater; one that could not be reached has a wire
            // problem. Both are a sentence the press must be able to show, so the row can never sit
            // on a stale number as if the press had been answered.
            hostCheckFailure = Self.isMissingUpdateRoute(error)
                ? "this host has no update route"
                : reason
            // A press in flight keeps the row it has — that is the restart, not a failure.
            updateTracker.silent()
            // The old rule silenced a 404 to keep a pre-updater host quiet on every launch. That is
            // still right for a background check, and wrong for a press: a person who just pressed
            // Check now gets one line, always.
            if refresh || !Self.isMissingUpdateRoute(error) {
                ClientLog.note("host update check\(refresh ? " now" : "") failed: \(reason)",
                               level: refresh ? .warning : .info, category: "update")
            }
        }
        hostUpdate = updateTracker.update
    }

    /// 404 on `/v1/update`: the host predates self-update. That is a working host with no
    /// updater, not a fault, and it must not write a complaint into the log on every launch.
    private static func isMissingUpdateRoute(_ error: any Error) -> Bool {
        guard case .rejected(let status, _)? = error as? HostUpdateError else { return false }
        return status == 404
    }

    /// Press: ask the host to install the version the row is offering.
    ///
    /// The **only** caller is a button. There is no timer, no launch path and no retry that reaches
    /// this: a host that updated itself while nobody was looking is a host that can change under a
    /// conversation. The host verifies the download's checksum and rolls back if the new build does
    /// not start; the app is a button and a progress line, and claims nothing it did not see.
    public func beginHostUpdate() async {
        guard canPerformRemoteActions else {
            let reason = remoteActionBlockReason ?? "This action needs an authenticated host connection."
            updateTracker.refused(reason)
            hostUpdate = updateTracker.update
            return
        }
        // The button always says something: a press that cannot be sent is a row that reports why,
        // not a click that falls into a `guard`.
        guard let client = hostUpdateClient else {
            updateTracker.refused("no update client for this window")
            hostUpdate = updateTracker.update
            ClientLog.note("host update press: no update client for this window",
                           level: .warning, category: "update")
            return
        }
        guard let update = hostUpdate, update.canStartPress else {
            ClientLog.note("host update press ignored: nothing is on offer",
                           level: .info, category: "update")
            return
        }
        do {
            let ack = try await client.apply()
            updateTracker.pressed(ack, at: Date())
            hostUpdate = updateTracker.update
            ClientLog.note("host update press: installing \(ack.target) over \(update.current)",
                           level: .info, category: "update")
            startUpdatePoll()
        } catch {
            let reason = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
            updateTracker.refused(reason)
            hostUpdate = updateTracker.update
            ClientLog.note("host update press failed: \(reason)", level: .warning, category: "update")
        }
    }

    /// Dismiss a finished row (updated, rolled back, failed).
    public func dismissHostUpdate() {
        updatePoll?.cancel()
        updatePoll = nil
        updateTracker.dismiss()
        hostUpdate = updateTracker.update
    }

    /// Read the host every two seconds until the version changes or three minutes have passed.
    ///
    /// The socket drops in the middle of this and that is expected: the poll is HTTP, so it keeps
    /// answering while the relay reconnects, and the row says "Restarting…" rather than an error.
    private func startUpdatePoll() {
        updatePoll?.cancel()
        updatePoll = Task { [weak self] in
            let deadline = Date().addingTimeInterval(HostUpdateTracker.deadline + 10)
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(2))
                guard let self else { return }
                await self.checkHostUpdate()
                if self.updateTracker.settled { break }
                if Date() > deadline {
                    // No answer ever came: the host never came back. Say so instead of leaving the
                    // row spinning at "Restarting…" for the life of the window.
                    self.updateTracker.timedOut()
                    self.hostUpdate = self.updateTracker.update
                    break
                }
            }
        }
    }

    // MARK: Lifecycle

    /// The one start pass in flight.
    ///
    /// Both shells can ask twice on a cold launch: the shell's own `.task` dials, and iOS then
    /// delivers the `.active` scene transition that a foreground return also uses, which calls
    /// `retryConnection`. A second pass clears `rosterAnswered` again and races its failure against
    /// the first pass's success — one of the ways a reachable host ended a launch as "not
    /// connected". Joining the pass in flight is the same question already being asked.
    private var startTask: Task<Void, Never>?

    /// The background probe that heals a launch whose first dial reached nothing.
    /// See `scheduleLaunchRecovery`.
    private var launchRecoveryTask: Task<Void, Never>?
    /// Monotonic attempt identity fencing late mutations from a retired recovery attempt.
    private var connectionAttemptID = 0
    @TaskLocal private static var startAttemptID: Int?

    private var startAttemptIsCurrent: Bool {
        guard let id = Self.startAttemptID else { return true }
        return id == connectionAttemptID
    }
    /// Which probe owns the slot, so a cancelled one finishing late cannot clear the handle of the
    /// one that replaced it.
    private var launchRecoveryGeneration = 0

    /// How long a failed launch keeps asking, and one beat between asks.
    ///
    /// A phone's first request of a cold start races its own network stack (and any VPN's routes),
    /// so both the health probe and the socket can fail on a host that answers a second later.
    /// The window is short on purpose: it is a cold-start heal, not a second poll — a host that is
    /// really away still says so once and stops.
    private static let launchRecoveryWindow: TimeInterval = 60
    private static let launchRecoveryBeat: TimeInterval = 3
    /// Delays after a failed probe inside one bounded burst (first probe is immediate), followed by
    /// a cooldown before the next burst. All attempts are coalesced in the one coordinator below.
    private static let reconnectBackoff: [TimeInterval] = [3, 6, 12, 24]
    private static let reconnectCooldown: TimeInterval = 60
    private static let reconnectMaxCooldown: TimeInterval = 300

    /// Connect, then learn the bots, then read the selected bot's sessions.
    ///
    /// The order is the contract: every session row is scoped to one profile, so a list fetched
    /// before the bot is known would have to be thrown away (or worse, shown).
    public func start() async {
        if let inFlight = startTask {
            await inFlight.value
            return
        }
        connectionAttemptID &+= 1
        let attemptID = connectionAttemptID
        let pass = Task { [weak self] in
            guard let self else { return }
            await AppModel.$startAttemptID.withValue(attemptID) {
                await self.performStart()
            }
        }
        startTask = pass
        await pass.value
        if connectionAttemptID == attemptID {
            startTask = nil
        }
    }

    private func performStart() async {
        connection = .connecting
        // A fresh launch is a fresh set of questions: the launch gate reads these as the app's own
        // "usable yet", and a reconnect that inherited the last session's answer would open the
        // gate on a roster that has not been read yet.
        rosterAnswered = false
        sessionsAnswered = false
        hostAuthorization = .unknown
        // The device's own marks and pins, before the roster asks about them: the read is where a
        // bot's unread count comes from, and asking without them would draw every badge as zero and
        // then correct it a moment later.
        loadBotActivity()
        loadLastRead()
        loadRoomReadSeq()
        loadHiddenBots()
        loadPinnedBots()
        // Cache-first: consult this host's local roster BEFORE the health probe, so a cold launch
        // paints the last known bots (and the launch gate can lift) without waiting for any network
        // round trip. A failure/timeout later never clears these rows.
        await hydrateLocalRoster()
        await hydrateCachedRooms()
        guard startAttemptIsCurrent else { return }
        // **The host, over HTTP.** `GET /v1/health` is what "connected" means: the daemon answered.
        let started = Date()
        hostReachable = await probeHost()
        guard startAttemptIsCurrent else { return }
        if hostReachable {
            // Health is public reachability only. Stay `.connecting` until the authenticated
            // roster read succeeds; `canPerformRemoteActions` also requires `.authorized`.
            latencyMS = max(0, Int(Date().timeIntervalSince(started) * 1000))
        }
        if !hostReachable {
            connection = .failed("\(hostName) is not answering. Check that it is reachable, "
                                 + "then try again.")
            ClientLog.note("launch reached nothing for \(hostName): /v1/health did not answer",
                           level: .error, category: "connection")
            scheduleLaunchRecovery()
            return
        }
        observeHarnessEvents()
        // One roster read, not two: `loadBots` asks `GET /v1/bots` itself and paints it. This is
        // the first authenticated route: health alone never authorizes remote actions.
        await loadBots()
        guard startAttemptIsCurrent else { return }
        if hostAuthorization == .authRequired {
            connection = .failed("Sign-in required for \(hostName)")
            ClientLog.note("authenticated roster read refused (401/403); not scheduling retries",
                           level: .warning, category: "connection")
            return
        }
        if hostAuthorization == .unknown {
            // Health answered but no authenticated route did: keep cached reading, refuse remote
            // writes, and let the one bounded coordinator retry the full start pass.
            connection = .failed("Could not verify sign-in with \(hostName)")
            scheduleLaunchRecovery()
            return
        }
        guard startAttemptIsCurrent else { return }
        connection = .connected
        nextReconnectAt = nil
        // The launch gate's second answer is this bot's session, known without a request; it
        // comes before the enrichment reads so the splash lifts as soon as the list is in hand
        // rather than after the categories, the model pill and the update check each went out in
        // turn over the wire.
        await loadSessions()
        guard startAttemptIsCurrent else { return }
        startUnreadSweep()
        // Independent reads, in parallel, once the app is already on screen: the categories, the
        // model label and the host-update check each used to sit between the roster and the
        // session, one round trip after another.
        async let categories: Void = loadBotCategories()
        async let modelLabel: Void = loadModelLabel()
        async let hostUpdate: Void = checkHostUpdate()
        _ = await (categories, modelLabel, hostUpdate)
    }

    /// `GET /v1/health` through the HTTP client's own endpoint.
    ///
    /// One base URL, and no credential: the route answers anyone. A model with no HTTP client
    /// injected (the unpaired preview, a test) has no host to ask.
    private func probeHost() async -> Bool {
        let attemptID = connectionAttemptID
        probeWasPermanentFailure = false
        guard let botEvents else { return false }
        do {
            let reachable = try await botEvents.health()
            guard attemptID == connectionAttemptID else { return false }
            return reachable
        } catch {
            guard attemptID == connectionAttemptID else { return false }
            if let url = error as? URLError, Self.isPermanentTransportFailure(url) {
                probeWasPermanentFailure = true
            }
            ClientLog.note("health probe failed: \(error.localizedDescription)",
                           level: .warning, category: "connection")
            return false
        }
    }

    /// Transport errors that retrying cannot fix: a rejected certificate/trust chain or an
    /// explicitly cancelled request. Never weaken TLS to recover; surface the failure instead.
    static func isPermanentTransportFailure(_ error: URLError) -> Bool {
        switch error.code {
        case .serverCertificateUntrusted, .serverCertificateHasBadDate,
             .serverCertificateNotYetValid, .serverCertificateHasUnknownRoot,
             .clientCertificateRejected, .clientCertificateRequired,
             .secureConnectionFailed, .cancelled:
            return true
        default:
            return false
        }
    }

    /// Keep asking after a launch whose first dial reached nothing, and finish the boot when the
    /// host answers.
    ///
    /// This is the difference between a cold start that recovers and one that needs a force-quit:
    /// iOS can run the app's first request before its network path (or a VPN's routes) is usable,
    /// and `performStart` reports that failure instead of pretending the host is gone for the
    /// session. Nothing else retries a *host* question — the socket's ladder is the relay's own,
    /// and it is cancelled with the failed dial — so the app used to sit at "not connected" with no
    /// roster until it was relaunched. One `start()` on a later beat is the whole heal; the window
    /// is bounded so an unreachable host is not dialled for as long as the window lives.
    /// Remaining seconds on a monotonic deadline (0 when already past).
    private static func secondsRemaining(until deadline: ContinuousClock.Instant) -> Double {
        let duration = ContinuousClock.now.duration(to: deadline)
        let seconds = Double(duration.components.seconds)
            + Double(duration.components.attoseconds) / 1e18
        return max(0, seconds)
    }

    private enum BudgetOutcome: Sendable {
        case completed(Bool)
        case expired
        case cancelled
    }

    /// One-shot continuation gate: whichever of work/timeout/cancel arrives first resumes once.
    private final class BudgetOnce: @unchecked Sendable {
        private let lock = NSLock()
        private var finished = false
        func run(_ body: () -> Void) {
            lock.lock()
            defer { lock.unlock() }
            guard !finished else { return }
            finished = true
            body()
        }
    }

    /// Owns one attempt's work/timer/continuation lease. Parent cancellation cancels both tasks
    /// and resumes with `.cancelled`; only this lease may time out or retire its own work.
    private final class BudgetController: @unchecked Sendable {
        private let gate = BudgetOnce()
        private let lock = NSLock()
        private var work: Task<Void, Never>?
        private var timer: Task<Void, Never>?
        private var resume: ((BudgetOutcome) -> Void)?
        private var cancelled = false

        func start(seconds: Double,
                   operation: @escaping @Sendable () async -> Bool,
                   continuation: CheckedContinuation<BudgetOutcome, Never>) {
            lock.lock()
            if cancelled {
                lock.unlock()
                gate.run { continuation.resume(returning: .cancelled) }
                return
            }
            resume = { outcome in continuation.resume(returning: outcome) }
            lock.unlock()

            let work = Task {
                let result = await operation()
                self.finish(.completed(result), cancelWork: false)
            }
            let timer = Task {
                try? await Task.sleep(for: .seconds(seconds))
                if Task.isCancelled { return }
                self.finish(.expired, cancelWork: true)
            }
            lock.lock()
            self.work = work
            self.timer = timer
            let alreadyCancelled = cancelled
            lock.unlock()
            if alreadyCancelled {
                work.cancel()
                timer.cancel()
            }
        }

        private func finish(_ outcome: BudgetOutcome, cancelWork: Bool) {
            gate.run {
                var reply: ((BudgetOutcome) -> Void)?
                var workToCancel: Task<Void, Never>?
                var timerToCancel: Task<Void, Never>?
                lock.lock()
                reply = resume
                resume = nil
                if cancelWork { workToCancel = work; timerToCancel = timer }
                else { timerToCancel = timer }
                lock.unlock()
                if let workToCancel { workToCancel.cancel() }
                if let timerToCancel { timerToCancel.cancel() }
                reply?(outcome)
            }
        }

        func cancel() {
            gate.run {
                var reply: ((BudgetOutcome) -> Void)?
                var workToCancel: Task<Void, Never>?
                var timerToCancel: Task<Void, Never>?
                lock.lock()
                cancelled = true
                reply = resume
                resume = nil
                workToCancel = work
                timerToCancel = timer
                lock.unlock()
                workToCancel?.cancel()
                timerToCancel?.cancel()
                reply?(.cancelled)
            }
        }
    }

    /// Run a network operation under a hard budget without a task group. Exiting a task group
    /// waits for every child, so a non-cooperative operation could outlive the deadline; here the
    /// timeout/cancellation cancels the attempt and resumes immediately. The scheduler fences late
    /// mutations with its coordinator generation and attempt id.
    private func runWithBudget(seconds: Double,
                               operation: @escaping @Sendable () async -> Bool) async -> BudgetOutcome {
        guard seconds > 0 else { return .expired }
        let controller = BudgetController()
        return await withTaskCancellationHandler {
            await withCheckedContinuation { (continuation: CheckedContinuation<BudgetOutcome, Never>) in
                controller.start(seconds: seconds, operation: operation, continuation: continuation)
            }
        } onCancel: {
            controller.cancel()
        }
    }

    private func scheduleLaunchRecovery() {
        guard launchRecoveryTask == nil else { return }
        launchRecoveryGeneration &+= 1
        let generation = launchRecoveryGeneration
        launchRecoveryTask = Task { [weak self] in
            guard let self else { return }
            defer {
                // Only the current coordinator clears the slot. A cancelled one that wakes after its
                // replacement was scheduled must leave that one its handle.
                if self.launchRecoveryGeneration == generation { self.launchRecoveryTask = nil }
            }
            var cycle = 0
            while !Task.isCancelled {
                // One bounded burst: immediate probe, then 3/6/12/24 s, with the whole burst capped
                // at the 60 s monotonic deadline. A reachable host hands back to `start()`; only an
                // authenticated live connection ends recovery.
                // Policy: the immediate launch attempt already ran in performStart before this
                // coordinator was scheduled; this 60 s window bounds every recovery sleep, probe
                // and start() await that follows. No network await may outlive the deadline.
                let burstDeadline = ContinuousClock.now.advanced(by: .seconds(Self.launchRecoveryWindow))
                burst: for delay in Self.reconnectBackoff {
                    if Task.isCancelled { return }
                    if self.connection.isLive { return }
                    // Monotonic absolute burst deadline: slow probes count against the same 60 s
                    // budget as sleeps, so a host that times out cannot extend the burst.
                    let beforeSleep = Self.secondsRemaining(until: burstDeadline)
                    guard beforeSleep > 0.05 else { break }
                    if delay > 0 {
                        // Never sleep past the deadline: a slow beat crossing 60 s would let a
                        // later probe run outside the window.
                        try? await Task.sleep(for: .seconds(min(Double(delay), beforeSleep)))
                        guard !Task.isCancelled else { return }
                    }
                    guard ContinuousClock.now < burstDeadline else { break }
                    // A pass that began after this coordinator (a Retry, a foreground return) owns
                    // the question now; do not race it with a second dial.
                    if self.startTask != nil { continue }
                    self.nextReconnectAt = nil
                    let probeBudget = Self.secondsRemaining(until: burstDeadline)
                    guard probeBudget > 0.05 else { break }
                    let probeAttempt = self.connectionAttemptID
                    let probeOutcome = await self.runWithBudget(seconds: probeBudget,
                                                                operation: { await self.probeHost() })
                    // A retired coordinator must never touch a newer attempt or the shared pass.
                    guard self.launchRecoveryGeneration == generation, !Task.isCancelled else { return }
                    let reachable: Bool
                    switch probeOutcome {
                    case .completed(let value):
                        reachable = value
                    case .cancelled:
                        return
                    case .expired:
                        if self.connectionAttemptID == probeAttempt {
                            // This lease still owns the probe attempt: retire only it.
                            self.connectionAttemptID &+= 1
                        }
                        ClientLog.note("reconnect probe exceeded the burst deadline; retired attempt and ending this burst",
                                       level: .info, category: "connection")
                        break burst
                    }
                    guard !Task.isCancelled else { return }
                    guard !Task.isCancelled else { return }
                    if !reachable, self.probeWasPermanentFailure {
                        // A certificate/TLS refusal or a cancelled dial is not transient: do not
                        // loop it in a burst or a cooldown. Manual Retry remains available.
                        ClientLog.note("probe hit a permanent transport failure; automatic retry paused",
                                       level: .warning, category: "connection")
                        return
                    }
                    guard reachable else { continue }
                    let startBudget = Self.secondsRemaining(until: burstDeadline)
                    guard startBudget > 0.05 else { break }
                    // start() itself can wait on several authenticated reads; run it inside the
                    // same deadline so a hung request cannot extend the burst indefinitely.
                    let startBaseline = self.connectionAttemptID
                    let startOutcome = await self.runWithBudget(seconds: startBudget, operation: {
                        await self.start()
                        return true
                    })
                    guard self.launchRecoveryGeneration == generation, !Task.isCancelled else { return }
                    switch startOutcome {
                    case .completed:
                        break
                    case .cancelled:
                        return
                    case .expired:
                        // Only retire the pass this lease started. A manual Retry/host switch bumps
                        // connectionAttemptID beyond baseline+1 and owns its own shared pass.
                        if self.connectionAttemptID == startBaseline + 1, let pass = self.startTask {
                            self.connectionAttemptID &+= 1
                            pass.cancel()
                            self.startTask = nil
                        }
                        ClientLog.note("start pass exceeded the burst deadline; retired attempt and ending this burst",
                                       level: .info, category: "connection")
                        break burst
                    }
                    if self.hostAuthorization == .authRequired { return }
                    if self.connection.isLive { return }
                }
                guard !Task.isCancelled else { return }
                if self.connection.isLive { return }
                // Burst exhausted: wait out a bounded cooldown (60 s, then 120/240/300 s, with a
                // small jitter), then begin another burst for as long as the app is active. This is
                // one host-scoped loop, cancelled by Disconnect, sign-out, host switch and stop().
                cycle += 1
                let base = min(Self.reconnectMaxCooldown,
                               Self.reconnectCooldown * pow(2, Double(min(cycle - 1, 3))))
                let jitter = Double.random(in: 0...0.1) * base
                let wait = base + jitter
                self.nextReconnectAt = Date().addingTimeInterval(wait)
                ClientLog.note("host still unreachable after burst; next reconnect attempt in "
                               + "\(Int(wait))s", level: .info, category: "connection")
                try? await Task.sleep(for: .seconds(wait))
                if Task.isCancelled { return }
                self.nextReconnectAt = nil
            }
        }
    }

    /// The one place a socket transition may touch the connection.
    ///
    /// `GET /v1/health` is the question "is the thing I am paired to there", and a 200 answers it for
    /// every host — including the ones with no engine, whose relay socket will never open at all.
    /// `hostReachable` is therefore the authority, and each arm below defers to it: a socket that is
    /// dialling, backing off or dead is a fact about a *channel*, not about the host, and on a host
    /// with no engine it is the only thing that socket will ever say.
    ///
    /// This used to be a switch that wrote `connection` unconditionally. `.connecting` had no guard
    /// at all, and the `.reconnecting`/`.failed` guards keyed off `servesOnlyHarness` — a property
    /// derived from routes that are resolved *after* the socket starts talking, so on launch the
    /// ladder's first attempts landed while the roster was still unread and latched the app at
    /// "not connected": a Connect button, an empty chat and a "Reconnecting — attempt 4" banner over
    /// a host that had already answered health and served its bots. `.open` is the only arm that
    /// wins over health, because an open wire is itself proof the process is up.
    public func stop() async {
        unreadSweepTask?.cancel()
        unreadSweepTask = nil
        // A window that is closing, and a person who disconnected on purpose, are both answers to
        // "is this host still the one to dial": the cold-start heal must not undo either.
        launchRecoveryGeneration &+= 1
        launchRecoveryTask?.cancel()
        launchRecoveryTask = nil
        // The host and everything parked on it are gone with this model: the next one may be a
        // different machine, and a window from this launch must not silence its first pre-warm.
        prewarmedAt = [:]
        // A press in flight keeps its poll: the owner asked for an update, and cancelling here would
        // leave the row frozen at "Downloading…" with nothing looking for the answer.
        connectionAttemptID &+= 1
        startTask?.cancel()
        startTask = nil
        connection = .offline
        nextReconnectAt = nil
    }

    // MARK: The slow clock

    /// How often the bot list asks the host what the other bots have said.
    ///
    /// Twenty-five seconds is a compromise, not a guess at elegance: everything that raises a
    /// banner or a badge goes through `loadBotPreviews`, and without a clock of its own the model
    /// only sweeps when the list appears or the app returns to the foreground — so a window sitting
    /// in one conversation never noticed the nine others replying, which is exactly the case
    /// notifications exist for. One bridge request covers every bot (the host caches each profile's
    /// conversation for 15 s), and a host that answers slowly is not asked again until it has.
    public static let unreadSweepInterval: TimeInterval = 25

    /// Which previews read is newest, and which one has spoken. Two counters rather than a flag:
    /// requests are allowed to overlap (a pull to refresh must not wait for a sweep), and the one
    /// that started last is the one whose counts are authoritative.
    private var previewsRequestID = 0
    private var previewsAppliedID = 0

    /// A sweep already open. Not a lock — overlapping reads are allowed under `previewsRequestID`
    /// — but a non-forced call that arrives while one is open joins it instead of asking again,
    /// which is where the four-in-three-seconds bursts came from.
    private var previewsInFlight = false
    private var previewsInFlightToken: UUID?
    private var previewsCatchUpQueued = false

    /// Start the sweep. Idempotent: two windows on one `AppModel` must not double the poll rate.
    public func startUnreadSweep() {
        guard unreadSweepTask == nil else { return }
        unreadSweepTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if self.hostReachable {
                    await self.loadBotPreviews()
                    await self.refreshHarnessRoster()
                }
                await self.noteWireSilence()
                try? await Task.sleep(for: .seconds(Self.unreadSweepInterval))
            }
        }
    }

    /// Whether the host is answering. There is no second channel: HTTP is the connection.
    private func transportIsUp() async -> Bool {
        connection.isLive
    }

    public func stopUnreadSweep() {
        unreadSweepTask?.cancel()
        unreadSweepTask = nil
    }

    // MARK: The wire's own heartbeat

    /// How long a turn may run with no socket event at all before the log says so.
    ///
    /// "Chats get stuck sometimes" is the one report with no shape: a turn that stops mid-stream, a
    /// spinner that never resolves. Two very different causes produce it — the host stopped talking,
    /// or this app stopped drawing what it received — and only the wire's own silence tells them
    /// apart. Nothing recorded it, so the next report was as shapeless as the first.
    private static let silenceThreshold: TimeInterval = 20

    private var lastWireEventAt = Date()
    private var lastWireEventLabel = "none yet"
    private var silenceReported = false
    /// Whether a failed transcript refresh has already been said on this connection.
    ///
    /// The same pattern as `silenceReported`: a socket that is down fails every sweep identically,
    /// and five `transcript refresh failed: not connected` lines across an hour — each paired with
    /// the sweep line that woke it — read as five faults instead of one dead wire. One line per
    /// disconnect; `ready` clears it, because the next failure is news again.
    private var refreshFailureNoted = false
    /// Whether the read that a stall earns has already been asked for. One per stall: a frame clears
    /// it, so the next silence may ask again, but a host that is quiet for an hour is not polled.
    private var silenceReadBack = false

    private func noteWireEvent(_ event: ClientEvent) {
        lastWireEventAt = Date()
        // Do not stringify the associated text/tool payload on the main actor, even to truncate
        // it afterwards. The diagnostic needs only the event kind, not private conversation text.
        lastWireEventLabel = Self.wireEventLabel(event)
        silenceReported = false
        silenceReadBack = false
    }

    private static func wireEventLabel(_ event: ClientEvent) -> String {
        switch event {
        case .ready: return "ready"
        case .state: return "state"
        case .interimMessage: return "message.interim"
        case .messageDelta: return "message.delta"
        case .thinkingDelta: return "thinking.delta"
        case .botMessage: return "bot.message"
        case .messageComplete: return "message.complete"
        case .contextUsage: return "context.usage"
        case .turnUsage: return "turn.usage"
        case .toolStart: return "tool.start"
        case .toolProgress: return "tool.progress"
        case .toolComplete: return "tool.complete"
        case .request: return "request"
        case .requestCancelled: return "request.cancelled"
        case .sessionUpdated: return "session.updated"
        case .reactionUpdated: return "reaction.updated"
        case .error: return "error"
        case .unknown: return "unknown"
        }
    }

    /// Say how long the wire has been quiet, once per stall, while a turn is supposed to be running —
    /// and then ask the host the one question this app cannot answer locally.
    ///
    /// Runs on the sweep's clock (`unreadSweepInterval`) rather than a timer of its own: one slow
    /// loop already exists, and a second one is how a client ends up polling twice as often as it
    /// meant to.
    ///
    /// A turn with no frame at all for this long is not slow, it is *stranded*: the host finished and
    /// the completion never reached this window (the socket had re-attached to another bot's session,
    /// the event named an id the app could not place, the turn settled while the wire was down). The
    /// log line used to be the entire answer, so the only cure was to leave the bot and come back —
    /// the report this whole path exists for. One read per stall is the correction: the host's answer
    /// says whether anything is still running, and `refreshTranscript` finishes the turn from it.
    func noteWireSilence() async {
        guard isStreaming || !runningSessions.isEmpty else { return }
        let quiet = Date().timeIntervalSince(lastWireEventAt)
        guard quiet >= Self.silenceThreshold else { return }
        // A turn's words arrive on `GET /v1/bots/{bot}/events`. That stream carries a comment line
        // every ten seconds and re-dials itself only when *that* stops
        // (`BotEventsClient.heartbeatTimeout`); a quiet turn is still working, so this clock notes
        // the silence once and does nothing else.
        guard let bot = selectedBotID else { return }
        if !silenceReported {
            silenceReported = true
            ClientLog.note("no frame on GET /v1/bots/\(bot)/events for \(Int(quiet))s while this app has a turn "
                           + "marked running — quiet-stream notice only; the turn-state check is "
                           + "GET /v1/bots/\(bot)/turn, and the stream's heartbeat is the liveness check, "
                           + "not this clock", level: .info, category: "session")
        }
    }

    // MARK: Sessions

    /// True for a host refusal that means the credential, not the network, is the problem.
    static func isAuthenticationRefusal(_ error: Error) -> Bool {
        switch error {
        case BotEventsError.hostRefused(let status, _), BotEventsError.rejected(let status, _):
            return status == 401 || status == 403
        default:
            return false
        }
    }

    static func hostStatus(of error: Error) -> Int? {
        switch error {
        case BotEventsError.hostRefused(let status, _), BotEventsError.rejected(let status, _):
            return status
        default:
            return nil
        }
    }

    /// A cancelled/superseded refresh is expected navigation, not a failure; auth refusals are
    /// recorded once for the readiness gate; anything else is a real refresh failure.
    private func noteRefreshFailure(_ what: String, error: Error, category: String) {
        if error is CancellationError {
            ClientLog.note("\(what) cancelled", level: .info, category: category)
            return
        }
        if Self.isAuthenticationRefusal(error) { hostAuthorization = .authRequired }
        ClientLog.note("\(what) failed: \(error.localizedDescription)",
                       level: .warning, category: category)
    }

    /// Whether a remote mutation may be sent at all: a live host connection AND an authenticated
    /// host route (a public `/v1/health` 200 is only reachability, not authorization). A model with
    /// no `botEvents` is a preview/test double with no real host, so it is not blocked here.
    public var canPerformRemoteActions: Bool {
        guard botEvents != nil else { return true }
        return connection.isLive && hostAuthorization == .authorized && !isOffline
    }

    /// User-facing reason remote ops are unavailable right now, or nil when they are available.
    public var remoteActionBlockReason: String? {
        guard botEvents != nil else { return nil }
        if hostAuthorization == .authRequired {
            return "Sign in again to continue — the host no longer accepts this credential."
        }
        if isOffline { return "You're offline — cached conversations are read-only until the host reconnects." }
        if !connection.isLive { return "Still connecting to \(hostName) — cache is readable, actions are paused." }
        if hostAuthorization != .authorized { return "Checking your sign-in with \(hostName)…" }
        return nil
    }

    /// True only when the host is known unreachable or deliberately disconnected. Cached reading
    /// remains available; remote writes are disabled.
    public var isOffline: Bool {
        if case .failed = connection { return true }
        if case .offline = connection { return true }
        return false
    }

    // MARK: - Cache-first local roster (S01/S02)

    /// Legacy cached rosters (or a missing category document) still carry each bot's category
    /// name. Never show those bots as Uncategorized just because the separate definitions copy is
    /// absent: add a definition only for names the bots themselves state, preserving host order.
    private func ensureCategoryDefinitionsForCachedBots(_ cached: [Bot]) {
        let known = Set(botCategoryState.categories.map(\.id))
        var extras: [BotCategory] = []
        var seen = Set<String>()
        for bot in cached {
            guard let name = bot.category, !name.isEmpty, !known.contains(name),
                  seen.insert(name).inserted else { continue }
            extras.append(BotCategory(id: name, name: name))
        }
        guard !extras.isEmpty else { return }
        botCategoryState = BotCategoryState(categories: botCategoryState.categories + extras,
                                            assignments: botCategoryState.assignments,
                                            order: botCategoryState.order)
    }

    /// Load this host's cached bot roster, previews and saved-at stamp before any network read.
    ///
    /// The cache is scoped by the canonical origin (`pointCache(at:)`) and the read is guarded by
    /// a generation so a host switch or credential change during the disk hop cannot paint another
    /// host's roster. A missing, disabled, evicted or corrupt cache is an honest `.empty` local
    /// state, not an error and not a reason to invent bots.
    public func hydrateLocalRoster() async {
        if localRosterHydrated { localRosterLoaded = true; return }
        localRosterGeneration &+= 1
        let generation = localRosterGeneration
        let cache = diskCache
        let preferences = await cache.preferences()
        guard generation == localRosterGeneration, diskCache === cache else { return }
        guard preferences.chatListEnabled else {
            localRosterHydrated = true
            localRosterLoaded = true
            rosterFromCache = false
            cachedRosterSavedAt = nil
            ClientLog.note("offline roster cache disabled for this host", level: .info, category: "cache")
            return
        }
        let document = await cache.chatList()
        guard generation == localRosterGeneration, diskCache === cache else { return }
        if let document, !document.bots.isEmpty {
            let cached = document.bots.map(\.bot)
            if bots.isEmpty {
                bots = cached
                selectedBotID = Self.defaultBot(in: cached, hostName: hostName)?.id
            }
            applyCachedPreviews(document)
            if let categories = document.categories {
                // The roster and its group definitions came from one cached document: draw the
                // grouped home immediately instead of showing every bot as Uncategorized while a
                // separate category request is still in flight.
                botCategoryState = categories
            }
            ensureCategoryDefinitionsForCachedBots(cached)
            cachedRosterSavedAt = Date(timeIntervalSince1970: document.savedAt)
            rosterFromCache = true
            ClientLog.note("local roster cache hit: \(cached.count) bots saved "
                           + "\(Int(max(0, Date().timeIntervalSince1970 - document.savedAt)))s ago",
                           level: .info, category: "cache")
        } else {
            rosterFromCache = false
            cachedRosterSavedAt = nil
            ClientLog.note("local roster cache miss for this host", level: .info, category: "cache")
        }
        localRosterHydrated = true
        localRosterLoaded = true
    }

    /// Read the bot directory (Dunebot profiles) and settle on a default selection.
    ///
    /// Not fatal on failure: an older host answers `session.list` but not `profiles.list`, and one
    /// unscoped list is still better than a dead window. The reason is kept in `botsError` so the
    /// bot pane can say what happened instead of implying this host has no bots.
    public func loadBots() async {
        let generation = cacheGeneration
        let cache = diskCache
        botsLoading = true
        // Both exits are an answer: a roster, or a reason there is none. The launch gate wants the
        // arrival, not the verdict — a failed read is handled by its own phase. A host/account
        // switch owns the loading flag now; the late old read must not flip its state.
        defer {
            if generation == cacheGeneration, diskCache === cache {
                botsLoading = false
                rosterAnswered = true
            }
        }
        // `GET /v1/bots` is the roster: every bot a harness host serves is listed there.
        let roster = await readHarnessRoster()
        guard generation == cacheGeneration, diskCache === cache else { return }
        let merged = Self.mergedBots(harness: roster)
        if !rosterReadFailed, rosterAnswerWasAuthoritative {
            // A successful authenticated answer is authoritative — including a genuinely empty
            // roster. An empty answer clears stale cached bots; failures keep them below.
            bots = merged
            botsError = nil
            rosterFromCache = false
            cachedRosterSavedAt = merged.isEmpty ? nil : Date()
            await cache.storeBots(merged)
            guard generation == cacheGeneration, diskCache === cache else { return }
        } else if botEvents == nil {
            // A window with no HTTP client (the unpaired preview, a test) keeps the cached copy it
            // already drew, with `botsError` set by the caller if that host cannot be reached.
            botsError = botsError ?? "no host client for this window"
        } else {
            // A timeout, parse error or unauthenticated answer is NOT an authoritative empty
            // roster. Keep the rows already painted from the cache (or freshly loaded), and only
            // read through when this launch has nothing yet.
            if bots.isEmpty, let cached = await cache.chatList(), !cached.bots.isEmpty {
                guard generation == cacheGeneration, diskCache === cache else { return }
                bots = cached.bots.map(\.bot)
                applyCachedPreviews(cached)
                cachedRosterSavedAt = Date(timeIntervalSince1970: cached.savedAt)
                rosterFromCache = true
                ClientLog.note("drawing \(bots.count) cached bots for \(hostName)",
                               level: .info, category: "cache")
            }
            if rosterReadFailed {
                ClientLog.note("roster read failed; keeping \(bots.count) known bots", level: .warning, category: "bots")
            }
        }
        if !rosterReadFailed { applyHarnessRoster(roster) }
        if selectedBotID == nil || !bots.contains(where: { $0.id == selectedBotID }) {
            // [B2 bootstrap] The first roster after a cold start picks a bot to draw; nothing is
            // on screen to be moved, and the branch cannot fire while a bot is selected.
            selectedBotID = Self.defaultBot(in: bots, hostName: hostName)?.id
        }
        // The bot list's third line belongs to the list, but its read is a preview sweep (and a
        // reconcile of the open chat) that can wait behind the list: the launch gate only needs
        // the roster, so the previews fill in from the sweep instead of holding the splash.
        Task { [weak self] in await self?.loadBotPreviews() }
    }

    /// The host's own roster, and the route each of its bots uses.
    ///
    /// An empty array is an answer — "this host serves no harness bots", or "this host is older than
    /// the route" — and never an error the window shows: the engine's list is still on screen.
    ///
    /// The route's top-level `harness` flag is kept (`hostServesHarness`): it is the daemon saying
    /// it lists its own bots, which is what lets the app stop asking the engine for a roster on a
    /// host that has none.
    private func readHarnessRoster() async -> [HarnessBot] {
        rosterReadFailed = false
        rosterAnswerWasAuthoritative = false
        let generation = cacheGeneration
        let cache = diskCache
        guard let events = botEvents else { return [] }
        let marks: [String: Double] = lastRead.reduce(into: [:]) { into, pair in
            into[pair.key] = pair.value.timeIntervalSince1970
        }
        do {
            let document = try await events.roster(since: marks)
            guard generation == cacheGeneration, diskCache === cache else {
                rosterReadFailed = true
                ClientLog.note("discarded a stale roster answer after host/account switch", level: .info, category: "bots")
                return []
            }
            hostServesHarness = document.harness
            hostAuthorization = .authorized
            rosterAnswerWasAuthoritative = true
            return document.bots
        } catch BotEventsError.notHarnessBacked {
            guard generation == cacheGeneration, diskCache === cache else {
                rosterReadFailed = true
                return []
            }
            // The authenticated route answered that this host does not serve harness bots; this
            // is not an authoritative empty bot roster, so cached bots are kept.
            hostAuthorization = .authorized
            return []
        } catch {
            rosterReadFailed = true
            guard generation == cacheGeneration, diskCache === cache else {
                ClientLog.note("discarded a stale roster failure after host/account switch", level: .info, category: "bots")
                return []
            }
            if Self.isAuthenticationRefusal(error) { hostAuthorization = .authRequired }
            noteRefreshFailure("GET /v1/bots", error: error, category: "bots")
            return []
        }
    }

    /// Read the roster and paint it, before the socket and before `loadBots`.
    ///
    /// The launch's first question after health: it is one HTTP read, it is the only bot list a
    /// host with no engine can give, and the pane's empty state must not be chosen before it has
    /// answered.
    @discardableResult
    private func loadHarnessRoster() async -> [HarnessBot] {
        let roster = await readHarnessRoster()
        guard !roster.isEmpty else { return roster }
        applyHarnessRoster(roster)
        bots = Self.mergedBots(harness: roster)
        return roster
    }

    /// The roster as the bot list draws it.
    static func mergedBots(harness: [HarnessBot]) -> [Bot] {
        harness.map { row in
            let bot = row.bot
            return Bot(id: bot.id,
                       name: bot.name,
                       displayName: bot.displayName,
                       label: bot.label,
                       avatarInitials: bot.avatarInitials,
                       description: bot.description,
                       model: row.model ?? bot.model,
                       persona: row.persona ?? bot.persona,
                       category: row.category)
        }
    }

    /// Paint what the roster says: the third line, the stamp, and the badge.
    ///
    /// Called on every roster read (launch, reconnect, the sweep), so the values are written, not
    /// merged — the route's answer is a snapshot of this bot's conversation.
    /// A host timestamp at or before the bot's stored read frontier is already read — a stale
    /// positive count from an older snapshot must never bring its badge back.
    private func isCoveredByReadFrontier(_ botID: String, at date: Date?) -> Bool {
        guard let date, let mark = lastRead[botID] else { return false }
        return date <= mark
    }

    private func applyHarnessRoster(_ roster: [HarnessBot]) {
        harnessRoster = roster
        harnessUnread = [:]
        for row in roster {
            // A pending clear for a bot read without a host stamp is resolved by this
            // authoritative record before any badge/banner is raised.
            let pendingOld = reconcilePendingClear(botID: row.id, stamp: row.lastAt, hostCount: row.unread)
            if let line = Self.previewLine(row.previewLine) {
                botPreviews[row.id] = line
                botPreviewRaw[row.id] = row.previewLine
            }
            if let at = row.lastAt {
                recordActivity(for: row.id, at: at)
                // Only the bot's own answer is an incoming reply. The newest row may be the
                // owner's message (sent here or on another device); it may order the list and
                // fill the third line, but it must never badge or banner as a new message.
                if row.lastRole == "assistant", !pendingOld {
                    noteRemoteActivity(for: row.id, at: at)
                } else if row.id == visibleBotID {
                    markRead(row.id, at: at)
                }
                botPreviewTimes[row.id] = at
            }
            // The bot on screen has been read by definition: the answer was counted against a mark
            // taken before `noteRemoteActivity` moved it for the visible bot.
            if row.id == visibleBotID {
                unreadCounts[row.id] = nil
                unreadBots.remove(row.id)
                bumpUnreadRevision(row.id)
                continue
            }
            let covered = pendingOld || isCoveredByReadFrontier(row.id, at: row.lastAt)
            let count = covered ? 0 : max(0, row.unread)
            if count > 0 {
                harnessUnread[row.id] = count
                unreadCounts[row.id] = count
                unreadBots.insert(row.id)
            } else {
                unreadCounts[row.id] = nil
                unreadBots.remove(row.id)
            }
            bumpUnreadRevision(row.id)
        }
    }

    /// Read the host's roster again — the sweep's own tick when the relay is not up.
    ///
    /// On a harness-only host `transportIsUp()` is false (there is no socket to be up), so the
    /// 25-second clock that keeps every other bot's preview and badge current used to do nothing at
    /// all. This is that clock's other arm: one HTTP read, the same painting `loadBots` does.
    public func refreshHarnessRoster() async {
        let generation = cacheGeneration
        let cache = diskCache
        let roster = await readHarnessRoster()
        guard generation == cacheGeneration, diskCache === cache else { return }
        guard !rosterReadFailed, rosterAnswerWasAuthoritative else { return }
        applyHarnessRoster(roster)
        bots = Self.mergedBots(harness: roster)
    }

    /// Paint the cached third lines and times for any bot the host has not covered.
    ///
    /// Unread counts are deliberately *not* applied: a badge is a claim about right now, and a
    /// cached one would announce messages that may already have been read on another device.
    private func applyCachedPreviews(_ document: CachedChatList) {
        for (bot, preview) in document.previews where botPreviews[bot] == nil {
            if let line = Self.previewLine(preview.text) {
                botPreviews[bot] = line
                botPreviewRaw[bot] = preview.text
            }
            if let at = Self.seconds(preview.timestamp) { botPreviewTimes[bot] = at }
        }
    }

    /// The bot to open with: the host name itself when it is also a profile (a host paired as
    /// `assistant` should land on `assistant`), otherwise the first bot the host listed.
    static func defaultBot(in bots: [Bot], hostName: String) -> Bot? {
        let wanted = hostName.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return bots.first { $0.id.lowercased() == wanted || $0.name.lowercased() == wanted }
            ?? bots.first
    }

    /// The selected bot's sessions.
    ///
    /// `includeHidden` is deliberately not exposed here: on this backend a normal profile returns
    /// zero rows without it, so a bots surface that omits it shows every bot as empty.
    public func loadSessions() async {
        let bot = selectedBotID
        let epoch = botEpoch
        sessionsLoading = true
        // A new question, so the old answer no longer stands until this one lands: the gate reads
        // `sessionsAnswered` and must not see last bot's arrival as this bot's.
        sessionsAnswered = false
        defer {
            if epoch == botEpoch {
                sessionsLoading = false
                sessionsAnswered = true
            }
        }
        guard let bot else {
            sessions = []
            return
        }
        guard epoch == botEpoch else { return }
        // One bot, one endless conversation. The daemon stores it under `harness-<bot>`.
        let session = BotEventsClient.transcriptSession(for: bot)
        sessions = [SessionSummary(id: session,
                                   title: selectedBot?.displayName ?? bot,
                                   updatedAt: botPreviewTimes[bot],
                                   preview: botPreviews[bot],
                                   running: runningSessions.contains(session),
                                   messageCount: historyTotal)]
    }

    /// Fill in the bot list's preview lines, one `session.list` per bot.
    ///
    /// Cheap only if it stays lazy and bounded: bots already cached are skipped, and four calls
    /// are in flight at a time. On a host with fifteen profiles a serial sweep is fifteen round
    /// trips deep before the list stops being two lines per row, and a cold profile can take
    /// seconds to answer its first `session.list`.
    ///
    /// The sweep then ends by reconciling the open conversation: it is the only clock in the model
    /// that can notice a message the socket never carried at all.
    public func loadBotPreviews(force: Bool = false) async {
        await readPreviews(force: force)
        await reconcileOpenChatWithHost()
    }

    /// One follow-up read after an in-flight preview response was invalidated by a read mark.
    private func schedulePreviewsCatchUp() {
        guard !previewsCatchUpQueued else { return }
        previewsCatchUpQueued = true
        Task { [weak self] in
            guard let self else { return }
            self.previewsCatchUpQueued = false
            await self.loadBotPreviews(force: true)
        }
    }

    /// Read every bot's newest message. `loadBotPreviews` is what callers use.
    private func readPreviews(force: Bool) async {
        let ids = bots.map(\.id)
        guard !ids.isEmpty else { return }
        if previewsInFlight && !force { return }
        let generation = cacheGeneration
        let cache = diskCache
        let flightToken = UUID()
        previewsInFlight = true
        previewsInFlightToken = flightToken
        defer {
            // Only the request that still owns the flag clears it; a forced catch-up replaces it.
            if previewsInFlightToken == flightToken {
                previewsInFlight = false
                previewsInFlightToken = nil
            }
        }

        // First source: the bridge, which reads the host's own message table and answers every
        // bot in one request. It is the *newest* message whatever role wrote it — the gateway's
        // `session.list` preview is the first **user** message of the session (a title stand-in),
        // which is why a row built from it repeated the opening request for days.
        // The marks travel with the request: the host counts what it wrote after them, in the same
        // read that produces the third line. A bot this device has never opened has no mark, and
        // `noteRemoteActivity` seeds one on first sight — so a fresh install does not badge every
        // row (the same rule the unread dot already follows).
        let marks: [String: Double] = lastRead.reduce(into: [:]) { into, pair in
            if ids.contains(pair.key) { into[pair.key] = pair.value.timeIntervalSince1970 }
        }
        // Kept so a response computed against an old frontier can invalidate only the bots whose
        // mark advanced while it was in flight, rather than reapplying stale counts.
        let marksAtRequest = marks
        let revisionsAtRequest = unreadEventRevision
        let previewTimesBeforeResponse = botPreviewTimes
        // Now, which of the requests already open is this one. The list has several doors in here —
        // it appears, it is pulled to refresh, the app returns to the foreground, a turn finishes,
        // and the 25 s sweep — so the device log shows bursts of four or five reads inside three
        // seconds. Each answers with a *snapshot*, and a snapshot taken before a reply and landing
        // after one used to overwrite the count with the smaller one: the banner stood (it is
        // guarded by `lastRead`, which only moves forward) while the count went missing until the
        // next sweep. Reported 2026-11-14 as "the unread badge showed up a little late".
        previewsRequestID += 1
        let requestID = previewsRequestID

        // A read that failed is not a count of zero. The whole map used to be replaced with the
        // feed's, so one dropped request emptied every badge on the list and the next sweep filled
        // them back in — "late" again, and a lie about what is waiting either way. `nil` here means
        // "could not ask", and the last answer stands.
        // Cache-first, like the conversation pane. The list is the first thing drawn at launch and
        // one row's preview costs a request per bot on a host without the bridge route, so last
        // launch's copy goes up now and the host's answer overwrites it a moment later.
        // `applyCachedPreviews` fills only rows still empty, so it cannot win a race.
        if let cached = await cache.chatList() {
            guard generation == cacheGeneration, diskCache === cache else { return }
            applyCachedPreviews(cached)
        }

        var feed: BotPreviewFeed?
        do {
            feed = try await client.previews(since: marks)
        } catch {
            guard generation == cacheGeneration, diskCache === cache else { return }
            noteRefreshFailure("bots.previews", error: error, category: "sessions")
        }
        guard generation == cacheGeneration, diskCache === cache else { return }
        let changedMarks: Set<String> = Set(ids.filter { id in
            let now = lastRead[id]?.timeIntervalSince1970
            switch (now, marksAtRequest[id]) {
            case let (new?, old?): return abs(new - old) > 0.0005
            case (nil, nil): return false
            default: return true
            }
        })
        // An unread event arriving during this request (event stream, manual unread, roster
        // change) bumps that bot's revision. Its newer local unread must survive an older answer.
        let changedUnreadBots = changedMarks.union(ids.filter { id in
            (unreadEventRevision[id] ?? 0) != (revisionsAtRequest[id] ?? 0)
        })

        // Older than an answer this list already has: it was computed before that one and knows
        // less, so it is dropped whole rather than merged field by field.
        var fromBridge: [String: BotConversationPreview] = [:]
        var freshUnreadApplied = false
        if let feed, requestID >= previewsAppliedID {
            previewsAppliedID = requestID
            // Preserve any unread that changed while this request was in flight (new event, manual
            // mark-unread), never whole-map replacing it away.
            var applied: [String: Int] = [:]
            for bot in changedUnreadBots where ids.contains(bot) && bot != visibleBotID {
                if unreadBots.contains(bot) {
                    applied[bot] = max(1, unreadCounts[bot] ?? 1)
                } else if let count = unreadCounts[bot], count > 0 {
                    applied[bot] = count
                }
            }
            // Counts computed before a mark/revision changed are skipped for those bots; only bots
            // whose frontier and unread revision did not move take the host's value.
            for (bot, count) in feed.unread where ids.contains(bot) && !changedUnreadBots.contains(bot) {
                if let at = feed.previews[bot].flatMap({ Self.seconds($0.timestamp) }),
                   let known = previewTimesBeforeResponse[bot], at < known - 0.0005 { continue }
                let stamp = feed.previews[bot].flatMap { Self.seconds($0.timestamp) }
                if reconcilePendingClear(botID: bot, stamp: stamp, hostCount: count) { continue }
                let value = bot == visibleBotID ? 0 : max(0, count)
                if value > 0 { applied[bot] = value }
            }
            unreadCounts = applied
            unreadBots = Set(applied.keys)
            freshUnreadApplied = true
            fromBridge = feed.previews
        }
        // A stale/older answer applies neither unread nor preview text/time (it is dropped whole).
        // Harness counts are layered only on a fresh authoritative answer, and only for bots whose
        // frontier/revision did not move during the request.
        if freshUnreadApplied {
            for (bot, count) in harnessUnread where ids.contains(bot)
                && !changedUnreadBots.contains(bot) && count > 0 && bot != visibleBotID {
                unreadCounts[bot] = count
                unreadBots.insert(bot)
            }
        }
        if !changedUnreadBots.isEmpty, freshUnreadApplied {
            // Coalesced catch-up read: the host is asked again with the *current* frontier.
            schedulePreviewsCatchUp()
        }

        // Write-through after the host answered, and read-through when it did not: the third line
        // is the one piece of the list that is expensive to fetch (one request per bot on a host
        // without the bridge route), so it is worth keeping between launches.
        if let feed, freshUnreadApplied {
            // Do not roll cached preview text/time back to an older record for any bot.
            let rows = feed.previews.filter { bot, preview in
                guard ids.contains(bot),
                      let at = Self.seconds(preview.timestamp) else { return ids.contains(bot) }
                guard let known = previewTimesBeforeResponse[bot] else { return true }
                return at >= known - 0.0005
            }
            let unread = unreadCounts.reduce(into: [String: Int]()) { into, pair in
                guard ids.contains(pair.key), pair.value > 0, pair.key != visibleBotID else { return }
                if let at = Self.seconds(feed.previews[pair.key]?.timestamp ?? 0),
                   isCoveredByReadFrontier(pair.key, at: at) { return }
                into[pair.key] = pair.value
            }
            await cache.storePreviews(rows.mapValues { CachedPreview($0) }, unread: unread)
            guard generation == cacheGeneration, diskCache === cache else { return }
        } else if feed == nil, let cached = await cache.chatList() {
            guard generation == cacheGeneration, diskCache === cache else { return }
            applyCachedPreviews(cached)
        }
        // The third line and the order still apply from a stale answer — they are text and time,
        // not a claim about how much is waiting.
        if !fromBridge.isEmpty {
            for (bot, preview) in fromBridge where ids.contains(bot) {
                let previewStamp = Self.seconds(preview.timestamp)
                // An older record for this bot cannot roll its preview text, time or order back.
                if let previewStamp, let known = previewTimesBeforeResponse[bot],
                   previewStamp < known - 0.0005 { continue }
                let hostCount = feed?.unread[bot] ?? 0
                let pendingOld = reconcilePendingClear(botID: bot, stamp: previewStamp, hostCount: hostCount)
                let line = Self.previewLine(preview.text)
                if let line {
                    botPreviews[bot] = line
                    botPreviewRaw[bot] = preview.text
                }
                // The host's own timestamp for the newest message, so both devices order the list
                // the same way. Ordering by local activity meant a reply read on the phone never
                // moved that bot up on the Mac.
                if let at = Self.seconds(preview.timestamp) {
                    recordActivity(for: bot, at: at)
                    // The feed preview is the newest message whatever role wrote it. Only an
                    // assistant row is news and may raise a badge or banner; the owner's own
                    // message only orders the row and updates the preview/clock.
                    if preview.role == "assistant", !pendingOld {
                        noteRemoteActivity(for: bot, at: at)
                    } else if bot == visibleBotID {
                        markRead(bot, at: at)
                    }
                    botPreviewTimes[bot] = at
                    // The message this stamp belongs to is the one this device already holds
                    // (`line` is the last row of the thread on screen or of its snapshot): that is
                    // a confirmation, not news, so record what the rows now stand for. Without it
                    // a captured thread keeps `.distantPast` and the next open re-reads a
                    // conversation that has not moved — "it preloads, then loads again".
                    if let line, holdsNewestLine(line, for: bot) {
                        conversationCacheHostStamp[bot] = at
                        if bot == transcriptOwner { transcriptHostStamp[bot] = at }
                    }
                }
            }
        }

    }

    /// Re-read the open conversation shortly after a content event this app could not place.
    ///
    /// `messageDelta` arrives many times per turn and the socket may keep naming a runtime id the pane
    /// never learned, so each event would start its own read. Debounced to one read per burst: short
    /// enough that the reply lands almost immediately, long enough that a turn's deltas collapse into
    /// a single refresh.
    ///
    /// The read is also what *ends* the turn when its completion was the event that could not be
    /// placed: the host is the only authority left on whether anything is still running, and a
    /// refresh that finds it idle commits the streamed text and clears the thinking row (see
    /// `finishTurn`). Without that the pane kept the old answer and `(´･_･`) musing…` for ever while
    /// the bot list showed the reply — the report of a message that only arrives after switching
    /// bots, which is what forces a resume.
    private func scheduleOpenRefresh() {
        guard pendingOpenRefresh == nil, let sid = selectedSessionID, connection.isLive else { return }
        pendingOpenRefresh = Task { [weak self] in
            try? await Task.sleep(nanoseconds: 400_000_000)
            guard let self else { return }
            // The event that scheduled this read may have been the last one the socket carried.
            guard await self.transportIsUp() else {
                self.pendingOpenRefresh = nil
                return
            }
            // One bot has one conversation, so this read is also the follow: the host's own
            // transcript route is what puts a reply the frame could not place on screen.
            _ = await self.refreshTranscript(sid)
            self.pendingOpenRefresh = nil
        }
    }

    /// Re-read the open conversation when a sweep says the host has written since.
    ///
    /// The live socket is the fast path and covers a turn in progress. It is not the only writer on
    /// the host: another device's turn, an agent posting outside a run, a bot-to-bot transfer — all
    /// of those produce no `message.complete` on this socket, and until now nothing re-read an idle
    /// conversation, so the open chat was the one place that stayed behind while the row and the
    /// banner moved on (reported 2026-11-16). The refresh is in place: it neither clears the pane nor
    /// drops the pages already loaded, and `adoptResume` merges.
    ///
    /// **The gate is the conversation's own transport, not the relay.** `transportIsUp()` is false on
    /// a host with no engine — the socket is never dialled there — so this read, which is the only
    /// thing that repairs a missed turn, could not run on exactly the host that reports "the reply is
    /// in the notification but not in the chat". A harness conversation is the daemon's HTTP route
    /// (`GET /v1/bots/{bot}/messages`) and answers with no socket at all.
    private func reconcileOpenChatWithHost(_ reason: String = "the sweep") async {
        guard let bot = selectedBotID, let sid = selectedSessionID,
              !isStreaming, !sending, !isCompressing,
              !draftSessionIDs.contains(sid),
              latestHostStamp(for: bot) > (transcriptHostStamp[bot] ?? .distantPast) else { return }
        ClientLog.note("\(reason) saw a newer host message for \(bot): re-reading the open chat",
                       level: .info, category: "cache")
        await refreshTranscript(sid)
    }

    /// One re-read of the conversation on screen — and the only door to one.
    ///
    /// Three callers, no timer: a turn that just ended (`apply`, `.messageComplete`), the app coming
    /// back to the foreground with a bot selected (both shells' `scenePhase`), and the roster sweep
    /// (`loadBotPreviews`). Each asks the same question of the host — "is your newest row one this
    /// pane does not hold?" — so nothing is read when the pane is already current, and
    /// `openRefreshInFlight` collapses a burst into a single read. Deliberately not a poll: a clock
    /// re-reading a quiet conversation is a socket's job, and on a host with no engine there is no
    /// socket to be quiet.
    public func refreshOpenConversation(_ reason: String) async {
        guard !openRefreshInFlight else { return }
        openRefreshInFlight = true
        defer { openRefreshInFlight = false }
        // On a host with no engine the roster is the only clock, and it is where the stamp this read
        // is gated on comes from. One HTTP read first — `GET /v1/bots` — so the question "is the host
        // ahead of this pane?" is asked of the host's own answer rather than of a number the last
        // sweep left behind.
        await refreshHarnessRoster()
        // Coming back to the app is the moment a turn that ended while it was away shows up here.
        // The transcript read below is deliberately skipped while this window believes a turn is
        // running (`reconcileOpenChatWithHost`), so the spinner has to be settled first or the
        // foreground would keep a thinking badge over an answer already on the host.
        if let bot = selectedBotID {
            await refreshHarnessTurnState(bot)
        }
        await reconcileOpenChatWithHost(reason)
    }

    /// Ask the host whether this harness bot is still answering, and clear the local turn state on
    /// `running: false`.
    ///
    /// `isStreaming` used to clear only on a terminal frame (`message.done` / `turn.idle`). Events
    /// are not persisted — the ring is [`BotEventsClient`]'s bounded window — so a backgrounded app,
    /// or a reconnect after the ring rolled, never saw that frame and kept the spinner over a
    /// finished answer. `GET /v1/bots/{bot}/turn` is the daemon's turn registry, so the spinner
    /// follows it: on foreground/resume, on any `replay.gap`, when a stream re-dials, and after a
    /// send is accepted.
    ///
    /// Only `running: false` clears anything. A live turn is left exactly as it is (it may not have
    /// produced a delta yet), and a refused read leaves the last state rather than inventing idle.
    private func refreshHarnessTurnState(_ bot: BotID, evenWhileSending: Bool = false) async {
        let epoch = navigationEpoch
        guard navigationIsCurrent(epoch, bot: bot), let events = botEvents else { return }
        // A submit in flight has set `isStreaming` but has not necessarily claimed its turn on the
        // host yet: asking now can answer `running: false` about the *previous* turn and clear a
        // spinner that belongs to the message being posted. The after-send call passes
        // `evenWhileSending` because by then the POST has answered (a claim, or a refusal).
        guard evenWhileSending || !sending else { return }
        let serial = turnSerial
        guard let status = try? await events.turnStatus(bot: bot) else { return }
        guard navigationIsCurrent(epoch, bot: bot), serial == turnSerial else {
            ClientLog.note("discarded a stale turn snapshot for \(bot) (serial changed)", level: .info, category: "session")
            return
        }

        // A turn *is* running. This pane may have been showing another bot while it streamed, and
        // the daemon's event ring holds 256 frames — a chatty turn rolls them over in seconds — so
        // coming back to a bot that is answering gave a blank pane with no badge and no words until
        // the next live frame, which for a long tool call is minutes. The host keeps the running
        // answer outside that ring for exactly this read: say the turn is live, and put back what it
        // has said so far. Only into an empty bubble, so a pane that already has the words is not
        // folded onto itself.
        if status.running {
            // The host knows when this turn began and this window may not have seen it: take its
            // instant so the clock beside the state word covers the whole turn, not this dial.
            if let started = status.startedAt {
                botActivityStore.anchorRun(botID: bot, startedAt: started)
            }
            beginLiveActivityTurn(bot: bot, session: selectedSessionID,
                                  startedAt: status.startedAt ?? botActivityStore.turnClock(for: bot)?.startedAt)
            if !sending { isStreaming = true }
            if let sid = selectedSessionID { runningSessions.insert(sid) }
            if streamedText.isEmpty, let live = status.text, !live.isEmpty {
                setStreamed(live)
                ClientLog.note("GET /v1/bots/\(bot)/turn resumed a live turn with \(live.count) characters",
                               level: .info, category: "session")
            }
            // A window that just learned about a live turn is a window whose face is busy now: the
            // clock it was anchored to must reach the roster even before the next event does.
            syncActivityWithRunState()
            return
        }

        guard isStreaming || !runningSessions.isEmpty else { return }

        // Keep what this window already received: the host may not have persisted the answer yet,
        // and a foreground that dropped the visible words would be the bug this replaces. The row
        // append dedupes against what this turn already wrote.
        let finalText = streamedText
        let outcome: LiveTurnOutcome = finalText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? .cancelled : .completed
        // The host's authoritative /turn says nothing is running: this turn is terminal.
        endLiveActivityTurn(outcome, replyText: finalText)
        if outcome == .completed {
            notifyTurnFinished(botID: bot, text: finalText, outcome: .completed)
        }
        // The missed terminal frame must settle the same ordered timeline as messageComplete.
        flushLiveTurnStep()
        if !finalText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            appendAssistantRow(id: "recovered-\(bot)-\(UUID().uuidString)",
                               text: finalText, at: Date())
        }
        setStreamed("")
        sealedInterimKeys.removeAll()
        sealedCommentary.removeAll()
        isStreaming = false
        if let sid = selectedSessionID {
            runningSessions.remove(sid)
            // The same value a `message.complete` publishes, so the voice loop can speak a turn
            // that finished while the screen was away.
            if !finalText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                lastCompletion = TurnCompletion(session: sid, text: finalText, at: Date())
            }
            _ = await refreshHarnessTranscript(bot)
        }
        ClientLog.note("GET /v1/bots/\(bot)/turn says nothing is running: the spinner is cleared",
                       level: .info, category: "session")
    }

    /// Retry a dropped connection without losing the open session.
    public func retryConnection() async {
        // Manual Retry bypasses any cooldown and starts a fresh bounded burst on failure.
        launchRecoveryGeneration &+= 1
        launchRecoveryTask?.cancel()
        launchRecoveryTask = nil
        nextReconnectAt = nil
        let previous = selectedSessionID
        await start()
        guard connection.isLive else { return }
        if let previous, sessions.contains(where: { $0.id == previous }) {
            await select(previous)
        }
    }

    /// Bring the host connection up now instead of waiting for the next sweep.
    ///
    /// The question is `GET /v1/health`; there is no backoff to shorten.
    @discardableResult
    public func connectNow(reason: String) async -> Bool {
        if connection.isLive { return true }
        ClientLog.note("probing now (\(reason); \(connection.label))", level: .info, category: "connection")
        guard await probeHost() else { return false }
        hostReachable = true
        // A public health 200 is proof the process is up, not proof the roster, credential and
        // stream are ready. Run the one full start pass so recovery refreshes the list/session
        // and re-arms auth instead of latching a half-connected shell.
        await start()
        await checkHostUpdate()
        return connection.isLive
    }

    /// A host timestamp as a `Date`. Hosts write epoch seconds; a value that large in milliseconds
    /// is a different schema, not a date in the year 57000, so it is normalised here rather than
    /// trusted.
    static func seconds(_ raw: Double?) -> Date? {
        guard let raw, raw > 0 else { return nil }
        let value = raw > 100_000_000_000 ? raw / 1000 : raw
        return Date(timeIntervalSince1970: value)
    }

    /// The one line a bot row has room for: first non-blank line, clipped.
    public static func previewLine(_ text: String?) -> String? {
        guard let text else { return nil }
        // Markdown-aware projection, bounded after semantic extraction: bold/italic/code markers,
        // headings, lists, quotes and link destinations do not leak into home rows. Raw message
        // text is untouched. Works for cached, fresh, feed and completed-reply paths alike.
        return MarkdownPreview.line(text, limit: 120)
    }

    /// Begin **one** open of a bot: the synchronous half, before any screen is pushed.
    ///
    /// Everything here runs before the first `await`, which is the point: the cached snapshot is on
    /// screen before the navigation animation starts, so a conversation this device already holds
    /// never shows an empty pane. The order is the one `endlessSession` documents and must keep —
    /// capture the bot being left, clear, select, restore — and it is done here rather than in the
    /// pushed screen so the first frame the user sees is already the right transcript.
    ///
    /// Returns `false` when this bot is already opening. A second tap on the same row is then
    /// *nothing*: no second `Task`, no second push, no second resume. A tap on a different bot
    /// cancels the open in flight and starts this one instead.
    @discardableResult
    public func beginOpen(_ botID: String) -> Bool {
        if openingBotID == botID {
            // The row still says "Opening…" but no open is in flight: the marker was left behind
            // by a tap whose push never landed (the path did not change) or by an open that was
            // superseded. A stale marker must not make the row untappable for the life of the app:
            // clear it and let this tap start a fresh open.
            guard openTask == nil else { return false }
            openingBotID = nil
            openStartedAt = nil
            isOpeningConversation = false
        }
        openTask?.cancel()
        openTask = nil
        openGeneration &+= 1
        // The user is waiting: the launch sweep stands down (see `prefetchConversations`) — and it
        // stands down *now*, mid-walk, rather than after the bot it is warming.
        userOpenGeneration &+= 1
        prefetchTask?.cancel()
        prefetchTask = nil
        // The background fill of older rows belongs to the conversation being left.
        backfillTask?.cancel()
        backfillTask = nil
        backfillBotID = nil
        openingBotID = botID
        openFailure = nil
        if botID != selectedBotID {
            captureConversation(for: selectedBotID)
            resetForBotSwitch()
            // [B2 navigation] only a tap reaches this: `beginOpen` is the row (or the banner it
            // stands in for), and nothing background calls it.
            selectedBotID = botID
            activeRoom = nil
        }
        // Synchronous, and ahead of every host call: this is the paint that makes an open instant.
        // A pane that already holds *this* bot's rows is left alone — it may be a conversation the
        // person picked in All Sessions (`openSession`), and restoring the bot's snapshot over it
        // would replace what they just chose.
        let alreadyHolding = transcriptOwner == botID && !transcript.isEmpty
        let restored = alreadyHolding || restoreConversation(for: botID)
        isOpeningConversation = !restored
        // The host can open this bot's harness while the owner reads the transcript and types: the
        // first message of a conversation then starts at the prompt instead of paying for a process,
        // an `initialize` and a `session/new` (12.65 s → under 5 s, measured). Fire and forget, so
        // the open above is never held behind it — see `prewarmConversation`.
        prewarmConversation(botID)
        return true
    }

    /// Ask the host to open this bot's harness **before** the owner types.
    ///
    /// On the harness path the first message of a conversation is the slow one — the child is
    /// spawned, `initialize`d and given a session only when a message arrives — while the second
    /// message reuses all three (12.65 s vs 1.68 s on a live container). The app knows the
    /// conversation is about to be used several seconds early, so this asks the daemon for exactly
    /// what a turn's opening does, and nothing else.
    ///
    /// Deliberately fire-and-forget: never awaited by a tap, never retried, and *never* surfaced.
    /// The host answers 409 while the bot is answering a turn, 404 on a build without the route,
    /// and an older bridge has nothing to warm — every one of those is a line in this device's log,
    /// because a hint that did not land must not become an error on a screen the owner just opened.
    ///
    /// **One per bot per window.** The call sites are every open of a conversation and every return
    /// to the foreground, so a minute of use asked a dozen times for the same bot and printed a
    /// dozen "the host opened the session" lines — a storm in the log with one child behind it,
    /// because the host answers the repeats `already_warm`. A window in the app's own vocabulary
    /// (the same five minutes the daemon parks a session for) makes the repeat a no-op that never
    /// leaves the device, and the line is worded as what it is: an ask, not a session.
    public func prewarmConversation(_ botID: String) {
        let now = Date()
        if let asked = prewarmedAt[botID], now.timeIntervalSince(asked) < Self.prewarmRepeatWindow {
            return
        }
        prewarmedAt[botID] = now
        Task { [weak self] in
            guard let self else { return }
            do {
                try await self.client.prewarm(profile: botID)
                ClientLog.note("prewarm \(botID): asked the host to open the session (one per "
                               + "conversation; repeats are the host's own `already_warm`)",
                               level: .info, category: "session")
            } catch {
                ClientLog.note("prewarm \(botID) not taken: \(error.localizedDescription)",
                               level: .info, category: "session")
            }
        }
    }

    /// The app came back to the foreground with a bot on screen: the conversation is about to be
    /// used, so the same pre-warm is asked for here. Both shells' `scenePhase` calls this beside
    /// `refreshOpenConversation`, and it returns immediately.
    public func prewarmSelectedConversation() {
        guard let botID = selectedBotID else { return }
        prewarmConversation(botID)
    }

    /// Finish the open `beginOpen` started, on a deadline, with a failure the screen can offer a Retry for.
    ///
    /// The host call was never a blocking wait — `session.resume` is an `await` — but it was an
    /// unbounded one: the client's own timer is 120 s, and a resume queued behind the launch sweep
    /// on the host is indistinguishable from a frozen app. The deadline puts a sentence and a Retry
    /// over the cached rows after `openDeadline`; the call itself keeps running, so a resume that
    /// answers late still fills the chat and takes the sentence away.
    @discardableResult
    public func openNow(_ botID: String) async -> SessionID? {
        // A conversation can be on screen without a row tap: a banner, a deep link, a restore. The
        // gate is the same one the row uses, so those paths paint the cache and coalesce too.
        if openingBotID != botID {
            guard beginOpen(botID) else { return nil }
        } else if let inFlight = openTask {
            // Already running: a second caller (a `.task` that fired again, a banner and a tap
            // landing together) waits for *that* open rather than starting a competing one.
            let result = await inFlight.value
            guard selectedBotID == botID, !Task.isCancelled else { return nil }
            // A retry can already be opening the same bot when this waiter resumes.
            if openingBotID == botID, openTask == inFlight {
                openingBotID = nil
                isOpeningConversation = false
                openStartedAt = nil
                openTask = nil
            }
            return result
        }
        let generation = openGeneration
        openStartedAt = Date()
        // [B2 navigation] `select: true` is correct here and only here: `openNow` is what a tap
        // (or the banner that stands in for one) resolves to.
        let work = Task { @MainActor in await self.endlessSession(for: botID, select: true) }
        openTask = work
        // The pane stops waiting at the deadline; the host call is left running, because it is the
        // only thing that can answer and a resume that lands late still fills the chat. What the
        // deadline buys is the sentence and the Retry over the cached rows — a screen that is
        // waiting, instead of one that looks broken.
        let watchdog = Task { @MainActor in
            try? await Task.sleep(for: .seconds(Self.openDeadline))
            guard !Task.isCancelled, generation == self.openGeneration else { return }
            // A cached transcript already on screen stays readable: the connection banner owns a
            // slow/offline host, and the pane is not replaced by an "open failed" bar over rows
            // the person is reading. With nothing to read, the deadline still offers Retry.
            guard self.transcriptOwner != botID || self.transcript.isEmpty else { return }
            self.openFailure = OpenFailure(botID: botID,
                                           message: "the host has not answered in "
                                                    + "\(Int(Self.openDeadline))s",
                                           timedOut: true)
            // The pane shows the Retry; the row must stop claiming to be opening and its tap must
            // be able to start a fresh open instead of being refused by the gate for ever.
            self.openingBotID = nil
            self.isOpeningConversation = false
            self.openStartedAt = nil
        }
        let opened = await work.value
        watchdog.cancel()
        // A newer open owns the state now: its own `openNow` will clear what it set.
        guard generation == openGeneration, selectedBotID == botID else { return nil }
        openTask = nil
        isOpeningConversation = false
        openingBotID = nil
        openStartedAt = nil
        if let opened {
            // It answered after all, possibly after the deadline: take the sentence away.
            openFailure = nil
        } else if !work.isCancelled {
            // Not a cancellation: the host answered, and refused. When this device already painted
            // a cached transcript, keep reading it: the offline banner owns the connection error,
            // and the chat is not replaced by a failure notice that looks like the conversation is
            // unavailable. With nothing on screen, show the failure and its Retry as before.
            if transcript.isEmpty || transcriptOwner != botID {
                openFailure = OpenFailure(botID: botID,
                                          message: lastSendError ?? "the conversation could not be opened",
                                          timedOut: false)
            } else {
                openFailure = nil
            }
        }
        return opened
    }

    /// Leave an open. Called when the conversation's screen goes away, and only for its own bot: a
    /// screen that is disappearing *because* the next one was pushed must not cancel the next one.
    public func endOpen(_ botID: String) {
        // The screen is going away: the fill it started has nobody to arrive for. Only *this* bot's
        // fill — the screen that disappears because the next one was pushed must not cancel the
        // next bot's fill, which was started a moment ago.
        if backfillBotID == botID {
            backfillTask?.cancel()
            backfillTask = nil
            backfillBotID = nil
        }
        guard openingBotID == botID else { return }
        openTask?.cancel()
        openTask = nil
        openGeneration &+= 1
        openingBotID = nil
        isOpeningConversation = false
        openStartedAt = nil
    }

    /// Ask the host again for the conversation on screen, after the deadline or a refusal.
    public func retryOpen(_ botID: String) async -> SessionID? {
        openFailure = nil
        openingBotID = nil
        _ = beginOpen(botID)
        return await openNow(botID)
    }

    /// Switch bots.
    ///
    /// Everything on screen belongs to the bot it came from — the transcript, the pending
    /// questions, the half-streamed turn, the running set — so all of it is dropped *before* the
    /// new bot's list is fetched. A failed load therefore leaves an empty pane, never the previous
    /// bot's conversation under the new bot's name.
    public func selectBot(_ id: String?) async {
        let resolved = id ?? Self.defaultBot(in: bots, hostName: hostName)?.id
        // A second entry for the bot whose open is already in flight is the tap storm, not a second
        // switch: it would capture the half-restored pane and resume the same conversation again.
        if let resolved, resolved == openingBotID { return }
        guard resolved != selectedBotID else {
            await loadSessions()
            return
        }
        captureConversation(for: selectedBotID)
        resetForBotSwitch()
        // [B2 navigation] the bot list / restore picked this bot: a move the owner asked for.
        selectedBotID = resolved
        // Put the remembered pane on screen synchronously, before the model's network read.
        // A delayed label must not leave a cached chat empty or restore the previous bot later.
        activeRoom = nil
        if let resolved { restoreConversation(for: resolved) }
        let epoch = navigationEpoch
        await loadModelLabel()
        guard navigationIsCurrent(epoch, bot: resolved) else { return }
        await loadSessions()
        guard navigationIsCurrent(epoch, bot: resolved) else { return }
        // The bot's turn path decides which transport feeds this pane; the stream follows the
        // selection so one bot is subscribed at a time (see `syncTurnStream`).
        if let resolved { await syncTurnStream(bot: resolved) }
        guard navigationIsCurrent(epoch, bot: resolved) else { return }
        // The cards this bot's turn is still blocked on, as they were.
        if let resolved { pendingRequests = harnessPending[resolved] ?? [] }
    }

    /// Run the sweep under a task this model owns, so a tap can cancel it.
    ///
    /// The shells (iOS at launch and on every reconnect, the Mac behind its window) call this
    /// rather than awaiting `prefetchConversations` directly: a sweep awaited by a `.task` modifier
    /// is a sweep nobody can stand down, so a tap during launch waited for the rest of the roster.
    public func startPrefetch() {
        // The newest trigger wins: a reconnect's sweep should replace one that is still walking,
        // and a cancelled sweep stops at its next bot (it is only a cache warm).
        prefetchTask?.cancel()
        prefetchTask = Task { [weak self] in
            guard let self else { return }
            await self.prefetchConversations()
        }
    }

    /// Warm every bot's conversation in the background, so opening one paints instead of waiting.
    ///
    /// Asked for on 2026-11-16: "when the app is booted, load all bot chats in the background, so that
    /// when i go to each bot it doesnt have to load it fresh every single time after bootup".
    ///
    /// This is a *read*, not an open: it resolves the same conversation id `endlessSession` would
    /// (`CanonicalBotChat.plan`, the one authority for that question) and asks the host to **resume**
    /// it. A bot whose plan says `create` is skipped on purpose — a background sweep must never mint
    /// a session the person has not asked for.
    ///
    /// **Resolve, then resume.** `session.resume` is the only call that turns a stored id into rows
    /// for a conversation nothing is attached to. `session.history` looks like the read for this and
    /// is not: it resolves in-memory live sessions only (`session_registry.py::_sess_nowait` is
    /// `_sessions.get(sid)`; the `4001` says "client should resume the stored session"), so it
    /// answered "session not found" for every bot — with a `profile` and without one — and the sweep
    /// warmed nothing at all (build 0.1.612). A resume answers in 0.03–0.7 s and returns the messages
    /// itself, so one call per bot is the whole warm.
    ///
    /// The id is still asked of the host for *this bot* first: the id this device remembered is a
    /// hint at best, and when the host re-mints a bot's conversation the resume answers `4001`/`4007`
    /// — treated as a *stale id*, dropped, re-resolved once, resumed again — not as a per-bot error
    /// printed on every launch.
    ///
    /// **What is released, and why.** A resume registers a live session on the host attached to this
    /// connection's transport, and a session on a live transport is never reaped or LRU-evicted
    /// (`session_reaper.py::_session_is_lru_evictable` returns `_transport_is_dead(...)`), so eighteen
    /// warm resumes would pin eighteen idle records *and* schedule eighteen agent builds. Each one
    /// this sweep minted is therefore closed again straight away; one the host was already holding is
    /// left alone, because that is somebody's open pane and closing it ends their turn. A live-session
    /// read taken before the sweep is what tells the two apart.
    ///
    /// What it stores carries the moment it was read as the host stamp, so a return visit inside the
    /// freshness window may keep it without a resume: this is the one path where "the host has
    /// nothing newer" is a fact rather than a hope. Only a *complete* transcript is allowed to stand
    /// in for that resume — a paged one (`earlierCursor != nil`) has its older half still on the host,
    /// and its paging copy died with the release, so opening it resumes as it always did.
    public func prefetchConversations() async {
        // A bot's conversation is read when it is opened (`GET /v1/bots/{bot}/messages`) and the
        // pane keeps it in `conversationCache`. There is no second read to warm: one transcript per
        // bot, served over HTTP.
    }

    func captureConversation(for botID: String?) {
        guard let botID, let sessionID = selectedSessionID, !transcript.isEmpty else { return }
        conversationCache[botID] = ConversationSnapshot(sessionID: sessionID,
                                                       entries: transcript,
                                                       earlierCursor: earlierCursor,
                                                       historyTotal: historyTotal,
                                                       openRequests: pendingRequests,
                                                       contextUsed: contextUsed,
                                                       contextMax: contextMax)
        conversationCacheStamp[botID] = Date()
        // What this snapshot *contains*, not what the list happens to know: `transcriptHostStamp` is
        // the host stamp the rows on screen were read at, so a sweep that landed while the
        // conversation was open cannot make a stale snapshot look current. Unknown is `.distantPast`
        // — the eager direction, one resume at worst, never a reply shown as missing.
        conversationCacheHostStamp[botID] = transcriptHostStamp[botID] ?? .distantPast
        // Captured, not read: these rows are what was on screen, and nothing here knows what the
        // host wrote after them.
        conversationCacheReadFromHost[botID] = false
        ClientLog.note("cached \(transcript.count) rows for \(botID) before switching away",
                       level: .info, category: "cache")
        conversationCacheOrder.removeAll { $0 == botID }
        conversationCacheOrder.append(botID)
        while conversationCacheOrder.count > Self.conversationCacheLimit {
            let evicted = conversationCacheOrder.removeFirst()
            conversationCache.removeValue(forKey: evicted)
            conversationCacheHostStamp.removeValue(forKey: evicted)
            conversationCacheReadFromHost.removeValue(forKey: evicted)
        }
    }


    /// Adopt a resume's page without throwing away the pages the reader already loaded.
    ///
    /// See `TranscriptPaging.merge`: a resume carries only the newest page, so a plain assignment
    /// wiped every earlier page — and "load earlier" looked broken because the page it fetched was
    /// discarded by the next reconnect a few seconds later.
    private func adoptResume(_ entries: [TranscriptEntry], cursor: Int?, total: Int,
                             sessionID: String, botID: String? = nil) {
        // Whose rows these are, before they are merged into rows somebody else may be reading.
        let owner = botID ?? selectedBotID
        if let owner, !mayOwn(owner, writing: "a resume") { return }
        let merged = TranscriptPaging.merge(keeping: transcript, incoming: entries,
                                            incomingCursor: cursor, oldCursor: earlierCursor)
        if merged.entries.count > entries.count {
            ClientLog.note("resume kept \(merged.entries.count - entries.count) earlier rows",
                           level: .info, category: "paging")
        }
        // The rows land **undecorated**, and the sent pictures are attached by a pass off the main
        // actor a moment later (`scheduleDecoration`). `decorate` reads the attachment vault and the
        // bytes of every picture the chat sent, and on a 6,778-row chat it ran *inside* this adopt —
        // a synchronous per-row pass on the main actor at exactly the moment the reader is waiting
        // for the pane, which is the stutter this removed. The text is what must be there
        // immediately; a picture attached 20 ms later is invisible as a delay.
        replaceTranscript(merged.entries)
        // The scroll-jump report in one line: a transcript whose *first* row changes is a
        // transcript the reader's position cannot survive, so say when it happened and what it was
        // replaced with. Without this the app can only say that the pane moved.
        if !transcript.isEmpty, merged.entries.first?.id != transcript.first?.id {
            ClientLog.note("transcript replaced (\(transcript.count) → \(merged.entries.count) rows, "
                           + "first row \(transcript.first?.id ?? "-") → "
                           + "\(merged.entries.first?.id ?? "-"))",
                           level: .info, category: "session")
        }
        transcriptOwner = owner
        earlierCursor = merged.cursor
        historyTotal = total
        if let owner { scheduleDecoration(for: owner, sessionID: sessionID) }
    }

    /// Attach the sent pictures to the rows just adopted, off the main actor.
    ///
    /// Skips entirely when this session has no vault records, which is every conversation that has
    /// never sent a file: no task, no second publish, nothing to lose. When there are records the
    /// join runs detached and the result is only drawn if the transcript is still the one the join
    /// was computed against — a turn arriving, a bot switch or a pager fetch in the meantime wins,
    /// and the next adopt decorates it anyway.
    private func scheduleDecoration(for botID: String, sessionID: String) {
        guard SentAttachmentVault.hasRecords(sessionID: sessionID) else { return }
        decorationGeneration &+= 1
        let generation = decorationGeneration
        let rows = transcript
        Task { @MainActor in
            let decorated = await SentAttachmentVault.decorated(rows, sessionID: sessionID)
            guard generation == self.decorationGeneration,
                  self.transcriptOwner == botID,
                  self.selectedBotID == botID,
                  self.selectedSessionID == sessionID,
                  self.transcript.count == rows.count,
                  self.transcript.last?.id == rows.last?.id else { return }
            // The only thing that changed is what the rows carry, not their ids — exactly the
            // rewrite ids cannot see. Bump the generation, or both caches would keep serving the
            // undecorated rows and a sent picture would never appear.
            self.replaceTranscript(decorated)
        }
    }

    /// Whether a write of `botID`'s rows may land on the transcript that is on screen.
    ///
    /// Two facts, both cheap: the bot that asked is the bot on screen, and the rows already there
    /// (if any) belong to that same bot. A refusal is logged rather than silent — a dropped adopt
    /// nobody can see is next week's mystery, and this one is *supposed* to be the quiet path.
    private func mayOwn(_ botID: String, writing what: String) -> Bool {
        guard selectedBotID == botID else {
            ClientLog.note("refused \(what) for \(botID): \(selectedBotID ?? "no bot") is on screen",
                           level: .warning, category: "session")
            return false
        }
        guard transcriptOwner == nil || transcriptOwner == botID else {
            ClientLog.note("refused \(what) for \(botID): the transcript holds "
                           + "\(transcriptOwner ?? "nobody")'s rows", level: .warning, category: "session")
            return false
        }
        return true
    }

    /// Put a remembered conversation back on screen, before any network call is made.
    ///
    /// Paint a warmed conversation for `botID`, if the background sweep filled one.
    ///
    /// Public because the conversation pane restores *before* it awaits: a spinner over a cache the app
    /// already holds is the difference between a warm launch and one that looks cold.
    @discardableResult
    public func restoreConversation(for botID: String) -> Bool {
        guard mayOwn(botID, writing: "a cached conversation") else { return false }
        // One memory-restore attempt per visit: beginOpen and endlessSession both ask, and the
        // second ask used to re-run usage restore and log twice for the same bot/visit.
        if lastRestoreAttemptBot == botID, lastRestoreAttemptVisit == openGeneration { return false }
        lastRestoreAttemptBot = botID
        lastRestoreAttemptVisit = openGeneration
        // The count first, and synchronously: it is the half of the row that a fresh launch used to
        // lose. `restoreContextUsage` paints from the last number this device heard for the bot —
        // keyed to the session it was measured on — or draws nothing at all when it never had one.
        // When a snapshot is here too, its own numbers (captured with its session) outrank the disk.
        restoreContextUsage(for: botID, session: conversationCache[botID]?.sessionID)
        guard let snapshot = conversationCache[botID] else {
            // One log per visit, not one per lookup: beginOpen and endlessSession both ask about
            // the same visit after process death. The disk tier then reports its own hit/miss.
            if lastCacheMissBot != botID || lastCacheMissVisit != openGeneration {
                lastCacheMissBot = botID
                lastCacheMissVisit = openGeneration
                ClientLog.note("no cached conversation for \(botID) in memory (visit \(openGeneration)); checking disk",
                               level: .info, category: "cache")
            }
            return false
        }
        // …and the durable sum, off the host's own route, without blocking the paint: the number a
        // harness host reports is the conversation's total (`GET /v1/bots/{bot}/usage`), and a
        // launch that has never heard a frame still draws it a moment later. Started, never waited
        // on: this method is synchronous on purpose (see `docs/APPS.md`), and a host that cannot
        // answer leaves the row as it was. Only after a real hit, never on a miss.
        requestUsageRefresh(for: botID)
        ClientLog.note("restored \(snapshot.entries.count) cached rows for \(botID)",
                       level: .info, category: "cache")
        selectedSessionID = snapshot.sessionID
        replaceTranscript(snapshot.entries)
        transcriptOwner = botID
        earlierCursor = snapshot.earlierCursor
        historyTotal = snapshot.historyTotal
        // Cached requests are historical: an approval from a previous process is never presented
        // as live or still answerable. Only a fresh host frame/read may raise a request card.
        pendingRequests = []
        if let used = snapshot.contextUsed {
            contextUsed = used
            contextMax = snapshot.contextMax
            contextUsageSession = snapshot.sessionID
        }
        return true
    }

    /// Put the pill's memory of this bot on screen now, before the async read answers.
    ///
    /// Called on every switch: with a remembered answer the pill is right immediately; with none it
    /// stays on the fallback word the view draws, which is what it did before — no worse, and never
    /// another bot's model.
    private func applyCachedModelName(for botID: String?) {
        guard let botID, let remembered = cachedModelNames[botID] else {
            modelLabel = nil
            modelProvider = nil
            return
        }
        modelLabel = remembered.label
        modelProvider = remembered.provider
    }

    private func resetForBotSwitch() {
        backfillTask?.cancel()
        backfillTask = nil
        backfillBotID = nil
        decorationGeneration &+= 1
        selectedSessionID = nil
        cachedTranscriptSavedAt = nil
        // Leaving the turn's bot is not a terminal outcome: clear local identity silently so the
        // Live Activity coordinator removes its card by selection policy, never as "Done".
        liveTurnLedger.clearSilently()
        liveActivityTurn = nil
        turnSerial &+= 1
        // The id-to-durable map belongs to the launch, not to the bot: draining it here would make
        // a return to a conversation this process already resolved ask again for nothing. It is
        // cleared only by the model's own lifetime.
        // Drafts are scoped to the bot that created them (a draft has no profile on the host yet).
        draftSessionIDs = []
        sessions = []
        transcript = []
        transcriptOwner = nil
        earlierCursor = nil
        historyTotal = 0
        loadingEarlier = false
        earlierAnchor = nil
        setStreamed("")
        resetLiveReasoning()
        liveToolStore.clear()
        isStreaming = false
        runningSessions = []
        pendingRequests = []
        // Including the claim: the pair on screen was measured on the bot being left, and the next
        // bot's own record (if it has one) is restored a line later by `restoreConversation`.
        clearContextUsage()
        compactionNotice = nil
        sending = false
        lastSendError = nil
        queueActionFailure = nil
        queueOperationInFlight = nil
        lastQueueTarget = nil
        lastQueueKind = nil
        queuedEditedText = nil
        // A badge belongs to the conversation it was put on: the previous bot's must not survive
        // the switch even for the frame it takes to load the new one.
        reactionsTask?.cancel()
        reactions = [:]
        // And so does the model on the pill. Every door that switches bots re-reads it
        // (`loadModelLabel`) a moment later; until that answer lands the honest state is "none",
        // not the model of the bot that was just left.
        modelLabel = nil
        modelProvider = nil
    }

    /// The host's own timestamp for the newest message it holds for a bot.
    ///
    /// `botPreviewTimes` is written from the host's answer (`previews`, or a `session.list` row), so
    /// it is a *host* stamp; comparing it with `Date()` would be comparing two clocks. It is
    /// compared only with the stamps recorded in `conversationCacheHostStamp` /
    /// `transcriptHostStamp`, never with the device's clock.
    private func latestHostStamp(for botID: String) -> Date {
        botPreviewTimes[botID] ?? .distantPast
    }

    /// Whether the newest message this device holds for `botID` is the one `line` names.
    ///
    /// `line` is the host's newest message as the bot list renders it (normalised by
    /// `previewLine`, the same projection both sides use), so an equal pair means the host has
    /// *confirmed what is already held* rather than announced something new.
    ///
    /// It is the one current-ness fact a **captured** snapshot can offer. A capture records the
    /// stamp the rows on screen were read at, and those rows carry no host stamp of their own — so
    /// when the sweep's stamp arrives *after* the capture it is compared against `.distantPast` and
    /// reads as "the host has written since" for a thread whose last row *is* the host's newest
    /// message. That is the redundant reload reported as "it preloads, then loads again"
    /// (2026-11-17). The trade this makes: a newer message that repeats the previous line verbatim
    /// is indistinguishable from the one already held, so it is treated as held — the unread badge
    /// (`noteRemoteActivity`) is the second witness that something arrived.
    private func holdsNewestLine(_ line: String, for botID: String) -> Bool {
        if botID == transcriptOwner, let onScreen = Self.newestLine(in: transcript) {
            return onScreen == line
        }
        guard let snapshot = conversationCache[botID] else { return false }
        return Self.newestLine(in: snapshot.entries) == line
    }

    /// The last row of a thread as the list would print it.
    private static func newestLine(in entries: [TranscriptEntry]) -> String? {
        // Reasoning is a client-side row the host never lists, so it cannot be the newest message.
        entries.last { $0.role != .reasoning }.flatMap { previewLine($0.text) }
    }

    /// The transcript on screen now contains the host's newest message for this bot.
    ///
    /// Two effects, because both follow from the same fact: the cache/host stamp is advanced, and
    /// the bot's badge is cleared. A badge the thread cannot clear is a defect, not a cosmetic
    /// issue — the owner's screenshot was cody's window open on an unread of 1.
    private func markTranscriptCurrent() {
        guard let bot = selectedBotID else { return }
        transcriptHostStamp[bot] = latestHostStamp(for: bot)
        clearUnread(bot)
    }

    /// Drop a bot's unread dot, count and marks, because its conversation is on screen and current.
    ///
    /// The mark moves to the host's own newest stamp, never to this device's clock: the comparison
    /// that lights a row next time is against host timestamps, and a fast device clock would place
    /// the mark in the host's future and silence that bot for good.
    private func clearUnread(_ botID: String) {
        let had = unreadBots.contains(botID) || (unreadCounts[botID] ?? 0) > 0 || (harnessUnread[botID] ?? 0) > 0
        let snapshotCount = max(1, unreadCounts[botID] ?? harnessUnread[botID] ?? 1)
        clearDeliveredReplyAlerts(for: botID)
        unreadBots.remove(botID)
        unreadCounts[botID] = nil
        harnessUnread[botID] = nil
        bumpUnreadRevision(botID)
        if let stamp = hostActivityStamp(botID) {
            markRead(botID, at: stamp)
        } else if had {
            // No host watermark: remember a scoped pending-clear intent instead of inventing a
            // device-clock future timestamp that could hide a legitimate reply.
            pendingClearBots.insert(botID)
            pendingClearSnapshot[botID] = snapshotCount
            pendingClearSnapshotAt[botID] = nil
            savePendingClears()
        }
        guard had else { return }
        ClientLog.note("cleared \(botID)'s badge: its transcript is current",
                       level: .info, category: "session")
    }

    /// Clear the per-turn state a *different* conversation's rows must not inherit.
    ///
    /// Deliberately narrower than `resetForBotSwitch`: the bot does not change, so its drafts, model
    /// label and bot-scoped lists stay, while the live bubble, tools and context gauge belong to the
    /// turn of the conversation being left.
    private func resetForMovedConversation() {
        earlierCursor = nil
        historyTotal = 0
        turnRowStart = 0
        setStreamed("")
        resetLiveReasoning()
        liveToolStore.clear()
        isStreaming = false
        runningSessions = []
        contextUsed = nil
        contextMax = nil
        pendingRequests = []
        compactionNotice = nil
        sealedInterimKeys.removeAll()
        sealedCommentary.removeAll()
        loadingEarlier = false
        earlierAnchor = nil
    }

    /// Remember that a session moved while it was not the one on screen.
    private func noteUnseen(_ session: SessionID) {
        // A runtime id is not a second conversation. Since the host service hands out a fresh runtime id
        // every time a session is attached (and the prefetch sweep attaches many), treating each one as
        // "a session moved" made every return to a bot look like news: the transcript resumed, replaced
        // its rows, and the content shifted under the reader's hands. `sessionAliases` carries the
        // runtime→stored mapping, so an aliased id is a session we already know by its stored name.
        guard sessionAliases[session] == nil else { return }
        guard unseenSessions.insert(session).inserted else { return }
        unseenSessionOrder.append(session)
        while unseenSessionOrder.count > Self.unseenSessionLimit {
            unseenSessions.remove(unseenSessionOrder.removeFirst())
        }
    }

    /// Whether an event carries something a transcript can paint (and therefore something that has to
    /// reach the right conversation). A context gauge or a bare `session.updated` names a session but
    /// draws nothing, so a moved one is recorded, never worth a resume.
    private static func carriesContent(_ event: ClientEvent) -> Bool {
        switch event {
        case .messageDelta, .messageComplete, .thinkingDelta, .interimMessage,
             .toolStart, .toolProgress, .toolComplete:
            return true
        case .ready, .state, .request, .requestCancelled, .contextUsage, .turnUsage,
             .sessionUpdated, .reactionUpdated, .error, .botMessage, .unknown:
            return false
        }
    }

    /// The session an event names, for the events that name one.
    private static func session(of event: ClientEvent) -> SessionID? {
        switch event {
        case .messageDelta(let session, _),
             .messageComplete(let session, _),
             .thinkingDelta(let session, _),
             .interimMessage(let session, _, _, _),
             .toolStart(let session, _, _, _),
             .toolProgress(let session, _, _),
             .toolComplete(let session, _, _, _, _, _),
             .contextUsage(let session, _, _, _),
             .turnUsage(let session, _, _, _, _),
             .botMessage(let session, _),
             .sessionUpdated(let session):
            return session
        case .ready, .state, .request, .requestCancelled, .reactionUpdated, .error, .unknown:
            return nil
        }
    }

    /// One session id as this window knows it.
    ///
    /// `sessionAliases` is the map from the runtime id the host minted for an attach — and the
    /// durable id it named beside it — to the id the conversation is held under. Every frame that
    /// names a conversation has to go through it: the two apps are attached at different moments, so
    /// the same conversation reaches each of them under a different runtime id, and comparing the
    /// raw strings is how one device's frame was dropped by the other.
    private static func resolveSession(_ session: SessionID,
                                       aliases: [SessionID: SessionID]) -> SessionID {
        aliases[session] ?? session
    }

    /// Record the transcript for a session so leaving and coming back is instant.
    private func remember(_ id: SessionID, entries: [TranscriptEntry], cursor: Int?, total: Int) {
        guard !entries.isEmpty else { return }
        // The transcript is display data, not a second image store. The vault and the disk cache
        // own bytes; keeping them here multiplies every picture by the number of remembered chats.
        let stripped = entries.map { entry -> TranscriptEntry in
            guard !entry.attachments.isEmpty else { return entry }
            let attachments = entry.attachments.map {
                SentAttachment(id: $0.id, name: $0.name, isImage: $0.isImage, imageData: nil)
            }
            return TranscriptEntry(id: entry.id, rowID: entry.rowID, role: entry.role,
                                   presentation: entry.presentation, text: entry.text, at: entry.at,
                                   tool: entry.tool, attachments: attachments, botMessage: entry.botMessage)
        }
        recentTranscripts[id] = RecentTranscript(entries: stripped, earlierCursor: cursor, total: total)
        recentTranscriptOrder.removeAll { $0 == id }
        recentTranscriptOrder.append(id)
        while recentTranscriptOrder.count > 8, let oldest = recentTranscriptOrder.first {
            recentTranscriptOrder.removeFirst()
            recentTranscripts.removeValue(forKey: oldest)
        }
    }

    /// Write the rows on screen to the device cache, without making anyone wait for the disk.
    ///
    /// Fire-and-forget on purpose: a transcript is written after a resume, a finished turn and a
    /// page load — holding those up on I/O would trade a visible speed-up for a cache. The store is
    /// an actor, so the writes serialize there, and a failure only means the next launch misses.
    private func cacheTranscriptSoon(_ id: SessionID?) {
        guard !cacheBusy, let id, !draftSessionIDs.contains(id), !transcript.isEmpty else { return }
        let entries = transcript
        let cursor = earlierCursor
        let total = historyTotal
        let cache = diskCache
        cacheWrites.enqueue(CacheWriteKey(store: ObjectIdentifier(cache), session: id)) {
            _ = await cache.storeMessages(entries, for: id, cursor: cursor, total: total)
        }
    }

    /// Paint the on-disk copy of a bot's conversation, before the open makes any host call.
    ///
    /// Keyed by the id this device remembered rather than the host's canonical one, because the
    /// canonical identity *is* a round trip and a conversation already on this device must not wait
    /// for it. The store is an actor, so the read and the decode are off the main actor; the paint
    /// itself is one assignment, which is what the first frame draws.
    ///
    /// - Returns: whether rows were painted. `false` means there is nothing on disk for this bot
    ///   (a first visit, a cache that was reset), and the pane keeps saying what it is doing.
    @discardableResult
    private func paintDiskCopy(for botID: String) async -> Bool {
        // A pane that already holds rows is a warm return or a pick in All Sessions; neither is
        // this path's to overwrite.
        guard transcript.isEmpty else { return false }
        // Native harness conversations are keyed by the canonical route id the host transcript
        // writes use (`harness-<bot>`), even when no legacy defaults hint was ever stored.
        let remembered = pinnedSessionPicks[botID] ?? Self.defaults.string(forKey: Self.endlessKey(botID))
        let hint: String = (remembered?.isEmpty == false ? remembered : nil)
            ?? BotEventsClient.transcriptSession(for: botID)
        guard !hint.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        let preferences = await diskCache.preferences()
        guard preferences.messagesEnabled else {
            ClientLog.note("disk transcript cache disabled for \(botID); no offline copy will be painted",
                           level: .info, category: "cache")
            return false
        }
        let painted = await paintCachedConversation(hint, botID: botID)
        if !painted, selectedBotID == botID, transcript.isEmpty {
            ClientLog.note("disk transcript miss for \(botID) (\(hint)): not cached, evicted or corrupt",
                           level: .info, category: "cache")
        }
        return painted
    }

    /// Put the last cached copy of a chat on screen before the host answers.
    ///
    /// Shared by both open paths — a plain `select` and the endless-chat opener — so a cold launch
    /// shows the conversation immediately instead of an empty pane for however long the resume
    /// takes. It is also what an offline launch falls back to. When the host answers, `adoptResume`
    /// merges its rows over these, keeping the cached earlier pages.
    @discardableResult
    private func paintCachedConversation(_ id: SessionID, botID: String? = nil) async -> Bool {
        // Capture the owner before disk I/O, including the nil-bot path, and never replace
        // rows that arrived while the read was suspended.
        let owner = botID ?? selectedBotID
        let epoch = navigationEpoch
        guard navigationIsCurrent(epoch, bot: owner), transcript.isEmpty,
              let cached = await diskCache.messages(for: id) else { return false }
        guard navigationIsCurrent(epoch, bot: owner), transcript.isEmpty else { return false }
        let index = await diskCache.links(for: id)
        guard navigationIsCurrent(epoch, bot: owner), transcript.isEmpty else { return false }
        if let owner, !mayOwn(owner, writing: "a cached transcript") { return false }
        // The vault join reads one small file and the bytes of the pictures this chat sent, so it
        // runs off the main actor; the owner is checked again afterwards because a bot switch during
        // that read is exactly what the check exists to catch.
        let decorated = await SentAttachmentVault.decorated(cached.messages, sessionID: id)
        guard navigationIsCurrent(epoch, bot: owner), transcript.isEmpty else { return false }
        if let owner, !mayOwn(owner, writing: "a cached transcript") { return false }
        selectedSessionID = id
        replaceTranscript(decorated)
        // The same rewrite ids cannot see: the paint fills in what a transcript without the vault
        // lacks, keeping every id exactly where it was.
        if let index { replaceTranscript(index.attachMissing(to: transcript)) }
        transcriptOwner = owner
        earlierCursor = cached.cursor
        historyTotal = cached.total
        cachedTranscriptSavedAt = Date(timeIntervalSince1970: cached.savedAt)
        turnRowStart = transcript.count
        ClientLog.note("painted \(cached.entries.count) cached rows before the resume",
                       level: .info, category: "cache")
        return true
    }

    public func select(_ id: SessionID) async {
        // A pick is a visit, not a change of ownership: the number on screen belongs to the
        // conversation being left, so the claim is dropped *before* the id moves.
        clearContextUsage()
        selectedSessionID = id
        noteSessionOwner(id)
        refreshReactions()
        // Paint what this process already knows before touching the network.
        if let cached = recentTranscripts[id] {
            replaceTranscript(SentAttachmentVault.decorate(cached.entries, sessionID: id))
            earlierCursor = cached.earlierCursor
            historyTotal = cached.total
        } else {
            transcript = []
            earlierCursor = nil
            historyTotal = 0
        }
        transcriptOwner = selectedBotID
        turnRowStart = 0
        setStreamed("")
        resetLiveReasoning()
        liveToolStore.clear()
        isStreaming = false
        restoreContextUsage(for: selectedBotID, session: id)
        pendingRequests = []
        let epoch = navigationEpoch
        let owner = selectedBotID
        if transcript.isEmpty {
            await paintCachedConversation(id)
        }
        guard navigationIsCurrent(epoch, bot: owner), selectedSessionID == id else { return }
        if let bot = owner {
            _ = await refreshHarnessTranscript(bot)
        }
    }

    /// Re-derive state after the app comes back without destroying a turn that is still arriving.
    private func reconcile(afterReconnect sid: SessionID) async {
        guard let bot = selectedBotID else { return }
        await refreshHarnessTurnState(bot)
        if !isStreaming { await refreshHarnessTranscript(bot) }
    }

    /// Re-read the open transcript **in place**: no empty pane, no cleared turn state, no flicker.
    ///
    /// - Returns: whether the host answered with this conversation's rows.
    @discardableResult
    private func refreshTranscript(_ sid: SessionID) async -> Bool {
        guard !draftSessionIDs.contains(sid) else { return false }
        guard let bot = selectedBotID else { return false }
        return await refreshHarnessTranscript(bot)
    }

    /// Finish a turn the host says is over, keeping the words this app already received.
    ///
    /// `message.complete` is the fast path, and it used to be the *only* path that committed the
    /// streamed text and cleared the thinking row. Every other way a turn ends left both behind: the
    /// completion dropped because it named a session this window could not place, the completion lost
    /// with a socket that had re-attached to another bot's session (the events of a live turn carry no
    /// session id on the wire, so the socket's last attach decides who owns them), or the turn
    /// finishing while the socket was down. The reply was on the host and in the bot list's preview,
    /// and the open pane sat on the previous message under a `musing…` row until the reader left the
    /// bot and came back — which is the whole report.
    ///
    /// Deliberately the same rule `reconcile` uses after a reconnect, applied here so the two paths
    /// cannot disagree: adopt the host's rows, then append anything this client streamed that the
    /// host has not persisted, rather than discarding words the reader can already see.
    /// A refusal said in a sentence a person can act on. The host already writes one; a dropped
    /// connection does not.
    private static func retireReason(_ error: Error) -> String {
        if let localized = error as? LocalizedError, let description = localized.errorDescription {
            return description
        }
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain || ns.domain == NSPOSIXErrorDomain {
            return "the host could not be reached, so nothing was changed"
        }
        return error.localizedDescription
    }

    /// True only while `sendCardAction` is driving the ordinary `send()` path: the words are a
    /// card's chosen option, so they travel as a hidden prompt and never draw a user bubble.
    private var sendingCardAction = false

    public func send() async {
        let cardAction = sendingCardAction
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        // An attachment on its own is a complete message: a PDF with no comment is a normal thing
        // to send, and refusing it here made "attach a file, tap send" look like a dead button.
        guard let sid = selectedSessionID, !sending,
              !text.isEmpty || !pendingAttachments.isEmpty else { return }
        // The cached conversation is readable offline, but writes need an authorized live host.
        // Do not queue, replay or optimistically send anything while disconnected.
        if !canPerformRemoteActions {
            lastSendError = remoteActionBlockReason
                ?? "You're offline — this cached conversation is read-only until the host reconnects."
            return
        }
        // Looking up the live turn crosses actors. Block a second Send before that
        // lookup so both corrections and ordinary sends hold the same claim.
        sending = true
        let sendOperation = UUID()
        sendOperationID = sendOperation
        defer {
            if sendOperationID == sendOperation {
                sending = false
                sendOperationID = nil
            }
        }
        // A second send into a turn the host is still answering is a **correction**, not a second
        // prompt — and for a driver that takes one it goes in without asking. On a Dunebot host
        // there is no busy policy to queue it: the one mid-turn verb the daemon has is
        // `POST /v1/bots/{bot}/messages/{turn}/steer`. So the composer decides nothing: the words go
        // to that route and the host's answer (`202`, or the `501` sentence) is what the owner sees.
        //
        // The route is now the whole story on every driver: a steerable one injects the words, every
        // other one keeps them in a host-side queue and fires them as the next turn when this one
        // ends. The composer therefore does not pre-judge the driver any more — asking first is what
        // made a mid-turn message on dsh and opencode look like a refusal. A host too old to queue
        // still answers `501`, and that falls through to the same cancel-and-send offer as before.
        if isStreaming, !text.isEmpty, replyTarget == nil, pendingAttachments.isEmpty,
           let bot = selectedBotID {
            let epoch = navigationEpoch
            let originalDraft = draft
            let turn = await liveHostTurn(for: bot)
            // Navigation can replace the composer while the actor lookup is suspended.
            // A missing turn would also consume the new draft via the ordinary send path.
            guard navigationOwns(epoch, bot: bot) else { return }
            guard draft == originalDraft, pendingAttachments.isEmpty, replyTarget == nil else {
                lastSendError = "Your draft changed. Nothing was sent. Review it and send again."
                return
            }
            if let turn {
                draft = ""
                await steer(text, turnID: turn)
                return
            }
        }
        let originBot = selectedBotID
        let originScope = storageScope
        let originEpoch = navigationEpoch
        let outgoingAttachments = pendingAttachments
        func stillOwnsComposer() -> Bool {
            storageScope == originScope && navigationOwns(originEpoch, bot: originBot)
        }
        func restoreFailedDraft() {
            guard !cardAction, !text.isEmpty, storageScope == originScope else { return }
            // The composer stays editable during upload and submission.
            let followup = selectedBotID == originBot ? draft : storedDraft(for: originBot)
            let recovered = followup.isEmpty ? text : text + "\n\n" + followup
            if selectedBotID == originBot {
                draft = recovered
            } else {
                storeDraft(recovered, for: originBot)
            }
        }

        // A reply selected during upload belongs to the next message.
        let outgoingReply = replyTarget
        let attachedNames = pendingAttachments.map(\.name)
        // The bubble draws what was sent: the host's transcript carries no attachment metadata, so
        // this list is the only thing that can put a picture in the chat.
        let sentAttachments = pendingAttachments.map { attachment in
            SentAttachment(name: attachment.name,
                           isImage: attachment.isImage,
                           imageData: attachment.isImage ? attachment.data : nil,
                           size: attachment.data.count)
        }
        // The turn was claimed at entry; `defer` releases it however this ends.
        lastSendError = nil
        draft = ""
        if let bot = selectedBotID { recordActivity(for: bot) }

        // Attachments are uploaded *before* the turn so a failure cannot leave a phantom message
        // in the transcript, and so a file's `@file:` reference can travel in the same prompt.
        var refs: [String] = []
        var uploadedIDs = Set<UUID>()
        if !outgoingAttachments.isEmpty {
            // The turn carries **references**, not bytes: the host stores the file in the bot's own
            // profile folders and answers with the `@image:`/`@file:` line the daemon parses
            // (`harness/images.rs`).
            do {
                for attachment in outgoingAttachments {
                    guard stillOwnsComposer(), let bot = originBot else {
                        throw CancellationError()
                    }
                    let uploaded: HarnessAttachment
                    if let uploader = sendAttachmentUploader {
                        uploaded = try await uploader(attachment, bot)
                    } else if let events = botEvents {
                        uploaded = try await events.upload(bot: bot, name: attachment.name,
                                                           data: attachment.data,
                                                           isImage: attachment.isImage)
                    } else {
                        throw BotEventsError.notHarnessBacked
                    }
                    guard stillOwnsComposer() else { throw CancellationError() }
                    refs.append(uploaded.reference)
                    uploadedIDs.insert(attachment.id)
                    // Cached under the reference the transcript will quote back, so a relaunch
                    // draws the picture without a second round trip.
                    let location = AttachmentLocation.reference(profile: bot,
                                                                path: uploaded.relativePath)
                    AttachmentImageStore.save(attachment.data, as: location.cacheKey)
                }
            } catch {
                if stillOwnsComposer() { lastSendError = error.localizedDescription }
                ClientLog.note("send with attachments failed: \(error.localizedDescription)",
                               level: .error, category: "send")
                restoreFailedDraft()
                return // keep both the words and the attachments: nothing was sent
            }
        }
        var outgoing = text.isEmpty
            ? refs.joined(separator: "\n")
            : (refs.isEmpty ? text : refs.joined(separator: "\n") + "\n\n" + text)

        // A reply quotes what it answers, in the form every markdown reader knows.
        if let reply = outgoingReply {
            let quoted = reply.snippet
                .split(separator: "\n", omittingEmptySubsequences: false)
                .map { "> \($0)" }
                .joined(separator: "\n")
            outgoing = "\(quoted)\n\n" + outgoing
        }

        // A message typed while a turn is running goes to the host as a mid-turn prompt: its busy
        // policy decides whether this steers the running turn, redirects it, or runs after it. What
        // must NOT happen is the client pretending a new turn started — that used to wipe the live
        // answer and the tool cards on screen.
        let isMidTurn = isStreaming && runningSessions.contains(sid)
        let optimisticID = UUID().uuidString

        // An interrupted turn leaves its cards live; they belong to that turn, above this message.
        if !isMidTurn { flushLiveTools() }
        // The bubble shows what the user typed; an attachment-only send names its files instead of
        // rendering an empty row.
        let bubbleText = text.isEmpty ? attachedNames.joined(separator: ", ") : text
        // A card action is a control, not typed words: no optimistic bubble for it, here or in the
        // stored transcript the host writes with `kind = "card"`.
        if !cardAction {
            transcript.append(TranscriptEntry(id: optimisticID, role: .user, text: bubbleText,
                                              at: Date(), attachments: sentAttachments))
            // Remembered for the next launch: a transcript reloaded from the host has no pictures.
            SentAttachmentVault.record(sessionID: sid, text: bubbleText, attachments: sentAttachments)
        }
        var markedRunning = false
        if !isMidTurn {
            setStreamed("")
            resetLiveReasoning()
            compactionNotice = nil
            isStreaming = true
            markedRunning = runningSessions.insert(sid).inserted
            // The turn's clock starts here, not at the host's first frame: a model that thinks for
            // half a minute before saying anything is still a turn that began when the person sent.
            syncActivityWithRunState()
        }
        let activityRevision = sessionActivityRevision[sid, default: 0]
        do {
            try await submitTurn(sid: sid, text: outgoing)
            if stillOwnsComposer() {
                // Only an accepted send consumes its attachments and reply. New selections stay.
                pendingAttachments.removeAll { uploadedIDs.contains($0.id) }
                if let reply = outgoingReply, replyTarget == reply { replyTarget = nil }
            }
        } catch {
            guard stillOwnsComposer() else {
                restoreFailedDraft()
                return
            }
            // A turn the host is already answering is not a dead end — it is the correction path.
            // The fast path above decides by *local* state (`isStreaming`), and a pane re-open or a
            // restored cache drops that flag, so the send left as a second prompt and came back
            // `409 turn_running`: the composer showed "the bot is already answering a turn" and the
            // owner's words went nowhere. Ask the host — `GET /v1/bots/{bot}/turn` is the registry
            // that knows, and it is asked here rather than read from the cached id, because a pane
            // that has forgotten the turn has forgotten the id too, which is the whole failure.
            // Text-only steering would drop a quote or file references. Recover those sends below.
            if Self.isTurnAlreadyRunning(error), outgoing == text,
               let bot = selectedBotID, let events = botEvents,
               let live = try? await events.turnStatus(bot: bot),
               stillOwnsComposer(), live.running, let turn = live.turnID {
                transcript.removeAll { $0.id == optimisticID }
                if !isMidTurn { isStreaming = true }
                ClientLog.note("the send answered 409 turn_running; steering \(turn) instead",
                               level: .info, category: "send")
                await steer(text, turnID: turn)
                return
            }
            guard stillOwnsComposer() else { restoreFailedDraft(); return }
            let ownsOptimisticActivity = sessionActivityRevision[sid, default: 0] == activityRevision
            if ownsOptimisticActivity {
                if markedRunning { runningSessions.remove(sid) }
                if !isMidTurn, selectedSessionID == sid { isStreaming = false }
            }
            // Nothing reached the host: take the turn back off the face. A `setStreaming(false)`
            // here would show "Done (00:00:00)" over a message that was never sent.
            if ownsOptimisticActivity, !isMidTurn, let bot = sessionBots[sid] ?? selectedBotID {
                botActivityStore.abandonRun(for: bot)
            }
            lastSendError = error.localizedDescription
            ClientLog.note("send failed: \(error.localizedDescription)",
                           level: .error, category: "send")
            restoreFailedDraft()
            // By id, not by position: switching bots or sessions while the submit was in flight
            // empties the transcript, and a blind `removeLast()` would trap on it.
            transcript.removeAll { $0.id == optimisticID }
        }
    }

    /// A card button was tapped: send its action text as the bot's next prompt without ever drawing
    /// it as a message the person typed. The card's own tick is the visible answer; the host marks
    /// the prompt row hidden so no device, now or after a reload, shows "APPROVE c-…" in the chat.
    public func sendCardAction(_ text: String) async {
        let action = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !action.isEmpty, !sending else { return }
        let typed = draft
        draft = action
        sendingCardAction = true
        defer { sendingCardAction = false }
        await send()
        // Never leave the action's words in the composer; put back whatever the person was typing.
        if draft.isEmpty || draft == action { draft = typed }
    }

    // MARK: Which path runs this bot's turns

    /// Hand one prompt to whichever path runs this bot's turns.
    ///
    /// A harness bot's prompt is the daemon's own route (`POST /v1/bots/{bot}/messages`): it claims
    /// the turn, persists the rows and streams the reply on the bot's event stream — the same stream
    /// `AppModel` already applies. `.unknown` is the honest delivery there: the daemon answers
    /// `accepted` when the bot was idle, or `steered`/`queued` when a turn was already answering
    /// (a send is never refused for being busy), and none of those is one of the engine's four
    /// mid-turn dispositions, so nothing is announced that the daemon did not say.
    private func submitTurn(sid: SessionID, text: String) async throws {
        if let writer = sendTurnWriter { try await writer(sid, text); return }
        let card = sendingCardAction
        guard let bot = selectedBotID, let events = botEvents else {
            throw BotEventsError.notHarnessBacked
        }
        // Subscribe **before** the prompt, and wait for the stream to be open. The daemon publishes
        // a turn's frames to whoever is attached at that moment, so a POST that beats the dial is a
        // turn the person watches as "nothing happening" — the 15-second gap in the owner's log.
        // `ensureStream` is idempotent for this bot and conversation, so a stream already open
        // (opened when the bot was selected) costs nothing and is never re-dialled per turn.
        let epoch = navigationEpoch
        let scope = storageScope
        do {
            try await events.ensureStream(bot: bot, session: sid)
        } catch {
            // Not fatal: the daemon keeps a ring of the turn's frames and replays them to the next
            // subscriber, so the words arrive even from a stream that opened late. Sending anyway is
            // the point — the person's words are not the stream's hostage.
            ClientLog.note("the turn stream for \(bot) did not open before the send ("
                           + "\(error.localizedDescription)); sending anyway — the daemon replays the turn "
                           + "from its ring", level: .warning, category: "session")
        }
        guard storageScope == scope, navigationOwns(epoch, bot: bot) else {
            throw CancellationError()
        }
        harnessStreamBot = bot
        observeHarnessEvents()
        if card {
            _ = try await events.send(bot: bot, text: text, card: true)
        } else {
            _ = try await events.send(bot: bot, text: text)
        }
        // A turn can end before this POST returns (a refusal, or an answer with no text). The
        // spinner follows the host's registry from the first moment, not a local timer: if `/turn`
        // already says it is over, this clears it now instead of waiting for a terminal frame that
        // may have been published before the stream attached.
        await refreshHarnessTurnState(bot, evenWhileSending: true)
    }

    /// Point the event stream at the bot on screen.
    ///
    /// Called when a bot is selected and before the first send. `start` is idempotent for the same
    /// bot and conversation, so a re-appearing view cannot open a second stream and double a delta.
    private func syncTurnStream(bot: BotID) async {
        let epoch = navigationEpoch
        guard navigationIsCurrent(epoch, bot: bot), let events = botEvents else { return }
        // The conversation the frames are drawn into: the one on screen for this bot, or the
        // daemon's own `harness-<bot>` when nothing is open yet.
        let session = selectedSessionID ?? BotEventsClient.transcriptSession(for: bot)
        await events.start(bot: bot, session: session)
        guard navigationIsCurrent(epoch, bot: bot) else { return }
        harnessStreamBot = bot
        observeHarnessEvents()
    }

    // MARK: Opening a harness bot's conversation

    /// Open the conversation a harness bot keeps on the host.
    ///
    /// The stored transcript is the daemon's own (`GET /v1/bots/{bot}/messages`) and the stream is
    /// its event route; neither involves the engine. The stream is subscribed **before** the read so
    /// a turn another device starts between the two is still seen, and `start` is idempotent for this
    /// bot and conversation.
    private func openHarnessConversation(_ botID: String) async -> SessionID? {
        guard !Task.isCancelled, selectedBotID == botID, let events = botEvents else { return nil }
        let session = BotEventsClient.transcriptSession(for: botID)
        selectedSessionID = session
        let epoch = navigationEpoch
        let generation = openGeneration
        // The cache is already usable: a re-read should not blank or cover it.
        isOpeningConversation = transcriptOwner != botID || transcript.isEmpty
        defer {
            if navigationOwns(epoch, bot: botID), generation == openGeneration {
                isOpeningConversation = false
            }
        }
        await syncTurnStream(bot: botID)
        guard navigationIsCurrent(epoch, bot: botID), generation == openGeneration else { return nil }
        do {
            let page = try await events.transcript(bot: botID, limit: Self.harnessTranscriptPage)
            // The bot may have been left (or another tap started) while the page was in flight; a
            // late answer must not fill a pane that now belongs to somebody else.
            guard navigationIsCurrent(epoch, bot: botID), generation == openGeneration else { return nil }
            transcript = page.rows.compactMap(Self.harnessEntry)
            transcriptOwner = botID
            historyTotal = page.total
            earlierCursor = page.cursor.map { Int($0) }
            earlierLoads = 0
            earlierAnchor = nil
            if let newest = page.rows.last?.at { transcriptHostStamp[botID] = newest }
            selectedSessionID = session
            // Keep the bounded recent-chat copy current: a host page read is real conversation
            // content and is what an offline launch later paints.
            cacheTranscriptSoon(session)
            return session
        } catch {
            guard navigationIsCurrent(epoch, bot: botID), generation == openGeneration else { return nil }
            if let refusal = error as? BotEventsError, case .notHarnessBacked = refusal {
                lastSendError = "this bot has no stored conversation on the host"
            } else {
                lastSendError = "could not open the conversation: \(error.localizedDescription)"
            }
            ClientLog.note("harness transcript for \(botID) failed: \(error.localizedDescription)",
                           level: .error, category: "session")
            return nil
        }
    }

    /// How many rows one open reads. The daemon clamps at 200; a screenful and a half fills the pane
    /// and `earlierCursor` pages the rest.
    static let harnessTranscriptPage = 100

    /// Re-read the open harness conversation, keeping rows the host's page has not caught up with.
    private func refreshHarnessTranscript(_ botID: String) async -> Bool {
        let epoch = navigationEpoch
        guard navigationIsCurrent(epoch, bot: botID), let events = botEvents else { return false }
        do {
            let page = try await events.transcript(
                bot: botID,
                limit: max(Self.harnessTranscriptPage, transcript.count)
            )
            guard navigationIsCurrent(epoch, bot: botID) else { return false }
            let rows = page.rows.compactMap(Self.harnessEntry)
            let hostIDs = Set(rows.map(\.id))
            // A row this device is still holding that the page predates (a message sent a moment
            // before the read) stays at the end: the host has it, this read was simply earlier.
            //
            // A row whose **words** the page now carries is not pending — it is that row, appended
            // here under a local id when the completion event landed before the host's row was
            // readable — and keeping both printed the reply twice. That is what a re-read at the end
            // of a turn made the pane do, so the completion's own row is matched by text before it is
            // kept.
            let said = Set(rows.filter { $0.role == .assistant }
                .map { $0.text.trimmingCharacters(in: .whitespacesAndNewlines) })
            let pending = transcript.filter { entry in
                guard !hostIDs.contains(entry.id) else { return false }
                guard entry.role == .assistant else { return true }
                return !said.contains(entry.text.trimmingCharacters(in: .whitespacesAndNewlines))
            }
            transcript = rows + pending
            transcriptOwner = botID
            historyTotal = max(page.total, rows.count)
            earlierCursor = page.cursor.map { Int($0) }
            if let newest = page.rows.last?.at { transcriptHostStamp[botID] = newest }
            transcriptReloads += 1
            cacheTranscriptSoon(selectedSessionID)
            return true
        } catch {
            // One line per disconnect: a sweep that lands while the host is unreachable fails the
            // same way every 25 seconds, and repeating that turns one dead wire into five warnings,
            // each paired with the sweep line that woke it. `ready` clears it — a stream that comes
            // back makes the next failure news again.
            if !refreshFailureNoted {
                refreshFailureNoted = true
                ClientLog.note("harness transcript refresh failed: \(error.localizedDescription)",
                               level: .warning, category: "session")
            }
            return false
        }
    }

    /// One stored harness row as the transcript draws it.
    ///
    /// The daemon's roles are its own (`user`, `assistant`, `tool`, `system`); anything else is drawn
    /// as a system line rather than dropped, so a row this build does not model is still readable.
    static func harnessEntry(_ row: HarnessTranscriptRow) -> TranscriptEntry? {
        // A bot message's `text` is the bare words: the host keeps the labelled sentence for the
        // agent, and the row draws the sentence-free copy. An empty one is still a row — the host
        // does not write an empty exchange, and dropping it would hide the traffic this exists for.
        if let bot = row.botMessage {
            let role: TranscriptEntry.Role = bot.isOutgoing ? .assistant : .user
            return TranscriptEntry(id: "harness-\(row.id)", rowID: row.id, role: role,
                                   text: bot.text, at: row.at, botMessage: bot)
        }
        guard !row.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        let role: TranscriptEntry.Role
        switch row.role {
        case "user": role = .user
        case "assistant": role = .assistant
        case "tool": role = .tool
        default: role = .system
        }
        return TranscriptEntry(id: "harness-\(row.id)", rowID: row.id, role: role,
                               text: row.text, at: row.at, queued: row.queued)
    }

    /// One acknowledgement line in the composer, cleared on its own.
    ///
    /// The same surface `announce` uses, for sentences that are news rather than errors — "that
    /// request is no longer waiting" is a race between two devices, and an error banner over a card
    /// that simply expired would be a lie about what the person did wrong.
    private func announceNote(_ text: String) {
        deliveryNotice = text
        Task { [weak self] in
            try? await Task.sleep(nanoseconds: 6_000_000_000)
            if self?.deliveryNotice == text { self?.deliveryNotice = nil }
        }
    }

    // MARK: Attachments

    /// A picked attachment, held on the device until the user actually sends.
    ///
    /// Nothing is uploaded at pick time: a cancelled composer or a failed send must not leave an
    /// image queued on the host for a turn that never happened.
    /// The message a reply is anchored to. Quoted into the prompt on send, so the host — and the
    /// model — see which "this" the reply is about instead of guessing from adjacency.
    public struct ReplyTarget: Identifiable, Equatable, Sendable {
        public let id: String
        public let author: String
        public let snippet: String
    }

    @Published public var replyTarget: ReplyTarget?

    public func reply(to entry: TranscriptEntry) {
        let author = entry.role == .user ? "you" : (bots.first { $0.id == selectedBotID }?.displayName ?? "Dunebot")
        let body = entry.displayText.trimmingCharacters(in: .whitespacesAndNewlines)
        let snippet = body.count > 240 ? String(body.prefix(240)) + "…" : body
        replyTarget = ReplyTarget(id: entry.id, author: author, snippet: snippet)
    }

    /// Quote just the selected words — a fragment of a longer reply, not the whole message.
    public func quote(_ selectedText: String) {
        let body = selectedText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !body.isEmpty else { return }
        let snippet = body.count > 240 ? String(body.prefix(240)) + "…" : body
        let author = bots.first { $0.id == selectedBotID }?.displayName ?? "Dunebot"
        replyTarget = ReplyTarget(id: "quote-\(UUID().uuidString)", author: author, snippet: snippet)
    }

    public func clearReply() { replyTarget = nil }

    /// What the host did with a message sent while a turn was running, said in words the composer
    /// can show. Cleared on its own — it is an acknowledgement, not a state.
    @Published public var deliveryNotice: String?

    public func clearDeliveryNotice() { deliveryNotice = nil }

    public struct PendingAttachment: Identifiable, Equatable, Sendable {
        public let id: UUID
        public let name: String
        public let isImage: Bool
        public let data: Data

        public init(id: UUID = UUID(), name: String, isImage: Bool, data: Data) {
            self.id = id
            self.name = name
            self.isImage = isImage
            self.data = data
        }
    }

    /// How many files may wait in the composer before the next pick is refused.
    public static let maxPendingAttachments = 8

    /// The client's byte limit for one attachment, in sync with
    /// `AttachmentBudget.maximumBytes` in the phone app (8 MiB decoded, which encodes to
    /// ~10.7 MiB and fits one 16 MiB websocket frame). The modules cannot share the symbol,
    /// so the number is duplicated here on purpose — change all three together.
    public static let maxAttachmentBytes = 8 * 1024 * 1024

    public func addPendingAttachment(name: String, data: Data, isImage: Bool) {
        guard !data.isEmpty else {
            lastSendError = "That attachment is empty."
            return
        }
        // A camera roll is HEIC by default and the host's image route refuses that extension, so the
        // picture is re-encoded here — before the size check, because a JPEG can be larger or smaller
        // than the HEIC it came from and the user should be judged against what will actually travel.
        let transcoded = isImage
            ? ImageTranscoding.jpegIfNeeded(name: name, data: data)
            : ImageTranscoding.Result(name: name, data: data, converted: false)
        let name = transcoded.name
        let data = transcoded.data
        guard data.count <= Self.maxAttachmentBytes else {
            lastSendError = "That attachment is larger than the 8 MB limit."
            return
        }
        // Eight is the point past which the composer bar becomes a wall and the prompt a pile of
        // references; refusing with a sentence beats silently dropping the seventh pick.
        guard pendingAttachments.count < Self.maxPendingAttachments else {
            lastSendError = "Eight attachments at a time — send these first."
            return
        }
        pendingAttachments.append(PendingAttachment(name: name, isImage: isImage, data: data))
    }

    public func removePendingAttachment(_ id: UUID) {
        pendingAttachments.removeAll { $0.id == id }
    }

    public func interrupt() async {
        // Stop is addressed to the **bot**, not to a turn id: the hub ends whatever this bot is
        // running, so a stale (or absent) `message.start` can no longer turn the button into a
        // no-op. The relay's `session.interrupt` is the engine's, and with no engine there is
        // nothing behind it — the button looked live and did nothing.
        guard canPerformRemoteActions else { lastSendError = remoteActionBlockReason; return }
        guard let bot = selectedBotID, let events = botEvents else { return }
        announceNote("Stopping…")
        do {
            _ = try await events.stop(bot: bot)
            // Stop succeeded: the host confirmed cancellation of this bot's running turn.
            if liveActivityTurn?.botID == bot {
                endLiveActivityTurn(.cancelled)
                notifyTurnFinished(botID: bot, text: nil, outcome: .cancelled)
            }
        } catch {
            ClientLog.note("stop of \(bot) failed: \(error.localizedDescription)",
                           level: .warning, category: "session")
            announceNote("Could not stop the turn: \(error.localizedDescription)")
        }
        // The owner pressed Stop; the composer is idle the moment they did.
        isStreaming = false

    }

    // MARK: Sessions (macOS workspace additions)

    /// Start a fresh conversation on the host and open it.
    public func newSession(model: String? = nil, provider: String? = nil) async {
        _ = (model, provider)
        guard let bot = selectedBotID else { return }
        await startHostConversation(bot, announced: "Started a new conversation")
    }

    /// Hand-picked sessions waiting to be honoured once, by bot.
    private var pinnedSessionPicks: [String: SessionID] = [:]

    /// Open a session the user picked by hand (the All Sessions sheet) and make the pick stick.
    public func openSession(_ id: SessionID, for botID: String) async {
        guard !Task.isCancelled else { return }
        if botID != selectedBotID {
            captureConversation(for: selectedBotID)
            resetForBotSwitch()
            selectedBotID = botID
            let epoch = navigationEpoch
            await loadModelLabel()
            guard navigationIsCurrent(epoch, bot: botID) else { return }
        }
        pinnedSessionPicks[botID] = nil
        _ = await openHarnessConversation(botID)
    }

    /// Which conversation a bot owns, **without moving the screen**.
    public func conversationID(for botID: String) async -> SessionID? {
        if let pinned = pinnedSessionPicks[botID] { return pinned }
        return BotEventsClient.transcriptSession(for: botID)
    }

    /// The one door that both **resolves a conversation and moves the screen**.
    public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {
        guard select else { return await conversationID(for: botID) }
        guard !Task.isCancelled else { return nil }
        if botID != selectedBotID {
            // The transcript, tools and streaming state on screen belong to the bot being left —
            // they are kept first so a return visit paints from the snapshot.
            captureConversation(for: selectedBotID)
            resetForBotSwitch()
            let previous = selectedBotID
            selectedBotID = botID
            ClientLog.note("opened \(botID) (was \(previous ?? "nothing"))",
                           level: .info, category: "session")
        }
        // Cached, so the pane has something the instant it is asked; the HTTP read then replaces it.
        // The in-memory snapshot is instant, but after process death it is empty: paint the
        // durable disk copy before any network await, fenced by the same visit generation.
        let restored = (transcriptOwner == botID && !transcript.isEmpty)
            || restoreConversation(for: botID)
        var hasCachedRows = restored
        var epoch = navigationEpoch
        let generation = openGeneration
        if !hasCachedRows {
            hasCachedRows = await paintDiskCopy(for: botID)
            // Painting the cached copy assigns its session id, which is a legitimate bump of the
            // navigation epoch within this same visit; fence on the bot/open generation here and
            // adopt the new epoch for the rest of the read.
            guard !Task.isCancelled, selectedBotID == botID, generation == openGeneration else {
                return nil
            }
            epoch = navigationEpoch
        }
        isOpeningConversation = !hasCachedRows
        defer {
            // The nested open settles its own session assignment. Only clear this outer marker
            // if the selection is still the one that entered it.
            if navigationOwns(epoch, bot: botID), generation == openGeneration {
                isOpeningConversation = false
            }
        }
        await loadModelLabel()
        guard navigationIsCurrent(epoch, bot: botID), generation == openGeneration else { return nil }
        let opened = await openHarnessConversation(botID)
        // `openHarnessConversation` assigning this conversation's session id legitimately bumps
        // the navigation epoch. Fence on the bot and visit generation here (not the old epoch), and
        // adopt the new epoch — otherwise the first open returns nil and the composer stays disabled.
        guard !Task.isCancelled, selectedBotID == botID, generation == openGeneration else { return nil }
        epoch = navigationEpoch
        if opened == nil, transcriptOwner == botID, !transcript.isEmpty, let cachedID = selectedSessionID {
            // The cached conversation stays readable (and its draft composable) while offline; the
            // host read failed, not the open. Send is separately blocked while disconnected.
            return cachedID
        }
        return opened
    }

    public func resetEndlessSession(for botID: String) {
        let key = Self.endlessKey(botID)
        let stored = Self.defaults.string(forKey: key)
        Self.defaults.removeObject(forKey: key)
        // Remember what was forgotten: the bridge route cannot clear its row, so without this the
        // next open would read the same id back and reopen the conversation the user just dropped.
        if let stored, !stored.isEmpty {
            Self.defaults.set(stored, forKey: Self.resetKey(botID))
        }
        // A reset conversation must not come back from the disk cache either — that is exactly the
        // resurrection the in-memory cache already guards against.
        if let stored, !stored.isEmpty {
            let cache = diskCache
            // A discard supersedes a queued snapshot for this session and follows any in-flight one.
            cacheWrites.enqueue(CacheWriteKey(store: ObjectIdentifier(cache), session: stored)) {
                await cache.discard(stored)
            }
        }
        guard let stored, selectedSessionID == stored else { return }
        // The conversation on screen is the one just forgotten: leaving its bubbles up would let
        // the user keep typing into a session nothing will reopen.
        conversationCache.removeValue(forKey: botID)
        conversationCacheOrder.removeAll { $0 == botID }
        conversationCacheHostStamp.removeValue(forKey: botID)
        conversationCacheReadFromHost.removeValue(forKey: botID)
        selectedSessionID = nil
        transcript = []
        transcriptOwner = nil
        pendingRequests = []
        setStreamed("")
        resetLiveReasoning()
        liveToolStore.clear()
        isStreaming = false
        // The conversation this number was measured on is being forgotten, so the stored copy goes
        // with it: a reset chat must not reopen showing the size of the one that was deleted.
        clearContextUsage()
        forgetContextUsage(for: botID)
        compactionNotice = nil
        runningSessions.remove(stored)
    }

    /// A menu's "reset conversation": forget the bot's conversation and open a fresh one at once.
    ///
    /// `resetEndlessSession` on its own leaves an empty pane — no transcript, and a composer that
    /// cannot send until something opens a session — so a menu that only cleared would look like
    /// the app had lost the conversation instead of starting a new one. The old session stays on
    /// the host, because deleting history is not what "reset" means here.
    /// Whether compact / reset can run. Both act on the open *bot*'s conversation, and neither
    /// makes sense mid-turn — which is the whole condition, said once.
    public var canActOnConversation: Bool { !isStreaming && selectedBotID != nil }

    /// The model's reasoning, expanded on arrival instead of waiting for a click.
    @Published public var reasoningExpandedByDefault: Bool {
        didSet { Self.defaults.set(reasoningExpandedByDefault, forKey: Keys.reasoningExpanded) }
    }

    public func resetConversation() async {
        guard canPerformRemoteActions else { lastSendError = remoteActionBlockReason; return }
        guard let bot = selectedBotID else { return }
        // One bot, one conversation: a reset is the daemon's own route — archive this conversation,
        // start an empty one, keep every row.
        await startHostConversation(bot, announced: "Reset — the conversation starts empty")
    }

    // MARK: The conversation's own verbs, served by the host

    /// The current conversation's record as the host last answered it — its title, whether a
    /// compaction has stored a summary, when it started. `nil` until a host route has said.
    @Published public private(set) var conversationRecord: HostConversation?

    /// Which bot `conversationRecord` describes, so a record from the bot just left cannot name the
    /// one on screen.
    private var conversationRecordBot: BotID?

    /// What the conversation on screen is called.
    ///
    /// Two sources, in the order that keeps them honest: the answer to the last write on this bot
    /// (a `PATCH` or a reset, which names the conversation it changed), then the roster row —
    /// `GET /v1/bots` carries the same `title`/`session_id`/`hidden` triple, so a name set on
    /// another device arrives with the next sweep. There is no `GET …/conversation` route; the
    /// roster row *is* the read.
    public var hostConversationTitle: String? {
        if let record = conversationRecord, conversationRecordBot == selectedBotID {
            return record.displayTitle
        }
        guard let bot = selectedBotID else { return nil }
        return harnessRoster.first { $0.id == bot }?.conversationTitle
    }

    private func noteConversation(_ record: HostConversation, for bot: BotID) {
        conversationRecord = record
        conversationRecordBot = bot
    }

    /// The conversations a reset or an archive put away, newest first — read from
    /// `GET /v1/bots/{bot}/conversation/archived`, so it is the host's own list rather than this
    /// device's memory of what it rolled.
    @Published public private(set) var archivedConversations: [HostArchivedConversation] = []

    /// Why the archive could not be read, when the host said. The list draws it instead of an
    /// empty shelf, because "nothing was ever archived" and "I could not ask" are different.
    @Published public private(set) var archivedProblem: String?

    /// The words of a message sent into a turn that is still running, held by the **fallback** bar
    /// for a driver that cannot take a correction.
    ///
    /// The default is not this: a send into a running turn goes straight in as a correction on a
    /// driver whose table says it steers (`GET /v1/providers` → `session_steer`), with no choice
    /// drawn. This offer exists only for the driver that cannot, and for a `501 steer_unsupported`
    /// that contradicts the table — the composer then offers **Cancel and send**, which cancels the
    /// running turn and sends the words as an ordinary message, and **Send after**, which keeps them
    /// in the composer untouched.
    public struct SteerOffer: Identifiable, Equatable, Sendable {
        public let id: UUID
        public let turnID: String
        public let text: String

        public init(turnID: String, text: String) {
            self.id = UUID()
            self.turnID = turnID
            self.text = text
        }
    }

    @Published public var steerOffer: SteerOffer?

    /// The drivers on this host that queue a second prompt mid-turn — `steer` on
    /// `GET /v1/providers`, which is the host's own driver table.
    ///
    /// Empty until that list has been read, and empty when it cannot be read. Both read the same
    /// way on purpose: the composer then offers **Cancel and send**, which works on every driver,
    /// rather than a correction the host may refuse.
    @Published public private(set) var steerableDrivers: Set<String> = []

    /// Read (or re-read) which drivers can steer. One host-scoped call, no bot id in the path — the
    /// capability is the harness's, exactly like the login beside it.
    public func refreshSteerCapability() async {
        guard let events = botEvents else {
            steerableDrivers = []
            return
        }
        if let drivers = try? await events.providerCredentials() {
            steerableDrivers = Set(drivers.filter { $0.canSteer }.map { $0.driver })
        }
    }

    /// Whether the driver serving `bot` takes a correction mid-turn.
    public func canSteer(_ bot: BotID?) -> Bool {
        guard let bot, let row = harnessRoster.first(where: { $0.id == bot }) else { return false }
        return steerableDrivers.contains(row.harness)
    }

    /// Whether `bot`'s instructions are the daemon's (`GET|PUT /v1/bots/{bot}/instructions`)
    /// rather than a profile file the engine reads (`skills.manage`).
    public func usesHostInstructions(_ bot: BotID? = nil) -> Bool { _ = bot; return true }

    /// Start a fresh conversation on the host — the one body `/new`, `/reset` and a confirmation
    /// dialog all share.
    ///
    /// The pane is emptied by **re-reading** it, not by clearing a local array: the host's
    /// transcript route pages only the current conversation, so the ordinary open is what lands on
    /// the fresh one. That is the same refresh path a turn ending uses (`openHarnessConversation`
    /// reads `GET /v1/bots/{bot}/messages`), and nothing here polls for it.
    private func startHostConversation(_ bot: BotID, announced: String) async {
        guard let events = botEvents else {
            let why = HostRouteRefusal(.sessionCreate).message
            lastSendError = why
            announceNote(why)
            return
        }
        let ownerEpoch = botEpoch
        let ownerCache = cacheGeneration
        guard selectedBotID == bot else { return }
        do {
            let answer = try await events.resetConversation(bot: bot)
            // Late response from a bot/host that is no longer the one on screen is discarded: no
            // conversation mutation, no reopen, no note.
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, selectedBotID == bot else {
                ClientLog.note("discarded a stale conversation reset response for \(bot)", level: .info, category: "conversation")
                return
            }
            noteConversation(answer.conversation, for: bot)
            // The device's copy goes first: a row left in `transcript` would be kept by the next
            // read as "not on the host's page yet", which is how a reset would appear to do
            // nothing at all.
            resetEndlessSession(for: bot)
            _ = await openHarnessConversation(bot)
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, selectedBotID == bot else { return }
            // The sidebar preview and the unread badge follow the same rule the host applies: the
            // conversation it had is not the one it is having, so the bot has no last line.
            await loadBotPreviews(force: true)
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, selectedBotID == bot else { return }
            await loadArchivedConversations()
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, selectedBotID == bot else { return }
            if let kept = answer.archived, kept.messages > 0 {
                announceNote("\(announced) · \(kept.messages) messages archived")
            } else {
                announceNote(announced)
            }
            ClientLog.note("conversation reset for \(bot) → \(answer.conversation.sessionID)",
                           level: .info, category: "conversation")
        } catch {
            let why = Self.retireReason(error)
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, selectedBotID == bot else { return }
            lastSendError = why
            announceNote(why)
            ClientLog.note("conversation reset for \(bot) failed: \(why)",
                           level: .error, category: "conversation")
        }
    }

    /// Put the current conversation away (`POST …/conversation/archive`) and start empty.
    ///
    /// The host refuses an empty conversation with `409 empty_conversation` — a sentence, not a
    /// silent no-op: archiving nothing would fill the archive with conversations nobody had.
    public func archiveConversation() async {
        guard canPerformRemoteActions else { lastSendError = remoteActionBlockReason; return }
        guard let bot = selectedBotID, let events = botEvents else { return }
        do {
            let answer = try await events.archiveConversation(bot: bot)
            noteConversation(answer.conversation, for: bot)
            resetEndlessSession(for: bot)
            _ = await openHarnessConversation(bot)
            await loadBotPreviews(force: true)
            await loadArchivedConversations()
            if let kept = answer.archived {
                announceNote("Archived · \(kept.messages) messages kept")
            } else {
                announceNote("Conversation archived")
            }
        } catch {
            let why = Self.retireReason(error)
            lastSendError = why
            announceNote(why)
        }
    }

    /// Rename the conversation (`PATCH …/conversation`).
    ///
    /// A rename is not a message: the host writes the title beside the conversation, so the bot
    /// never reads its own name in its transcript. `nil` clears the name.
    /// Rename the open conversation. When `expecting`/`session` are supplied, the call is scoped
    /// to the bot and session the rename sheet was opened for: a switch during the request cancels
    /// the result instead of retargeting or painting the old answer onto the new chat.
    @discardableResult
    public func renameConversation(_ title: String?,
                                   expecting expectedBot: String? = nil,
                                   session expectedSession: SessionID? = nil) async -> Bool {
        guard canPerformRemoteActions else { lastSendError = remoteActionBlockReason; return false }
        guard let bot = selectedBotID, let events = botEvents else { return false }
        if let expectedBot, expectedBot != bot { return false }
        if let expectedSession, expectedSession != selectedSessionID { return false }
        let epoch = navigationEpoch
        let ownerEpoch = botEpoch
        let ownerCache = cacheGeneration
        do {
            let record = try await events.setConversationTitle(bot: bot, title: title)
            guard epoch == navigationEpoch, ownerEpoch == botEpoch, ownerCache == cacheGeneration,
                  bot == selectedBotID else { return false }
            noteConversation(record, for: bot)
            await loadBotPreviews(force: true)
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, bot == selectedBotID else { return false }
            if let name = record.displayTitle {
                announceNote("Renamed to “\(name)”")
            } else {
                announceNote("Name cleared")
            }
            return true
        } catch {
            let why = Self.retireReason(error)
            guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, bot == selectedBotID else { return false }
            lastSendError = why
            announceNote(why)
            return false
        }
    }

    /// Hide or show the conversation in the roster (`PATCH …/conversation` with `hidden`).
    public func setConversationHidden(_ hidden: Bool) async {
        guard canPerformRemoteActions else { lastSendError = remoteActionBlockReason; return }
        guard let bot = selectedBotID, let events = botEvents else { return }
        do {
            let record = try await events.setHidden(bot: bot, hidden: hidden)
            noteConversation(record, for: bot)
            await loadBotPreviews(force: true)
        } catch {
            let why = Self.retireReason(error)
            lastSendError = why
            announceNote(why)
        }
    }

    /// Read the archive (`GET …/conversation/archived`).
    public func loadArchivedConversations() async {
        guard let bot = selectedBotID, let events = botEvents else {
            archivedConversations = []
            archivedProblem = nil
            return
        }
        do {
            archivedConversations = try await events.listArchived(bot: bot)
            archivedProblem = nil
        } catch {
            archivedConversations = []
            archivedProblem = Self.retireReason(error)
        }
    }

    /// Compact the conversation on the host (`POST …/conversation/compress`).
    ///
    /// Every row stays: the transcript is unchanged, which is why the refresh below is a reconcile
    /// rather than a reload. What changed is the *context* — the summary plus the newest unfolded
    /// rows — so the context gauge is cleared: the stored number described the conversation this
    /// call just replaced as the next turn's input.
    private func compressHostConversation(_ bot: BotID) async {
        guard let events = botEvents else { return }
        isCompressing = true
        defer { finishCompaction() }
        do {
            let report = try await events.compressConversation(bot: bot)
            _ = await refreshHarnessTranscript(bot)
            clearContextUsage()
            forgetContextUsage(for: bot)
            compactionNotice = report.folded > 0
                ? "conversation compacted — \(report.folded) folded, \(report.kept) kept"
                : "conversation compacted"
        } catch {
            let why = Self.retireReason(error)
            lastSendError = "could not compact: \(why)"
            compactionNotice = "could not compact — \(why)"
            ClientLog.note("conversation/compress failed: \(why)", level: .error, category: "compaction")
        }
    }

    /// The running turn a second send could correct, if this host bot has one.
    ///
    /// Read from the client's own record of `message.start` rather than from a model flag: that id
    /// is the only thing the steer route accepts, and a remembered one from the previous turn is
    /// the `409 turn_mismatch` this avoids.
    private func liveHostTurn(for bot: BotID) async -> String? {
        guard let events = botEvents else { return nil }
        return await events.turnID(for: bot)
    }

    /// Offer a typed message as a correction to the running turn, or — when this bot's driver
    /// cannot take one — as **Cancel and send**.
    ///
    /// Called by `send()` when a turn is in flight. The words are held here and the composer is
    /// cleared; declining puts them back, so nothing is lost either way.
    public func offerSteer(_ text: String, turnID: String) {
        steerOffer = SteerOffer(turnID: turnID, text: text)
        draft = ""
    }

    /// Put a message into the turn that is running — the composer's **default** for a second send.
    ///
    /// No choice is offered first: a driver whose table says it queues a second prompt gets the words
    /// straight away, and the host's own answer is what the owner sees.
    ///
    /// * `202` → the turn queued a second prompt and wrote the correction as the owner's own row at
    ///   the point it was sent, so a re-read of the conversation shows it in place.
    /// * `501 steer_unsupported` → the host's sentence names the driver and says the correction was
    ///   **not** dropped into the conversation. The table can be wrong about a CLI, so the same
    ///   words become the fallback offer — cancel the turn and send, or send after — rather than a
    ///   paragraph about ACP.
    /// * Any other refusal → the host's sentence above the composer and the words back in it,
    ///   because the only thing the owner can do next is send them again.
    public func steer(_ text: String, turnID: String) async {
        let card = sendingCardAction
        guard let bot = selectedBotID, let events = botEvents else {
            if !card { draft = draft.isEmpty ? text : text + "\n\n" + draft }
            announceNote(HostRouteRefusal(.sessionSteer).message)
            return
        }
        let originScope = storageScope
        let originEpoch = navigationEpoch
        func recoverCorrection() {
            if !card, storageScope == originScope {
                // A follow-up may already be in progress. Recover the refused words first.
                if selectedBotID == bot {
                    draft = draft.isEmpty ? text : text + "\n\n" + draft
                } else {
                    let parked = storedDraft(for: bot)
                    storeDraft(parked.isEmpty ? text : text + "\n\n" + parked,
                               for: bot)
                }
            }
        }
        do {
            let ack: HostSteerAck
            if card {
                ack = try await events.steerCard(bot: bot, turnID: turnID, text: text)
            } else {
                ack = try await events.steer(bot: bot, turnID: turnID, text: text)
            }
            // The host wrote the row before it answered, so the read is what puts it in the
            // transcript — at the point it was sent, above the rest of the answer. A card action's
            // row is `kind = "card"` and the transcript leaves it out, so nothing is echoed here.
            guard storageScope == originScope, navigationOwns(originEpoch, bot: bot) else { return }
            let read = await refreshHarnessTranscript(bot)
            guard storageScope == originScope, navigationOwns(originEpoch, bot: bot) else { return }
            if !read && !card {
                // The conversation could not be re-read (a dropped stream, a host that stopped
                // answering): echo the words locally rather than pretend the correction vanished.
                transcript.append(TranscriptEntry(id: "steer-\(ack.turnID)-\(UUID().uuidString)",
                                                  role: .user, text: ack.text, at: ack.at ?? Date()))
            }
            if !card {
                if ack.queued {
                    let place = ack.position.map { " (number \($0) in its queue)" } ?? ""
                    announceNote("Queued\(place) — it runs the moment this turn ends")
                } else {
                    announceNote("Correction sent into the turn that is running")
                }
            }
            lastSendError = nil
        } catch {
            guard storageScope == originScope, navigationOwns(originEpoch, bot: bot) else {
                recoverCorrection()
                return
            }
            if Self.isSteerUnsupported(error) {
                if card {
                    lastSendError = "This bot cannot take a card choice mid-turn — tap the card again when it is done."
                    return
                }
                steerOffer = SteerOffer(turnID: turnID, text: text)
                lastSendError = nil
                announceNote("This bot's driver cannot take a mid-turn correction — cancel the turn "
                             + "and send instead?")
                ClientLog.note("steer answered 501; offering cancel-and-send",
                               level: .info, category: "send")
                return
            }
            let why = Self.retireReason(error)
            lastSendError = why
            if !card { announceNote(why) }
            recoverCorrection()
            ClientLog.note("steer refused: \(why)", level: .warning, category: "send")
        }
    }

    /// `409 turn_running` — the bot is answering, so these words belong to that turn and not to a
    /// new one. Caught by the route's typed refusal and by a raw status, because the two reaches of
    /// the client raise it in different shapes.
    static func isTurnAlreadyRunning(_ error: Error) -> Bool {
        guard let refusal = error as? BotEventsError else { return false }
        switch refusal {
        case .turnRunning:
            return true
        case .rejected(let status, _), .hostRefused(let status, _):
            return status == 409
        default:
            return false
        }
    }

    /// `501 steer_unsupported`, in either shape the client can raise it: the host's own sentence.
    static func isSteerUnsupported(_ error: Error) -> Bool {
        guard let refusal = error as? BotEventsError else { return false }
        switch refusal {
        case .hostRefused(let status, _), .rejected(let status, _):
            return status == 501
        default:
            return false
        }
    }

    /// "Cancel and send" — stop the running turn, then send the words as an ordinary message.
    ///
    /// The one offer that works on every driver: the cancel is
    /// `POST /v1/bots/{bot}/messages/{turn}/cancel` (the same call the Stop button makes), and the
    /// send that follows is the ordinary one. The turn's own `turn.idle` clears `isStreaming`; this
    /// waits for it (bounded, two seconds) instead of racing the send into a `409 turn_running`.
    public func confirmCancelAndSend() async {
        guard let offer = steerOffer else { return }
        steerOffer = nil
        let epoch = navigationEpoch
        let originScope = storageScope
        guard let bot = selectedBotID, let events = botEvents else {
            draft = draft.isEmpty ? offer.text : offer.text + "\n\n" + draft
            return
        }
        do {
            _ = try await events.cancel(bot: bot, turnID: offer.turnID)
        } catch {
            // A turn that already ended is not a failure: the send below is still the right thing.
            ClientLog.note("cancel before send: \(error.localizedDescription)",
                           level: .info, category: "send")
        }
        var waited = 0
        while isStreaming && waited < 40 {
            try? await Task.sleep(nanoseconds: 50_000_000)
            waited += 1
        }
        guard navigationOwns(epoch, bot: bot), storageScope == originScope else {
            if storageScope == originScope {
                let parked = selectedBotID == bot ? draft : storedDraft(for: bot)
                let recovered = parked.isEmpty ? offer.text : offer.text + "\n\n" + parked
                if selectedBotID == bot { draft = recovered }
                else { storeDraft(recovered, for: bot) }
            }
            return
        }
        // The composer stays editable while cancellation settles.
        guard draft.isEmpty, pendingAttachments.isEmpty, replyTarget == nil else {
            draft = draft.isEmpty ? offer.text : offer.text + "\n\n" + draft
            lastSendError = "Your draft changed. Nothing was sent. Review it and send again."
            return
        }
        guard !isStreaming else {
            // The cancel was accepted but the turn has not left the screen yet. Sending now would be
            // the `409 turn_running` this path exists to avoid, so the words go back in the field
            // and the next Send is an ordinary one.
            draft = offer.text
            lastSendError = "The turn is still stopping — send again in a moment."
            return
        }
        draft = offer.text
        await send()
    }

    /// "Send after this turn" — decline the correction and keep the words.
    public func declineSteer() {
        guard let offer = steerOffer else { return }
        steerOffer = nil
        draft = draft.isEmpty ? offer.text : offer.text + "\n\n" + draft
    }

    // MARK: A bot's instructions, served by the host

    /// `GET /v1/bots/{bot}/instructions` — the persona and the documents behind it.
    ///
    /// Only for a bot this host serves; an engine-held bot's instructions are its profile, and
    /// `skills.manage` is that bot's route. The guard is the table's answer, so a caller cannot
    /// reach the wrong store by forgetting which kind of bot it is holding.
    public func instructions(for bot: BotID) async throws -> HostInstructions {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.getInstructions(bot: bot)
    }

    /// `GET /v1/bots/{bot}/skills` — the skills this bot's harness actually loads.
    ///
    /// The other half of the same panel. `instructions(for:)` answers what the bot *reads*; this
    /// answers what it can *do*. Each row carries whether it is on, because a skill can now be
    /// switched off without being deleted (the host renames its marker file), and a list that could
    /// not say which ones were off would be a list a sheet has to guess at.
    public func skills(for bot: BotID) async throws -> [HostSkill] {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.getSkills(bot: bot)
    }

    /// `PATCH /v1/bots/{bot}/skills/{name}` — switch one skill off, or back on.
    ///
    /// Answers the row the host read back from disk. A refusal is the host's own sentence (an unknown
    /// name, a skill that disappeared), which is what the sheet shows instead of a red banner of its
    /// own making.
    @discardableResult
    public func setSkill(_ name: String, enabled: Bool, for bot: BotID) async throws -> HostSkill {
        try requireRemoteAction()
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.setSkillEnabled(bot: bot, name: name, enabled: enabled)
    }

    /// `POST /v1/bots/{bot}/skills` — write a new skill into this bot's own folder.
    ///
    /// The route decides whether the name is one it will take (lowercase letters, digits and single
    /// hyphens; not already used) and says why in a sentence, so the form does not also enforce a
    /// rule of its own that could disagree with the host's.
    @discardableResult
    public func addSkill(name: String, description: String, body: String,
                         for bot: BotID) async throws -> HostSkill {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.createSkill(bot: bot, name: name,
                                            description: description, body: body)
    }

    /// `GET /v1/bots/{bot}/mcp-servers` — the MCP servers this bot's next session is given.
    ///
    /// A host-served bot's servers are the host's own record (`duned/src/bot_mcp.rs`), which is also
    /// what the turn hands the agent on `session/new` — so this list and the bot's tools are the same
    /// thing, not two copies of a setting.
    public func mcpServers(for bot: BotID) async throws -> [HostMCPServer] {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.getMCPServers(bot: bot)
    }

    /// `PATCH /v1/bots/{bot}/mcp-servers/{name}` — take one server out of this bot's sessions.
    ///
    /// Reaches the bot's next session, not a running turn: ACP gives a session its servers once, and
    /// the sheet says so rather than implying a switch can reach back into one.
    @discardableResult
    public func setMCPServer(_ name: String, enabled: Bool,
                             for bot: BotID) async throws -> HostMCPServer {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.setMCPServerEnabled(bot: bot, name: name, enabled: enabled)
    }

    /// `POST /v1/bots/{bot}/mcp-servers` — add a server to what this bot's next session is given.
    ///
    /// One function for both apps: the draft is `MCPServerDraft` (DuneKit), whose `payload` is the
    /// body, so the Mac's form and the phone's form cannot send two different entries and neither
    /// builds a URL. A refusal — a duplicate name, a name the host will not take, a shape that is not
    /// one transport — is the route's own sentence, which the form prints under its fields.
    ///
    /// `env`/`header` values are write-only: the answer is the row the list draws, and it carries the
    /// key names only, so there is nothing here to redraw a value from after the save.
    @discardableResult
    public func addMCPServer(_ draft: MCPServerDraft, for bot: BotID) async throws -> HostMCPServer {
        try requireRemoteAction()
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.createMCPServer(bot: bot, draft: draft)
    }

    /// `DELETE /v1/bots/{bot}/mcp-servers/{name}` — remove one server from this bot's record.
    ///
    /// Not the switch: `setMCPServer` is "off", this is "gone". A name the host does not hold is a
    /// `404` with the route's sentence rather than a silent success, because a delete that removed
    /// nothing must not be reported as one.
    public func deleteMCPServer(_ name: String, for bot: BotID) async throws {
        try requireRemoteAction()
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        try await events.deleteMCPServer(bot: bot, name: name)
    }

    /// `PUT /v1/bots/{bot}/instructions[/{name}]` — replace the persona (`name: nil`) or a document.
    ///
    /// The persona is `binding.json`'s own field, so this is what the bot reads on its next turn;
    /// a named document is one 0600 file under the bot's harness home, injected after the summary
    /// and before the recent rows.
    @discardableResult
    public func saveInstruction(_ text: String, name: String?, for bot: BotID) async throws
        -> HostInstructionDocument {
        try requireRemoteAction()
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.putInstructions(bot: bot, name: name, text: text)
    }

    // MARK: The ceiling on one Bot Chat

    /// The conversations a roll moved aside for this bot, newest first.
    ///
    /// Read straight from this device's document (`dunebot.previousChats.<bot>`): the host's
    /// `session.list` **hides** an archived row, so there is no listing to read them from, and the
    /// document is written by the roll alone. Synchronous on purpose — a menu draws it, and the bot
    /// panel must not wait a round trip to say what came before this chat.
    public func previousConversations(for botID: String) -> [BotChatArchive.Previous] {
        BotChatArchive.decode(Self.defaults.data(forKey: Self.previousKey(botID)))
    }

    private static func previousKey(_ botID: String) -> String {
        Keys.previousChatsPrefix + botID
    }

    /// Add one rolled conversation to the bot's document. Append-and-sort, never a rewrite of the
    /// ones already there: the list has no ceiling and no delete.
    private func recordPrevious(_ row: BotChatArchive.Previous, for botID: String) {
        let rows = BotChatArchive.upserting(row, into: previousConversations(for: botID))
        Self.defaults.set(BotChatArchive.encode(rows), forKey: Self.previousKey(botID))
    }

    // MARK: The roll's journal

    /// The roll's two-phase commit, on this device.
    ///
    /// The host's commit is its own (`createCanonicalSession` moves the name atomically), but this
    /// device's half — "the old id is now in Previous conversations" — is a second write, and a
    /// crash between the two would leave the owner with a 6,806-message chat that is archived (so
    /// no listing shows it) and unlisted here. The journal is written **before** the archive and
    /// cleared only once the entry is stored, so an open after such a crash finishes the
    /// bookkeeping instead of losing the conversation.
    private static func journalKey(_ botID: String) -> String {
        Keys.rollJournalPrefix + botID
    }

    private func beginRollJournal(_ row: BotChatArchive.Previous, for botID: String) {
        Self.defaults.set(BotChatArchive.encode([row]), forKey: Self.journalKey(botID))
    }

    private func clearRollJournal(for botID: String) {
        Self.defaults.removeObject(forKey: Self.journalKey(botID))
    }

    /// Finish a roll this device committed to but never recorded.
    ///
    /// Only ever acts on the host's own answer: with a canonical row in hand, a journaled id that is
    /// **not** that row means the roll went through and the entry was never stored. An equal id
    /// means nothing moved (the create was refused, or the roll never started), and a host that
    /// could not be asked does not get to settle anything.
    private func settleRollJournal(for botID: String, canonical: SessionID) {
        guard let pending = BotChatArchive.decode(Self.defaults.data(forKey: Self.journalKey(botID))).first
        else { return }
        guard pending.id != canonical else {
            clearRollJournal(for: botID)
            return
        }
        recordPrevious(pending, for: botID)
        clearRollJournal(for: botID)
        ClientLog.note("recorded \(pending.id) in \(botID)'s Previous conversations: a roll was "
                       + "interrupted after the host had already moved the name",
                       level: .warning, category: "session")
    }

    /// Open an archived conversation by hand.
    ///
    /// Deliberately **not** `endlessSession`: this is a visit, not a change of ownership. The bot's
    /// Bot Chat stays the chat that opens when its row is tapped, which is the whole point of the
    /// roll; this only resumes the old id so its transcript can be read, and — stated plainly —
    /// **a message sent here goes into this old conversation**, because the host appends to
    /// whatever session the composer is pointed at. The row's own label says so rather than
    /// pretending the pane is read-only.
    ///
    /// - Parameter pinsForThisVisit: the phone navigates to a conversation *screen*, which resolves
    ///   the bot again on appear (`openNow` → `endlessSession`) and would replace this id with the
    ///   live Bot Chat. Recording the id as this bot's pick survives exactly that open — the pick
    ///   is consumed by it — so the *next* tap on the bot lands on the live chat again. The Mac
    ///   opens in place and passes `false`, so no pick is left behind at all.
    public func openPreviousConversation(_ row: BotChatArchive.Previous, for botID: String,
                                        pinsForThisVisit: Bool = true) async {
        if pinsForThisVisit {
            await openSession(row.id, for: botID)
        } else {
            if botID != selectedBotID {
                captureConversation(for: selectedBotID)
                resetForBotSwitch()
                // [B2 navigation] the owner picked this bot's old conversation from its menu: the
                // bot moves because the transcript he asked for belongs to it.
                selectedBotID = botID
                let epoch = navigationEpoch
                await loadModelLabel()
                guard navigationIsCurrent(epoch, bot: botID) else { return }
            }
            if selectedSessionID != row.id { await select(row.id) }
        }
        // The host's own total for the archived conversation, if the resume answered: the row's
        // number follows the transcript rather than the day it was archived. Its id and its place
        // in the list do not move.
        if selectedBotID == botID, selectedSessionID == row.id, historyTotal > 0, historyTotal != row.count {
            let rows = BotChatArchive.refreshing(previousConversations(for: botID), id: row.id,
                                                 count: historyTotal, lastActive: nil)
            Self.defaults.set(BotChatArchive.encode(rows), forKey: Self.previousKey(botID))
        }
    }

    /// Whether a turn is writing into `botID`'s conversation right now.
    ///
    /// Three facts, because any one of them alone misses a case: this device's own stream
    /// (`isStreaming` for the bot on screen), a send still in flight (`sending`), an approval the
    /// host is holding open (`pendingRequests`), and the tracker's face — which is the only one that
    /// sees a turn started by cron, by the other device or by another bot.
    func turnInFlight(for botID: String) -> Bool {
        if sending { return true }
        if isStreaming, selectedBotID == botID { return true }
        if !pendingRequests.isEmpty, selectedBotID == botID { return true }
        return BotChatArchive.turnIsInFlight(activity(forBot: botID))
    }

    /// The bot's conversation reached the owner's ceiling: roll it the way Reset does.
    ///
    /// The daemon keeps every original row in its archive, so a reset is both the fresh chat and
    /// the record of what came before. Deferred off the turn's completion so the reply on screen is
    /// finished with first.
    func rollBotChatAfterTurn(for botID: String) async {
        guard let limit = botChatLimit else { return }
        guard botID == selectedBotID, !turnInFlight(for: botID) else { return }
        let evidence = max(historyTotal, transcript.count)
        guard evidence >= limit else { return }
        await resetConversation()
        await loadBotPreviews(force: true)
    }

    /// Diagnostics for conversation identity — deliberately not `lastSendError`, because a read
    /// that failed must not put an error in front of a conversation that opened fine.
    private static func noteSessionSync(_ message: String) {
        #if canImport(os)
        sessionSyncLog.notice("\(message, privacy: .public)")
        #else
        print("endless-session: \(message)")
        #endif
    }

    #if canImport(os)
    private static let sessionSyncLog = Logger(subsystem: "dunebot.apps", category: "endless-session")
    /// The composer's pill, in the system log: the bot, what the binding said, and which attempt
    /// answered. A pill showing the fallback word with no trace of why is what cost several builds.
    private static let pillLog = Logger(subsystem: "dunebot.apps", category: "model-pill")
    #endif

    // MARK: Compaction

    /// Compact the open conversation now (the header's affordance and the automatic trigger).
    ///
    /// `session.compress` rewrites the stored transcript and answers with no messages, so the only
    /// way to show the result is a fresh resume — hence the re-select, which also reconnects the
    /// transcript to whatever the host decided to keep.
    public func compressNow() async {
        guard !isCompressing, let bot = selectedBotID else { return }
        // The daemon serves compaction itself (`POST …/conversation/compress`): the driver
        // summarises the unfolded transcript, the summary becomes the conversation's base context
        // and every original row stays.
        await compressHostConversation(bot)
    }

    /// Clear the compaction state — both the spinner and the wait for a lost answer.
    private func finishCompaction() {
        compactionWatchdog?.cancel()
        compactionWatchdog = nil
        compactionWait = nil
        compactionAnswerLost = false
        isCompressing = false
    }

    /// Settle a compaction that outlived its socket, from the transcript the host just handed back.
    ///
    /// Compacting rewrites the conversation, so *any* change in what the host holds is the outcome —
    /// and no change after `compactionPatience` is an honest "I no longer know", not silence.
    private func settleCompactionWait() {
        guard compactionAnswerLost,
              let wait = compactionWait, wait.session == selectedSessionID else { return }
        if transcript.count != wait.entriesBefore || historyTotal != wait.totalBefore {
            compactionNotice = "conversation compacted"
            finishCompaction()
        } else if Date().timeIntervalSince(wait.startedAt) > Self.compactionPatience {
            compactionNotice = "compacting did not report back — open the chat again to see where it stands"
            finishCompaction()
        }
    }

    // MARK: Context usage that survives a launch

    /// Where a bot's last reported `usage` is kept: `UserDefaults`, per host, beside the other
    /// per-bot facts this app already stores there (`botActivity`, the unread stamps, the endless
    /// session id). Synchronous on purpose — the open path reads it before its first `await`, which
    /// an actor (the disk cache) cannot answer.
    private var contextUsageKey: String { "dunebot.contextUsage.\(storageScope)" }

    private func loadContextUsage() {
        guard let data = Self.defaults.data(forKey: contextUsageKey),
              let decoded = try? JSONDecoder().decode([String: ContextUsageRecord].self, from: data)
        else { return }
        contextUsageRecords = decoded
    }

    private func saveContextUsage() {
        guard let data = try? JSONEncoder().encode(contextUsageRecords) else { return }
        Self.defaults.set(data, forKey: contextUsageKey)
    }

    /// Put the last number this device heard for `botID` back on screen.
    ///
    /// Called from `restoreConversation` (which both open paths run synchronously, before their
    /// first host call), from `select` and from `adoptStoredConversation`, so the row reads
    /// `394k/1M Tokens` on a cold launch instead of waiting for a turn. A bot that has never
    /// reported usage has no record and nothing is drawn — the model alone, exactly as before.
    /// `session` is the conversation the pane is about, when it is known: a record measured on a
    /// different one is not painted. Nothing here computes a number; there is nothing to compute it
    /// from, and the row would rather draw nothing than a guess.
    @discardableResult
    private func restoreContextUsage(for botID: String?, session: SessionID?) -> Bool {
        guard let botID, let record = contextUsageRecords[botID] else { return false }
        // The conversation the pane is about, when it is known: the snapshot's own id as it is about
        // to be painted, else whatever the pane already holds. A record measured elsewhere is not
        // painted over the wrong chat — and it is not deleted here either: it belongs to the bot's
        // own conversation, and a glance at another session of the same bot must not destroy it.
        // The delete happens where a change is *learned* (`selectedSessionID`'s observer).
        if let known = session ?? selectedSessionID, known != record.session {
            ClientLog.note("kept \(record.used) tokens of context for \(botID) in the store: "
                           + "they were measured on \(record.session), \(known) is on screen",
                           level: .info, category: "usage")
            return false
        }
        contextUsed = record.used
        contextMax = record.max > 0 ? record.max : nil
        // Claimed by the session it was measured on: if the host resolves a different conversation
        // for this bot, the `selectedSessionID` observer drops it before it can describe that chat.
        contextUsageSession = record.session
        ClientLog.note("restored \(record.used) tokens of context for \(botID) (session \(record.session))",
                       level: .info, category: "usage")
        return true
    }

    /// Record a `usage` the host just reported, under the bot that was on screen.
    ///
    /// This is the only writer: the numbers come from the host's `message.complete` and from
    /// nothing else — never from a transcript's length, which measures how much was said rather
    /// than how much of the window it filled.
    private func claimContextUsage(used: Int, max: Int, session: SessionID, botID: String?) {
        contextUsed = used
        // A host that omits `context_max` must not turn the gauge into "100%".
        if max > 0 { contextMax = max }
        contextUsageSession = session
        guard let botID else { return }
        // What the row says now, so the restored row cannot disagree with the live one.
        contextUsageRecords[botID] = ContextUsageRecord(session: session,
                                                        used: used,
                                                        max: contextMax ?? 0)
        saveContextUsage()
    }

    /// Clear the pair on screen without touching what is stored for another conversation.
    private func clearContextUsage() {
        contextUsed = nil
        contextMax = nil
        contextUsageSession = nil
    }

    /// Drop a stored number that no longer describes the conversation now on screen.
    private func forgetContextUsage(for botID: String?, keeping session: SessionID) {
        guard let botID, let record = contextUsageRecords[botID], record.session != session else { return }
        contextUsageRecords.removeValue(forKey: botID)
        saveContextUsage()
        ClientLog.note("dropped the stored context usage for \(botID): it was measured on "
                       + "\(record.session), and \(session) is on screen", level: .info, category: "usage")
    }

    /// Forget a bot's number outright — the conversation it described is gone (a reset), or a
    /// compaction rewrote it so the size it measured is no longer the size of this chat.
    private func forgetContextUsage(for botID: String?) {
        guard let botID, contextUsageRecords.removeValue(forKey: botID) != nil else { return }
        saveContextUsage()
    }

    private static func endlessKey(_ botID: String) -> String {
        Keys.endlessSessionPrefix + botID
    }

    private static func resetKey(_ botID: String) -> String {
        Keys.endlessResetPrefix + botID
    }

    /// Read the host's current model for the header chip and the composer's pill.
    ///
    /// Four answers, in the order the host can be believed — and the chain is the whole point,
    /// because a host bot's roster row carries no model, the harness roster can be empty on this
    /// path, and a catalogue can be silent about a pin. Those three silences together are what
    /// printed the fallback word `Model` over a bot that had a model selected:
    ///
    /// 1. **the bot's own binding on the host** — `GET /v1/bots/{bot}` (`client.botBinding`),
    ///    served by `read_route` in `duned/src/bot_admin.rs`, and the route the Model sheet's save
    ///    is a `PATCH` of. This is the model the owner chose, and the answer that cannot be
    ///    unknown for a bot that has a model;
    /// 2. **the roster's own `model`**, the mirror `configureModel` keeps so the list and the pill
    ///    move together;
    /// 3. **the catalogue's `settled`**, what the driver runs for a bot with no pin of its own
    ///    (`GET /v1/models?bot=` answers `current: null` beside a `default` and a note);
    /// 4. **the driver's name** (`opencode`), the last thing still true when nothing is named.
    ///
    /// Reading only `current` is what left the pill empty on a fresh host: `current` is the *pin*,
    /// and a pin nobody made is null. Only a bot that names nothing at all — no binding, no roster
    /// row, no catalogue, no harness row — leaves the pill unnamed, and the pill is a door even
    /// then (`ComposerModelPill.unnamedPill`).
    ///
    /// The answer belongs to the bot that was selected when the read started. Every read bumps
    /// ``modelLabelEpoch``, and only the newest read — still on the still-selected bot — publishes:
    /// switching bots fires a read each and the two answers arrive in whatever order the host
    /// chooses, so without this a slow first read printed bot A's model on bot B's pill.
    private func loadModelLabel() async {
        // A selection schedules a read and its navigation door may explicitly await it.
        // Join that in-flight read rather than issuing the same binding request twice.
        if let task = modelLabelTask { await task.value; return }
        modelLabelEpoch &+= 1
        let epoch = modelLabelEpoch
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            await self.readModelLabel(epoch: epoch)
        }
        modelLabelTask = task
        await task.value
        if epoch == modelLabelEpoch { modelLabelTask = nil }
    }

    private func readModelLabel(epoch: Int) async {
        guard epoch == modelLabelEpoch, !Task.isCancelled else { return }
        // Both the bot and its roster fallback are captured before the first host await.
        let botID = selectedBotID
        let pinnedModel = selectedBot?.model
        var answer: (label: String?, provider: String?)
        // **The binding is asked first, before any route table has an opinion.** It is the only
        // source that is a *stored fact about this bot* rather than an answer about a driver: the
        // apps' own Model sheet writes it, and a host that holds it can never make the pill guess.
        // The route table used to decide this, and when it said "engine" for `botEdit` the binding
        // was never read at all — every bot fell through to a catalogue that answers `current: null`
        // and the pill printed its fallback word. Asking the binding first costs one request that a
        // bot without a binding answers with an error, which is the same answer the old chain had.
        var boundModel: String?
        // Why the binding did not answer, when it did not: the pill's tooltip carries it, because a
        // pill that says `Model` with no reason is the thing that cost three builds to chase.
        var bindingNote: String?
        if let botID {
            do {
                let binding = try await client.botBinding(bot: botID)
                let name = (binding.model ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                if !name.isEmpty { boundModel = name } else { bindingNote = "binding has no model" }
            } catch {
                bindingNote = "binding unreadable: \(error)"
                Self.pillLog.error("pill: binding read failed for \(botID ?? "-", privacy: .public): \(String(describing: error), privacy: .public)")
            }
        }
        guard !Task.isCancelled, epoch == modelLabelEpoch, botID == selectedBotID else { return }
        if let boundModel {
            // Printed exactly as the binding stores it: a name that already carries its own
            // provider (`opencode-go/deepseek-v4.1-flash`) is left whole by `SessionLine.model`.
            answer = (boundModel, nil)
        } else {
            // 1. The binding was asked above: `boundModel` is that answer.
            // 2. The roster's mirror of the same pin, kept current by `configureModel`.
            let pinned = (pinnedModel ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !pinned.isEmpty {
                answer = (pinnedModel, nil)
            } else if let botID, let catalogue = try? await modelCatalog(for: botID),
                      let settled = catalogue.settled {
                // 3. No binding and no mirror: the catalogue says what the driver runs by default.
                answer = (settled.label, settled.provider.isEmpty ? nil : settled.provider)
            } else {
                // 4. No pin and no catalogue: the driver the bot is bound to is still a true
                //    answer. The engine roster's `Bot` carries no harness field — a host-side bot's
                //    driver comes from the harness roster's own row, which is where `GET /v1/bots`
                //    puts it.
                let boundDriver = harnessRoster.first { $0.id == botID }?.harness ?? ""
                let driver = boundDriver.trimmingCharacters(in: .whitespacesAndNewlines)
                answer = (driver.isEmpty ? nil : driver, nil)
            }
        }
        // A last honest word rather than the empty fallback: the driver's default is a real answer
        // about this bot, and the note says where it came from. `Model` stays only for a bot that
        // named nothing at all.
        if answer.label == nil, let botID,
           let catalogue = try? await modelCatalog(for: botID),
           let settled = catalogue.settled, !settled.label.isEmpty {
            // `settled` is the catalogue's own word for "what this driver runs with no pin": the
            // entry it calls current, else its default. A real model name, not the word `Model`.
            answer = (settled.label, settled.provider.isEmpty ? nil : settled.provider)
            bindingNote = bindingNote ?? "the driver's default"
        }
        Self.pillLog.info("pill: bot=\(botID ?? "-", privacy: .public) label=\(answer.label ?? "-", privacy: .public) provider=\(answer.provider ?? "-", privacy: .public) note=\(bindingNote ?? "-", privacy: .public)")
        // Only a current read can update either the visible pill or its cache. A late answer
        // from an earlier visit to the same bot is not necessarily its current model.
        guard !Task.isCancelled, epoch == modelLabelEpoch, botID == selectedBotID else { return }
        if let botID { cachedModelNames[botID] = answer }
        modelLabel = answer.label
        modelProvider = answer.provider
        modelLabelNote = bindingNote
    }

    // MARK: Unread

    private func appendStreamed(_ text: String) { liveTurn.appendStreamed(text) }
    func appendReasoning(_ text: String) { liveTurn.appendReasoning(text) }
    func flushPendingReasoning() { liveTurn.flushPendingReasoning() }
    func resetLiveReasoning() { liveTurn.resetLiveReasoning() }
    private func setStreamed(_ value: String) { liveTurn.setStreamed(value) }

    /// When each bot's conversation was last looked at, by this device.
    ///
    /// What the live bubble prints: only the words no row has printed yet.
    ///
    /// The host streams a commentary and also seals it as `message.interim`, which becomes a row of
    /// its own with a time stamp. Both then showed the same paragraph — one of them with a caret
    /// under it — and it collapsed into a single one the moment the turn settled.
    public var visibleStreamingText: String {
        TranscriptVisibility.streamingRemainder(streamedText.isEmpty ? streamingText : streamedText,
                                                afterRows: turnAssistantRows)
    }

    /// The assistant words this turn has already written as rows.
    ///
    /// A turn can own several: the host seals a commentary at every tool call and again as
    /// `message.interim`, so one message reaches the transcript as a handful of paragraphs. The
    /// bubble and the completion gate both compare against all of them — comparing against only the
    /// last one is what printed two already-visible rows a second time (screenshot, 2026-11-10).
    private var turnAssistantRows: [String] {
        let start = min(max(0, turnRowStart), transcript.count)
        return transcript[start...].filter { $0.role == .assistant }.map(\.text)
    }

    /// The dot used to be raised only by `message.complete` for the session on screen — which the
    /// app does not receive for a bot it is not looking at, so a message that arrived on another bot
    /// (from the phone, from another agent, from cron) could never light it. Unread is now a
    /// comparison between the host's message time and this mark.
    @Published private(set) var lastRead: [String: Date] = [:]
    /// Per-bot revision bumped whenever an unread count/set changes outside a preview response.
    /// An in-flight preview answer skips bots whose revision moved, so it cannot erase a new event.
    private var unreadEventRevision: [String: Int] = [:]
    /// Local pending-clear intents for bots read while no host watermark was known. Never converted
    /// into a device-clock future watermark; consumed when an authoritative host record arrives.
    private var pendingClearBots: Set<String> = []
    private var pendingClearSnapshot: [String: Int] = [:]
    private var pendingClearSnapshotAt: [String: Double] = [:]

    /// Call when a conversation appears or disappears: whatever arrived while it was open counts as
    /// read, and a reply that lands while the list is showing marks its bot unread.
    public func setVisibleBot(_ botID: String?) {
        visibleBotID = botID
        if let botID {
            // One read path for visible/read-list/clear: host watermark only, or a scoped pending
            // clear intent when no host timestamp is known — never a device-clock future mark.
            clearUnread(botID)
        }
    }

    /// The host's own timestamp for a bot's newest message, when the sweep has reported one.
    private func hostActivityStamp(_ botID: String) -> Date? {
        botPreviewTimes[botID]
    }

    /// Every conversation read, in one deliberate act.
    ///
    /// Opening a chat reads it; this is the same act for the whole list, so nine badged bots and two
    /// badged rooms do not have to be opened one by one to clear a badge the person has no intention
    /// of reading. The marks are written the same way `setVisibleBot` writes them, so a dot cannot
    /// come back on the next refresh.
    public func markAllRead(at date: Date = Date()) {
        var ids = Set(bots.map(\.id))
        ids.formUnion(unreadBots)
        ids.formUnion(unreadCounts.keys)
        ids.formUnion(harnessUnread.keys)
        ids.formUnion(pendingClearBots)
        for id in ids {
            let snapshotCount = max(1, unreadCounts[id] ?? harnessUnread[id] ?? (unreadBots.contains(id) ? 1 : 0))
            let hadUnread = unreadBots.contains(id) || (unreadCounts[id] ?? 0) > 0 || (harnessUnread[id] ?? 0) > 0
            if let stamp = hostActivityStamp(id) {
                if lastRead[id] == nil || stamp > lastRead[id]! {
                    markRead(id, at: stamp)
                }
                // An explicit user clear also clears local mirrors at an equal/older host stamp.
                unreadBots.remove(id)
                unreadCounts[id] = nil
                harnessUnread[id] = nil
                bumpUnreadRevision(id)
                dropPendingClear(id)
            } else if hadUnread || pendingClearBots.contains(id) {
                // No host watermark yet: clear locally under a pending intent; never advance
                // lastRead to device now. The first authoritative host record resolves it.
                pendingClearBots.insert(id)
                pendingClearSnapshot[id] = snapshotCount
                pendingClearSnapshotAt[id] = nil
                unreadBots.remove(id)
                unreadCounts[id] = nil
                harnessUnread[id] = nil
                bumpUnreadRevision(id)
                savePendingClears()
            }
        }

        // Mark-all captures the authoritative covered watermark per room (the delivered cursor the
        // count was computed over), never a possibly newer summary latest_seq that could hide a
        // reply that arrived after the count. Only badges covered by that watermark are cleared.
        let coveredRooms = roomCountedSeq
        for room in rooms where roomUnreadCounts[room.id] != nil {
            let covered = coveredRooms[room.id] ?? room.latestSeq ?? 0
            roomUnreadRevision[room.id, default: 0] &+= 1
            markRoomRead(room.id, seq: covered)
        }
        // Delivered alerts reconcile with the same read action (bots and rooms).
        for id in ids { clearDeliveredReplyAlerts(for: id) }
        for room in rooms { clearDeliveredReplyAlerts(for: "room:\(room.id)") }
        // Counts for rooms with no covered watermark stay; markRoomRead cleared the covered ones.
        roomCountedSeq = roomCountedSeq.filter { roomUnreadCounts[$0.key] != nil }
    }

    /// Marks one bot unread by hand — the dot is a reminder, not a measurement.
    ///
    /// Reading a chat moves the mark forward and never back (that is what stops a badge
    /// reappearing), so "I want to come back to this" needs its own door: the mark is moved to
    /// just behind the newest message this device knows about. That makes the host count exactly
    /// that message — one unread, not the whole history — and the dot goes up now rather than at
    /// the next sweep (asked for 2026-11-15).
    public func markUnread(_ botID: String) {
        guard !botID.isEmpty else { return }
        dropPendingClear(botID)
        // Manual mark-unread is a reminder; never use a future timestamp. If the host timestamp is
        // unknown, keep the local count and let the next roster reconcile from the same frontier.
        if let newest = botPreviewTimes[botID] {
            lastRead[botID] = newest.addingTimeInterval(-1)
        } else if lastRead[botID] == nil {
            lastRead[botID] = Date.distantPast
        }
        Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
        unreadBots.insert(botID)
        if (unreadCounts[botID] ?? 0) == 0 { unreadCounts[botID] = 1 }
        bumpUnreadRevision(botID)
    }

    /// Whether there is anything to mark: the menu item greys out rather than promising a no-op.
    public var hasAnyUnread: Bool {
        !unreadBots.isEmpty
            || unreadCounts.values.contains(where: { $0 > 0 })
            || roomUnreadCounts.values.contains(where: { $0 > 0 })
    }

    public func markRead(_ botID: String, at date: Date = Date()) {
        guard !botID.isEmpty else { return }
        // Only an advancing host watermark may clear unread mirrors. A stale/repeated read-through
        // with an equal or older timestamp must not erase a genuinely new unread event.
        if let existing = lastRead[botID], existing >= date { return }
        lastRead[botID] = date
        Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
        clearDeliveredReplyAlerts(for: botID)
        unreadBots.remove(botID)
        unreadCounts[botID] = nil
        harnessUnread[botID] = nil
        bumpUnreadRevision(botID)
        dropPendingClear(botID)
    }

    private var lastReadKey: String { "dunebot.lastRead.\(storageScope)" }

    private func loadLastRead() {
        if let raw = Self.defaults.dictionary(forKey: lastReadKey) as? [String: Double] {
            lastRead = raw.mapValues(Date.init(timeIntervalSince1970:))
        }
        pendingClearBots = Set(Self.defaults.stringArray(forKey: pendingClearKey) ?? [])
        pendingClearSnapshot = (Self.defaults.dictionary(forKey: pendingClearCountKey) as? [String: Int]) ?? [:]
        pendingClearSnapshotAt = (Self.defaults.dictionary(forKey: pendingClearAtKey) as? [String: Double]) ?? [:]
    }

    private var pendingClearKey: String { "dunebot.pendingClear.\(storageScope)" }
    private var pendingClearCountKey: String { "dunebot.pendingClearCount.\(storageScope)" }
    private var pendingClearAtKey: String { "dunebot.pendingClearAt.\(storageScope)" }

    private func savePendingClears() {
        Self.defaults.set(Array(pendingClearBots), forKey: pendingClearKey)
        Self.defaults.set(pendingClearSnapshot, forKey: pendingClearCountKey)
        Self.defaults.set(pendingClearSnapshotAt, forKey: pendingClearAtKey)
    }

    private func bumpUnreadRevision(_ botID: String) {
        unreadEventRevision[botID] = (unreadEventRevision[botID] ?? 0) &+ 1
    }

    private func dropPendingClear(_ botID: String) {
        guard pendingClearBots.remove(botID) != nil else { return }
        pendingClearSnapshot[botID] = nil
        pendingClearSnapshotAt[botID] = nil
        savePendingClears()
    }

    /// Called before applying an authoritative host record for a bot read without a host stamp.
    /// Returns true when this record is the old already-cleared message and must not badge.
    private func reconcilePendingClear(botID: String, stamp: Date?, hostCount: Int) -> Bool {
        guard pendingClearBots.contains(botID) else { return false }
        let snapshotCount = max(1, pendingClearSnapshot[botID] ?? 1)
        if hostCount <= 0 {
            dropPendingClear(botID)
            return true
        }
        let snapAt = pendingClearSnapshotAt[botID].map(Date.init(timeIntervalSince1970:))
        if let stamp, let snapAt {
            if stamp <= snapAt {
                dropPendingClear(botID)
                if lastRead[botID] == nil || stamp > lastRead[botID]! {
                    lastRead[botID] = stamp
                    Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
                }
                bumpUnreadRevision(botID)
                return true
            }
            // A newer host reply exists. Advance only to the cleared snapshot stamp, keep the new
            // reply unread, and ask for a fresh current answer with that frontier.
            dropPendingClear(botID)
            if lastRead[botID] == nil || snapAt > lastRead[botID]! {
                lastRead[botID] = snapAt
                Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
            }
            bumpUnreadRevision(botID)
            schedulePreviewsCatchUp()
            return false
        }
        if let stamp {
            if hostCount <= snapshotCount {
                dropPendingClear(botID)
                if lastRead[botID] == nil || stamp > lastRead[botID]! {
                    lastRead[botID] = stamp
                    Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
                }
                bumpUnreadRevision(botID)
                return true
            }
            dropPendingClear(botID)
            bumpUnreadRevision(botID)
            schedulePreviewsCatchUp()
            return false
        }
        dropPendingClear(botID)
        return false
    }

    /// Raise the dot from the host's own clock: a message newer than the last time this bot was
    /// looked at, on a bot that is not the one on screen.
    fileprivate func noteRemoteActivity(for botID: String, at date: Date) {
        // Only an *actively visible* exact conversation is "being read". A selected chat while
        // the phone is locked/backgrounded is not: its reply must still notify.
        let activelyReading = isAppActive && botID == visibleBotID
        guard !activelyReading else { markRead(botID, at: date); return }
        let seen = lastRead[botID]
        if let seen {
            if date > seen {
                unreadBots.insert(botID)
                unreadEventRevision[botID] = (unreadEventRevision[botID] ?? 0) &+ 1
                // A floor under the number, at the same instant the banner goes up. The count
                // normally travels in the same answer as the timestamp, but it is a *snapshot*
                // that a slower answer can regress and a failed one can empty, so the badge used
                // to lag the banner by a sweep ("showed up a little late", 2026-11-14). One is not
                // a guess: the host has just been seen to write after our mark. The next read
                // replaces it with the exact number.
                if (unreadCounts[botID] ?? 0) == 0 { unreadCounts[botID] = 1 }
                let completedKey = Keys.notifiedPrefix + "completed." + storageScope + "." + botID
                let completedAt = Self.defaults.double(forKey: completedKey)
                if date.timeIntervalSince1970 > completedAt {
                    raiseReplyNotification(for: botID, at: date, isCompletion: true)
                }
            }
        } else {
            // First sight of a bot on this device: its history is not "unread", so seed the mark
            // with the newest message instead of lighting every row on first launch.
            lastRead[botID] = date
            Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
            bumpUnreadRevision(botID)
        }
    }

    public func hasUnread(_ botID: String) -> Bool { unreadBots.contains(botID) }

    /// The pet's way in to the same rule: its balloon is showing the bot's newest reply, so the
    /// badge goes.
    ///
    /// Deliberately a door onto `clearUnread` rather than a second implementation. The count, the
    /// dot and the read mark have to move together, and they already do in there — a caller that
    /// cleared the pet's badge by hand would leave the bot list showing one.
    public func markBotRead(_ botID: String) {
        clearUnread(botID)
    }

    /// Everything waiting on this device, for the Dock tile and the app icon.
    ///
    /// One number covering bots and rooms: the user is looking at one badge, and a badge that
    /// counted only bots would read `3` while four things were waiting.
    public var badgeCount: Int {
        ReplyNotificationPolicy.badge(unread: unreadCounts, rooms: roomUnreadCounts)
    }

    /// Turn banners and platform badges on or off. The in-app counts are untouched: this is one
    /// layer, and the settings copy says so.
    public func setReplyNotifications(enabled: Bool) {
        guard replyNotificationsEnabled != enabled else { return }
        replyNotificationsEnabled = enabled
        Self.defaults.set(enabled, forKey: Keys.replyNotifications)
    }

    public func isNotificationMuted(_ botID: String) -> Bool { mutedNotificationBots.contains(botID) }

    /// Quiet one bot. Kept in the model rather than `@AppStorage` per row: the decision is made
    /// once, in `raiseReplyNotification`, and a per-view store would let a row and the policy
    /// disagree about the same bot.
    public func toggleNotificationMute(_ botID: String) {
        guard !botID.isEmpty else { return }
        if mutedNotificationBots.contains(botID) {
            mutedNotificationBots.remove(botID)
        } else {
            mutedNotificationBots.insert(botID)
        }
        Self.defaults.set(mutedNotificationBots.sorted(), forKey: mutedNotificationsKey)
    }

    private var mutedNotificationsKey: String { Keys.mutedNotificationPrefix + hostName }

    private func loadNotificationSettings() {
        // An absent key means "never chosen", and the answer for a fresh install is on.
        replyNotificationsEnabled = Self.defaults.object(forKey: Keys.replyNotifications) as? Bool ?? true
        mutedNotificationBots = Set(Self.defaults.stringArray(forKey: mutedNotificationsKey) ?? [])
        notifiedIdentities = Array(Self.defaults.stringArray(forKey: notifiedIdentitiesKey) ?? [])
    }

    private var notifiedIdentitiesKey: String { Keys.notifiedPrefix + "identities." + storageScope }

    /// Record an event identity durably *before* handing it to the platform sink, so a later
    /// previews sweep/background refresh/relaunch cannot alert the same logical result twice.
    private func rememberNotifiedIdentity(_ identity: String) {
        guard !notifiedIdentities.contains(identity) else { return }
        notifiedIdentities.append(identity)
        if notifiedIdentities.count > 300 {
            notifiedIdentities.removeFirst(notifiedIdentities.count - 300)
        }
        Self.defaults.set(notifiedIdentities, forKey: notifiedIdentitiesKey)
        Self.defaults.set(notifiedIdentities, forKey: Keys.notifiedPrefix + storageScope)
    }

    /// Set from the shell's scene phase / foreground visibility.
    public func setAppActive(_ active: Bool) {
        isAppActive = active
    }

    /// Ask the platform notifier to clear delivered reply alerts for one conversation.
    public func clearDeliveredReplyAlerts(for conversationID: String) {
        replyNotificationRead?(conversationID)
    }

    /// Hand a newly arrived reply to whatever posts banners on this platform.
    ///
    /// Called from `noteRemoteActivity`, which is the one place the model learns "the host wrote
    /// something newer than this device has seen" for a bot that is not on screen — so the
    /// banner question is answered from the same evidence the unread badge uses.
    /// A turn reached an authoritative terminal state for the selected conversation. Only one
    /// ordinary notification is emitted per logical result: the completion records its frontier
    /// so a later previews sweep for the same reply cannot buzz again, and the same durable
    /// identity collapses duplicate completion/error frames.
    private func notifyTurnFinished(botID: String, text: String?, outcome: LiveTurnOutcome,
                                    failureReason: String? = nil, at date: Date = Date()) {
        let key = Keys.notifiedPrefix + "completed." + storageScope + "." + botID
        let previous = Self.defaults.double(forKey: key)
        if date.timeIntervalSince1970 <= previous + 0.001 {
            Self.defaults.set(max(previous, date.timeIntervalSince1970), forKey: key)
            return
        }
        Self.defaults.set(date.timeIntervalSince1970, forKey: key)
        let raw: String?
        if let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            raw = text
        } else if outcome == .cancelled {
            raw = nil
        } else if outcome == .failed || outcome == .interrupted {
            raw = nil
        } else {
            raw = text
        }
        raiseReplyNotification(for: botID, at: date, rawBody: raw,
                               isCompletion: true, failureReason: failureReason)
    }

    private func raiseReplyNotification(for botID: String,
                                        at date: Date,
                                        rawBody: String? = nil,
                                        eventID: String? = nil,
                                        isCompletion: Bool = false,
                                        failureReason: String? = nil) {
        guard ReplyNotificationPolicy.shouldDeliver(botID: botID,
                                                    visibleBotID: visibleBotID,
                                                    enabled: replyNotificationsEnabled,
                                                    muted: mutedNotificationBots,
                                                    appActive: isAppActive) else { return }
        let displayName = bots.first { $0.id == botID }?.displayName
        let raw = rawBody ?? botPreviewRaw[botID] ?? botPreviews[botID]
        let body = isCompletion
            ? ReplyNotificationPolicy.completionBody(raw, failureReason: failureReason)
            : ReplyNotificationPolicy.body(raw)
        let note = ReplyNotification(
            botID: botID,
            botName: ReplyNotificationPolicy.title(botName: displayName, botID: botID),
            body: body,
            badge: badgeCount,
            at: date,
            hostID: storageScope,
            eventID: eventID)
        guard !notifiedIdentities.contains(note.identity) else { return }
        rememberNotifiedIdentity(note.identity)
        replyNotificationSink?(note)
    }

    /// A completed group-chat reply: same active-and-visible rule, group identity in the title,
    /// speaker kept in the title, and a room deep link/thread so a tap lands in that room.
    private func raiseRoomReplyNotification(roomID: String, roomName: String, speaker: String,
                                            rawBody: String, at date: Date, eventID: String) {
        let visibleRoomID = isAppActive ? activeRoom?.id : nil
        guard ReplyNotificationPolicy.shouldDeliverRoom(roomID: roomID,
                                                        visibleRoomID: visibleRoomID,
                                                        enabled: replyNotificationsEnabled,
                                                        muted: mutedNotificationBots,
                                                        appActive: isAppActive) else { return }
        let title = speaker.isEmpty ? roomName : "\(roomName) · \(speaker)"
        let readable = NotificationPreview.replyBody(raw: rawBody)
        let note = ReplyNotification(
            botID: roomID,
            botName: title,
            body: readable,
            badge: badgeCount,
            at: date,
            hostID: storageScope,
            roomID: roomID,
            eventID: eventID)
        guard !notifiedIdentities.contains(note.identity) else { return }
        rememberNotifiedIdentity(note.identity)
        replyNotificationSink?(note)
    }

    /// What the badge on a bot's face shows: how many of its turns landed after this device last
    /// looked. Zero means no badge at all.
    public func unreadCount(_ botID: String) -> Int { unreadCounts[botID] ?? 0 }

    // MARK: Bot activity

    /// A message — either direction — is the only thing that reorders the bot list.
    public func toggleHidden(botID: String) {
        guard !botID.isEmpty else { return }
        if hiddenBots.contains(botID) { hiddenBots.remove(botID) } else { hiddenBots.insert(botID) }
        Self.defaults.set(Array(hiddenBots), forKey: hiddenKey)
    }

    public func isHidden(botID: String) -> Bool { hiddenBots.contains(botID) }

    /// The bots this device chooses to show: pinned first, then by last message.
    public var orderedBots: [Bot] {
        BotOrdering.order(bots, activity: botActivity, pinned: pinnedBots, hidden: hiddenBots)
    }

    private var hiddenKey: String { "dunebot.hiddenBots.\(storageScope)" }

    private func loadHiddenBots() {
        hiddenBots = Set(Self.defaults.stringArray(forKey: hiddenKey) ?? [])
    }

    public func recordActivity(for botID: String, at date: Date = Date()) {
        guard !botID.isEmpty else { return }
        if let existing = botActivity[botID], existing >= date { return }
        botActivity[botID] = date
        persistBotActivity()
    }

    private var botActivityKey: String { "dunebot.botActivity.\(storageScope)" }

    private func loadBotActivity() {
        guard let raw = Self.defaults.dictionary(forKey: botActivityKey) as? [String: Double] else { return }
        botActivity = raw.mapValues(Date.init(timeIntervalSince1970:))
    }

    private func persistBotActivity() {
        Self.defaults.set(botActivity.mapValues(\.timeIntervalSince1970), forKey: botActivityKey)
    }

    // MARK: Categories

    /// The owner's groups of bots, as the host has them. One file on the host, so the other app
    /// shows the same groups; this copy is a cache of the last answer, never a second source.
    @Published public private(set) var botCategoryState: BotCategoryState = .empty

    public var botCategories: [BotCategory] { botCategoryState.categories }

    /// The state the list draws: the host owns the grouping, and a bot's group comes from the bot.
    private var drawnCategoryState: BotCategoryState {
        var assignments: [String: String] = [:]
        for bot in bots {
            if let category = bot.category, !category.isEmpty { assignments[bot.id] = category }
        }
        return BotCategoryState(categories: botCategoryState.categories,
                                assignments: assignments,
                                order: botCategoryState.order)
    }

    public func categoryID(for botID: String) -> String? { drawnCategoryState.categoryID(for: botID) }

    private var botCategoriesKey: String { "dunebot.botCategories.\(storageScope)" }

    /// Which category read is the newest. A slow answer for a document that has since been written
    /// over must not be published, exactly like `botEpoch` for the session list.
    private var categoryToken = 0

    /// Draw the last document this host answered with, before any wire exists. Read-only: an
    /// assignment made offline is refused (and said so) rather than queued into a second truth
    /// that the host would overwrite at the next connect anyway.
    private func loadCachedBotCategories() {
        guard let data = Self.defaults.data(forKey: botCategoriesKey),
              let cached = try? JSONDecoder().decode(BotCategoryState.self, from: data) else { return }
        botCategoryState = cached
    }

    /// One place that publishes and caches, so the cache can never lag the screen.
    private func applyBotCategories(_ state: BotCategoryState) {
        botCategoryState = state
        if let data = state.encoded() { Self.defaults.set(data, forKey: botCategoriesKey) }
        cacheCategoriesSoon(state)
    }

    /// Persist the category definitions inside this host/account's cache document alongside the
    /// roster snapshot, fenced to the store it was read for.
    private func cacheCategoriesSoon(_ state: BotCategoryState) {
        let cache = diskCache
        let generation = cacheGeneration
        Task { [weak self] in
            guard let self, self.cacheGeneration == generation, self.diskCache === cache else { return }
            _ = await cache.storeCategories(state)
        }
    }

    /// Read the host's groups.
    ///
    /// A failure is logged and leaves the last answer standing: an empty document would read as
    /// "every category was deleted". Called on connect and reconnect (`start()`), on a pull to
    /// refresh, and after every write — that last one is what makes a change made on the phone
    /// appear here without the person going looking for a refresh.
    public func loadBotCategories() async {
        guard let hostCategories else { return }
        let generation = cacheGeneration
        let cache = diskCache
        // A read that started before a newer write must not publish over it.
        categoryToken += 1
        let token = categoryToken
        do {
            let state = try await hostCategories.categories()
            guard token == categoryToken, generation == cacheGeneration, diskCache === cache else { return }
            applyBotCategories(state)
        } catch {
            guard generation == cacheGeneration, diskCache === cache else { return }
            noteRefreshFailure("categories read", error: error, category: "bots")
        }
    }

    /// One write, to the host's `categories.json`. Every write returns the whole document, so one
    /// call redraws the list — no local merge to get wrong while the other device writes too. The
    /// document is then re-read from the host: the write's answer is what *this* write did, and the
    /// re-read is what the two devices agree on (the host is the only writer, last write wins).
    private func writeBotCategories(
        host: @escaping @Sendable (HostCategoriesClient) async throws -> BotCategoryState?
    ) async throws {
        guard canPerformRemoteActions else {
            throw RemoteActionUnavailable(remoteActionBlockReason ?? "This action needs an authenticated host connection.")
        }
        guard let hostCategories else { throw BotAdminUnavailable() }
        let generation = cacheGeneration
        let cache = diskCache
        let written = try await host(hostCategories)
        guard generation == cacheGeneration, diskCache === cache else {
            throw RemoteActionUnavailable("The host or account changed before the category change finished.")
        }
        categoryToken += 1
        // A host assignment answers with the bot, not the grouping: the re-read supplies it.
        if let written { applyBotCategories(written) }
        // The re-read is what the two devices agree on: the write's answer is what *this* write did.
        await loadBotCategories()
        guard generation == cacheGeneration, diskCache === cache else {
            throw RemoteActionUnavailable("The host or account changed before the category change finished.")
        }
        // A host assignment answers with the bot, not the grouping, so the roster is re-read too.
        let roster = await readHarnessRoster()
        guard generation == cacheGeneration, diskCache === cache else {
            throw RemoteActionUnavailable("The host or account changed before the category change finished.")
        }
        guard !rosterReadFailed, rosterAnswerWasAuthoritative else { return }
        applyHarnessRoster(roster)
        bots = Self.mergedBots(harness: roster)
    }

    public func addBotCategory(name: String) async throws {
        try await writeBotCategories(host: { try await $0.create(name: name) })
    }

    /// `id` is the category's id — on a host-owned grouping the name *is* the id, which is why the
    /// same call means the same thing on both kind of host.
    public func renameBotCategory(id: String, to name: String) async throws {
        try await writeBotCategories(host: { try await $0.rename(from: id, to: name) })
    }

    public func deleteBotCategory(id: String) async throws {
        try await writeBotCategories(host: { try await $0.delete(name: id) })
    }

    /// Move one category up (-1) or down (+1) in the owner's arrangement.
    ///
    /// The arrangement is computed from what is *drawn* — `botGroups` — so "up" means the group
    /// above the one on screen, not the one above it in the file. Pinned and Uncategorized are the
    /// app's own headings and are not part of it, so they are filtered out before moving.
    public func moveBotCategory(id: String, by offset: Int) async throws {
        guard offset != 0 else { return }
        var ids = botGroups
            .filter { !$0.isPinned && !$0.isUncategorized }
            .map(\.id)
        guard let from = ids.firstIndex(of: id) else { return }
        let to = from + offset
        guard ids.indices.contains(to) else { return }
        ids.swapAt(from, to)
        try await writeBotCategories(host: { try await $0.reorder(names: ids) })
    }

    /// The login cards waiting for the owner (docs/CREDENTIALS.md). Polled by the Mac's card centre.
    public func credentialCards() async throws -> [CredentialCard] {
        try await client.credentialCards()
    }

    /// Hand the owner's answer to the bridge. What they typed is not kept anywhere on this side.
    public func answerCredentialCard(id: String, values: [String: String]) async throws {
        try await client.answerCredentialCard(id: id, values: values)
    }

    /// Refuse a card. Always obeyed, and nothing is filled.
    public func cancelCredentialCard(id: String) async throws {
        try await client.cancelCredentialCard(id: id)
    }

    /// The host's vault by name (`GET /v1/vault`) — never by value, because `VaultItem` carries none.
    ///
    /// Reached from the Mac's and the phone's Vault panes, which show what this returns and nothing
    /// else. A failure is thrown rather than turned into `[]`: the panes must be able to tell an empty
    /// vault from a host they could not reach.
    public func vaultItems() async throws -> [VaultItem] {
        try await client.vaultItems()
    }

    /// Forget one saved secret (`DELETE /v1/vault/{name}`). The host answers 404 for a name it does not
    /// have, and the pane surfaces that instead of removing the row as if it had worked.
    public func deleteVaultItem(name: String) async throws {
        try requireRemoteAction()
        try await client.deleteVaultItem(name: name)
    }

    /// Rename a saved secret and, when `value` is given, replace what is stored under it
    /// (`PATCH /v1/vault/{name}`).
    ///
    /// `value` is the only value this side ever handles on the vault's behalf, and it travels one way:
    /// into the request. Nothing comes back to keep — the host answers with the item's new name — so a
    /// sheet that calls this has nothing left to clear but the field it was typed into.
    public func editVaultItem(name: String, rename: String, value: String?) async throws {
        try requireRemoteAction()
        try await client.editVaultItem(name: name, rename: rename, value: value)
    }

    /// Ask the host for a `store` card so the owner can type one value into the sheet that already
    /// exists. The value never passes through this call — only the name and the labels do.
    public func createVaultEntryCard(name: String, site: String?, note: String?) async throws -> CredentialCard {
        try requireRemoteAction()
        return try await client.createCredentialCard(site: site ?? "this host",
                                                     fields: ["secret"],
                                                     store: true,
                                                     saveAs: name,
                                                     note: note)
    }

    // MARK: - The host's harnesses, and the login each one holds

    /// `GET /v1/providers` — the host's three harnesses, with login state, account and setup.
    ///
    /// Host-level, not per bot: `opencode` has one login on this machine and every bot that runs it
    /// uses that one. A host older than the route throws `.providersUnavailable`, which the sheet
    /// draws as "update the host" rather than as an error the person could fix.
    public func providerCredentials() async throws -> [ProviderDriver] {
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        return try await botEvents.providerCredentials()
    }

    /// `POST /v1/providers/{driver}/login` — start one harness's sign-in.
    ///
    /// Returns the handle to poll and where the owner goes; `nil`-free, because a `202` without a
    /// `login_id` is not a flow this app can follow and is refused as malformed.
    public func startHarnessLogin(driver: String) async throws -> HarnessLoginTicket {
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        return try await botEvents.startHarnessLogin(driver: driver)
    }

    /// `GET /v1/providers/{driver}/login/{login_id}` — poll one flow.
    ///
    /// The sheet calls this on a timer while it is open; `ready` is the host saying the CLI now
    /// holds a login, and that is what flips the row without a manual refresh.
    public func harnessLoginStatus(driver: String,
                                   loginID: String) async throws -> HarnessLoginStatus {
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        return try await botEvents.harnessLoginStatus(driver: driver, loginID: loginID)
    }

    /// `POST /v1/providers/{driver}/login/cancel` — stop waiting. Closing the sheet is a cancel, so
    /// a flow nobody is watching does not stay pending on the host.
    public func cancelHarnessLogin(driver: String) async throws {
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        try await botEvents.cancelHarnessLogin(driver: driver)
    }

    /// `PUT /v1/providers/{driver}/providers/{provider}` — store one provider's key, write-only.
    ///
    /// The key is an argument and nothing else: it is not stored on the model, not published, and not
    /// kept after the call. The sheet clears its own field the moment this returns, and the answer is
    /// a mask the host composed.
    public func setHarnessProviderKey(driver: String, provider: String,
                                      key: String) async throws -> HarnessProviderWrite {
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        return try await botEvents.setHarnessProviderKey(driver: driver, provider: provider, key: key)
    }

    /// Remove one provider's key. `false` means another device already did, which is not an error.
    @discardableResult
    public func deleteHarnessProviderKey(driver: String, provider: String) async throws -> Bool {
        try requireRemoteAction()
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        return try await botEvents.deleteHarnessProviderKey(driver: driver, provider: provider)
    }

    /// `GET /v1/providers/{driver}/models` — one harness's catalogue, before a bot exists.
    ///
    /// The model sheet reads a bot's catalogue through `GET /v1/models?bot=`, which is the bot's
    /// harness's answer; this is the same question asked for a harness the create sheet is about to
    /// give a new bot.
    public func harnessModels(driver: String) async throws -> ModelCatalog {
        guard let botEvents else { throw BotEventsError.providersUnavailable }
        return try await botEvents.harnessModels(driver: driver)
    }

    // MARK: - Harness versions and the one update verb

    /// How often a running install is asked about. Two seconds is the pace a person watching an
    /// install reads, and it is one GET on the host — cheap enough to leave running.
    public static let harnessPollInterval: UInt64 = 2_000_000_000

    /// How long an update may run before the row stops claiming it is still going. The host's own
    /// install deadline is 15 minutes; this is that, plus room for the job to be read back.
    public static let harnessUpdateDeadline: TimeInterval = 20 * 60

    /// Read `GET /v1/harness`.
    ///
    /// Cheap and safe to spam: one GET, one read in flight at a time, and a second call while one
    /// is running is dropped rather than queued. Every failure clears the board and sets one
    /// sentence — a pane must never draw a version it could not read.
    public func refreshHarnesses() async {
        let generation = cacheGeneration
        let store = ObjectIdentifier(diskCache)
        // Single-flight is host-scoped: a fresh host's board is never dropped waiting on the old.
        guard harnessBoardLoadingGeneration != generation else { return }
        harnessBoardLoadingGeneration = generation
        harnessBoardLoading = true
        defer {
            if harnessBoardLoadingGeneration == generation {
                harnessBoardLoadingGeneration = nil
                harnessBoardLoading = false
            }
        }
        guard let botEvents else {
            guard generation == cacheGeneration else { return }
            harnessBoard = []
            harnessBoardError = "Not signed in to a host, so there are no harness versions to read."
            harnessBoardMeasured = false
            return
        }
        do {
            let answer = try await botEvents.harnessBoard()
            // A late answer or failure from the old host must never overwrite the new
            // host's board (or claim it was measured).
            guard generation == cacheGeneration, ObjectIdentifier(diskCache) == store else { return }
            guard let board = answer else {
                harnessBoard = []
                harnessBoardError = BotEventsError.harnessesUnavailable.message
                harnessBoardMeasured = false
                return
            }
            harnessBoard = board
            harnessBoardError = nil
            harnessBoardMeasured = true
        } catch {
            guard generation == cacheGeneration, ObjectIdentifier(diskCache) == store else { return }
            harnessBoard = []
            harnessBoardError = error.localizedDescription
            harnessBoardMeasured = false
        }
    }

    /// What one driver's row is doing about its version. Absent from the map is `idle`.
    public func harnessUpdate(for driver: String) -> HarnessUpdateState {
        harnessUpdates[driver] ?? .idle
    }

    /// `POST /v1/harness/{driver}/update`, then poll its job until it settles.
    ///
    /// A press while one is already running is ignored here, because the row cannot draw two. A
    /// refusal — no npm package, no `npm` on the host, a job already running — is stored as the
    /// **host's** sentence, which is what the row then prints.
    public func startHarnessUpdate(driver: String) async {
        let name = driver.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, !harnessUpdate(for: name).isRunning else { return }
        guard let botEvents else {
            harnessUpdates[name] = .refused("Not signed in to a host, so there is nothing to update.")
            return
        }
        harnessUpdates[name] = .running(HarnessUpdateProgress(note: "starting", elapsed: 0))
        do {
            let job = try await botEvents.startHarnessUpdate(driver: name)
            harnessUpdates[name] = .running(HarnessUpdateProgress(note: job.message, elapsed: 0))
            harnessPollTasks[name]?.cancel()
            harnessPollTasks[name] = Task { [weak self] in
                await self?.runHarnessPoll(driver: name, job: job, startedAt: Date())
            }
        } catch {
            // Verbatim: `.hostRefused` carries the route's own sentence, and `.harnessesUnavailable`
            // its own. A refusal is written for the person reading it.
            harnessUpdates[name] = .refused(error.localizedDescription)
        }
    }

    /// Stop asking about running jobs. The host keeps installing — the job id survives this app —
    /// but a pane nobody has open should not poll. A press after reopening asks the host again,
    /// which answers `409 update_running` and names the job still going.
    public func stopHarnessUpdatePolls() {
        for task in harnessPollTasks.values { task.cancel() }
        harnessPollTasks.removeAll()
        for (driver, state) in harnessUpdates where state.isRunning {
            harnessUpdates[driver] = .idle
        }
    }

    /// The poll itself: ask, settle, stop. It ends on completion, on failure, on its deadline, or
    /// when the task is cancelled because the pane went away.
    private func runHarnessPoll(driver: String, job: HarnessUpdateJob, startedAt: Date) async {
        var current = job
        while !Task.isCancelled {
            switch current.state {
            case .some(.done):
                settleHarnessUpdate(driver, current)
                return
            case .some(.failed):
                harnessUpdates[driver] = .refused(
                    current.message ?? "the host stopped the update without saying why")
                harnessPollTasks[driver] = nil
                return
            case .some(.running), .none:
                // `.none` is a state this build does not know — a newer host's word. Keep asking
                // until the deadline rather than inventing an ending.
                break
            }
            let elapsed = Date().timeIntervalSince(startedAt)
            if elapsed > Self.harnessUpdateDeadline {
                harnessUpdates[driver] = .refused(
                    "the update did not finish within 20 minutes; it may still be running on the host")
                harnessPollTasks[driver] = nil
                return
            }
            harnessUpdates[driver] = .running(HarnessUpdateProgress(note: current.message,
                                                                   elapsed: elapsed))
            try? await Task.sleep(nanoseconds: Self.harnessPollInterval)
            if Task.isCancelled { return }
            do {
                current = try await readHarnessJob(driver: driver, job: job.id)
            } catch {
                harnessUpdates[driver] = .refused(error.localizedDescription)
                harnessPollTasks[driver] = nil
                return
            }
        }
    }

    /// The install finished: say what it moved from and to, then re-read the board so the version
    /// beside the name is the host's answer and not the job's memory of it.
    private func settleHarnessUpdate(_ driver: String, _ job: HarnessUpdateJob) {
        harnessUpdates[driver] = .done(from: job.from, to: job.to,
                                      closedWarmSessions: job.warmClosed)
        harnessPollTasks[driver] = nil
        Task { await refreshHarnesses() }
    }

    private func readHarnessJob(driver: String, job: String) async throws -> HarnessUpdateJob {
        guard let botEvents else { throw BotEventsError.harnessesUnavailable }
        return try await botEvents.harnessUpdateJob(driver: driver, job: job)
    }

    /// Which harness a bot runs, from the host's own roster row.
    ///
    /// The binding is the authority (`GET /v1/bots` reads `harness` from it), so this is a read of
    /// what the host said, not of what this app last wrote.
    public func harness(for bot: BotID?) -> String? {
        guard let bot else { return nil }
        return harnessRoster.first { $0.id == bot }?.harness
    }

    /// `PATCH /v1/bots/{bot}` with `harness` — the only writer of a bot's harness.
    ///
    /// A bot's model pin belongs to its harness: a pin written for `opencode` is meaningless to
    /// `codex`. The host clears what it must (the route's own rule); this side re-reads the roster so
    /// the settings row and the model sheet agree with the binding immediately, rather than after the
    /// next sweep.
    public func setBotHarness(_ harness: String, for bot: BotID) async throws {
        try requireRemoteAction()
        let name = harness.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw BotEventsError.malformedResponse }
        try await client.editBot(bot, persona: nil, model: nil, driver: name)
        // `Bot` carries no harness field — the roster does — so one roster read is what makes the
        // change visible to the settings row and to the model sheet in the same turn.
        await refreshHarnessRoster()
    }

    /// One native agent card (`GET /v1/cards/{id}?session=…&message=…`) — the document a `::card{…}`
    /// line in a reply names.
    ///
    /// A passthrough on purpose: the transcript's `CardLoader` decides when a card is fetched, how
    /// long a failure is remembered, and what the bubble draws instead. This only says where the
    /// client is, so a Mac row (which holds no model, by design) can be handed one closure instead
    /// of the whole app.
    public func fetchCard(id: String, session: SessionID, message: String) async throws -> CardFetch {
        try await client.card(id: id, session: session, message: message)
    }

    // MARK: Reactions

    /// Whether the host is the source of truth for reactions on this connection.
    ///
    /// An unpaired app has no host to agree with, so it keeps them on the device — exactly the
    /// behaviour it had before they were synced. Everything else asks the host.
    public var reactionsAreHostBacked: Bool { true }

    /// The emoji on one message of the conversation on screen.
    ///
    /// One map serves both cases: the host's answer when paired, the device's own document when
    /// not. The views never touch `@AppStorage` — one place decides, so a reaction can no longer be
    /// "local" on one device and invisible on the other.
    ///
    /// The caller supplies only the message half, from the shared rule
    /// (``ReactionKey/message(rowID:entryID:)``); the host, bot and session are this model's. A shell
    /// that assembled the composite itself is how a badge could be stored under a name the row never
    /// looked up.
    public func reaction(forMessage message: String) -> String? {
        guard let key = conversationReactionKey(message) else { return nil }
        return reactions[key.storageKey]
    }

    /// Set or clear one message's reaction, given the message half of its key.
    public func setReaction(_ emoji: String?, forMessage message: String) async {
        guard let key = conversationReactionKey(message) else { return }
        await setReaction(emoji, for: key)
    }

    /// The emoji on one transcript row of the conversation on screen.
    public func reaction(forRowID rowID: Int64?, entryID: String) -> String? {
        reaction(forMessage: ReactionKey.message(rowID: rowID, entryID: entryID))
    }

    /// Set or clear the reaction on one row of the conversation on screen.
    ///
    /// The toggle the pickers have always had: the emoji already there is removed, any other
    /// replaces it — so a message can only ever wear one reaction, from either device.
    public func react(_ emoji: String, rowID: Int64?, entryID: String) async {
        let message = ReactionKey.message(rowID: rowID, entryID: entryID)
        guard let key = conversationReactionKey(message) else { return }
        await setReaction(reactions[key.storageKey] == emoji ? nil : emoji, for: key)
    }

    /// One message's full key: this model's host, bot and session, and the caller's message half.
    ///
    /// The session is the **durable** id, not whichever id this window happens to be attached as: a
    /// runtime id is minted per attach, so a key built from it is one the other device can never
    /// compute.
    private func conversationReactionKey(_ message: String) -> ReactionKey? {
        guard let bot = selectedBotID, let session = reactionSession else { return nil }
        return ReactionKey(host: hostName, bot: bot, session: session, message: message)
    }

    /// The conversation on screen, as both devices know it.
    ///
    /// `selectedSessionID` is normally the durable id already; it is not when the window adopted a
    /// moved conversation from an event. `durableIDs` is what `adopt` recorded for that id.
    private var reactionSession: SessionID? {
        guard let session = selectedSessionID else { return nil }
        return durableIDs[session] ?? session
    }

    /// Set one reaction, or clear it with `nil` (the toggle is the caller's, as it always was).
    ///
    /// Paired, the host is the truth: the badge moves now and is put back if the host **refuses**
    /// it, so a reaction never looks saved when the other device will never see it. A host that
    /// never answered — offline, a dead ticket — is a tap kept on this device and handed over on the
    /// next open, because the reader's own reaction must not blink away under their finger.
    /// Unpaired, it is the device's own document and no network is touched: the offline behaviour,
    /// unchanged.
    public func setReaction(_ emoji: String?, for key: ReactionKey) async {
        guard ReactionKey.isValidMessage(key.message) else { return }
        guard canPerformRemoteActions else {
            lastSendError = remoteActionBlockReason ?? "Reconnect to react to a message."
            return
        }
        guard true else {
            reactionLocal.set(emoji, for: key.storageKey)
            apply(emoji, to: key.storageKey)
            return
        }
        let previous = reactions[key.storageKey]
        apply(emoji, to: key.storageKey)
        do {
            try await client.setReaction(bot: key.bot, session: key.session,
                                         message: key.message, emoji: emoji, by: deviceName)
            // This device's copy follows the host's: an offline launch draws the same badge, and
            // the next open has nothing left to hand over.
            reactionLocal.set(emoji, for: key.storageKey)
        } catch ReactionSyncError.refused(let status, let detail) {
            // The host answered and said no (a key it cannot place, an emoji it will not store).
            // Putting the badge back is what keeps the screen honest: the other device would
            // contradict it at the next open.
            apply(previous, to: key.storageKey)
            reactionLocal.set(previous, for: key.storageKey)
            lastSendError = "could not save the reaction: "
                + (detail ?? "the host refused it (\(status))")
            ClientLog.note("reaction write refused for \(key.message): \(status) \(detail ?? "")",
                           level: .warning, category: "reactions")
        } catch {
            // No answer at all: keep the tap, keep it on this device, and let the next open push it.
            reactionLocal.set(emoji, for: key.storageKey)
            reactionsImported.remove(conversationID(bot: key.bot, session: key.session))
            lastSendError = "saved on this device; it will sync when the host is reached"
            ClientLog.note("reaction write unreachable for \(key.message): \(error.localizedDescription)",
                           level: .warning, category: "reactions")
        }
    }

    /// Fill `reactions` for whatever conversation is on screen.
    ///
    /// Called on every conversation open (`adoptStoredConversation`, `paintAdoptedConversation`), on
    /// every bot pick that resumes one (`select`), on every socket `ready` — which is also what a
    /// reconnect and a foreground arrive as — and by each shell when it comes back to the front. The
    /// host is the truth, and this read is what makes a reaction set on the other device appear here
    /// even when its live frame was missed while this app was asleep.
    public func refreshReactions() {
        reactionsTask?.cancel()
        guard let bot = selectedBotID, let session = reactionSession else {
            reactions = [:]
            return
        }
        // What this device already knows, at once. Paired, it is the last answer the host gave
        // (mirrored on every read); unpaired, it is all there is.
        reactions = localReactions(bot: bot, session: session)
        guard true else { return }
        let epoch = botEpoch
        reactionsTask = Task { [weak self] in
            await self?.loadReactions(bot: bot, session: session, epoch: epoch)
        }
    }

    private func loadReactions(bot: String, session: SessionID, epoch: Int) async {
        do {
            let rows = try await client.reactions(bot: bot, session: session)
            guard epoch == botEpoch, reactionSession == session, selectedBotID == bot else { return }
            var host: [String: String] = [:]
            for (message, reaction) in rows {
                let key = ReactionKey(host: hostName, bot: bot, session: session, message: message)
                host[key.storageKey] = reaction.emoji
            }
            // Then hand over what this device holds and the host has never seen — a tap made
            // offline, or a reaction from before the host owned them — once, and only where the
            // host answered nothing. A key the host already has is the host's answer, not ours to
            // overwrite with an older copy.
            let known = Set(rows.keys)
            let handed = await importLocalReactions(bot: bot, session: session,
                                                    known: known, epoch: epoch)
            guard epoch == botEpoch, reactionSession == session, selectedBotID == bot else { return }
            for (message, emoji) in handed {
                let key = ReactionKey(host: hostName, bot: bot, session: session, message: message)
                host[key.storageKey] = emoji
            }
            // The device's copy becomes what the host just agreed to: an offline launch draws the
            // same badges, and an entry the other device cleared cannot come back from this cache.
            reactionLocal.replaceConversation(
                ReactionKey.conversationPrefix(host: hostName, bot: bot, session: session),
                with: host)
            reactions = host
        } catch is CancellationError {
            return
        } catch ReactionSyncError.noBridge {
            // The route is not there (an older host): this device keeps its own copy, and the
            // behaviour is what it was before reactions were synced.
            guard epoch == botEpoch, reactionSession == session else { return }
            reactions = localReactions(bot: bot, session: session)
        } catch {
            guard epoch == botEpoch, reactionSession == session else { return }
            // The host could not answer. Draw what this device already had rather than nothing —
            // and do not treat it as an error the reader has to dismiss.
            reactions = localReactions(bot: bot, session: session)
            ClientLog.note("reactions unavailable for \(session): \(error.localizedDescription)",
                           level: .info, category: "reactions")
        }
    }

    /// Hand the device's reactions for one conversation to the host — once, and only the ones the
    /// host has nothing for.
    ///
    /// This is what stops an upgrade, or a tap made offline, from being lost: the reaction is still
    /// in the local document, and the first open with the host reachable pushes it up. The
    /// conversation is then marked imported — the host is the truth, and a re-send would resurrect a
    /// reaction the other device has since cleared. A `known` key is never touched: overwriting the
    /// host's copy with this device's older one is the same bug from the other side.
    ///
    /// Returns the ones that landed, keyed by the message half, so the caller can draw them without
    /// a second round trip.
    private func importLocalReactions(bot: String, session: SessionID,
                                      known: Set<String>, epoch: Int) async -> [String: String] {
        let conversation = conversationID(bot: bot, session: session)
        guard !reactionsImported.contains(conversation) else { return [:] }
        var pending: [(key: ReactionKey, emoji: String)] = []
        for (storageKey, emoji) in reactionLocal.all() {
            guard let key = ReactionKey.parse(storageKey),
                  key.host == hostName, key.bot == bot, key.session == session,
                  ReactionKey.isValidMessage(key.message),
                  !known.contains(key.message) else { continue }
            pending.append((key: key, emoji: emoji))
        }
        guard !pending.isEmpty else {
            reactionsImported.insert(conversation)
            return [:]
        }
        var landed: [String: String] = [:]
        var allLanded = true
        for (key, emoji) in pending {
            if epoch != botEpoch { return landed }
            do {
                try await client.setReaction(bot: key.bot, session: key.session,
                                             message: key.message, emoji: emoji, by: deviceName)
                landed[key.message] = emoji
            } catch {
                // Offline, or the host refused one: try the whole set again on the next open
                // rather than marking the conversation imported and losing it.
                allLanded = false
            }
        }
        if allLanded {
            reactionsImported.insert(conversation)
        }
        return landed
    }

    /// The device's own reactions for one conversation, keyed by storage key.
    private func localReactions(bot: String, session: SessionID) -> [String: String] {
        var out: [String: String] = [:]
        for (storageKey, emoji) in reactionLocal.all() {
            guard let key = ReactionKey.parse(storageKey),
                  key.bot == bot, key.session == session else { continue }
            out[storageKey] = emoji
        }
        return out
    }

    /// One conversation, as the imported-set spells it. A NUL cannot appear in a profile name or a
    /// session id, so two different pairs cannot share one string.
    private func conversationID(bot: String, session: SessionID) -> String {
        "\(bot)\u{0}\(session)"
    }

    /// Put one emoji in the in-memory map (or take it out).
    private func apply(_ emoji: String?, to storageKey: String) {
        if let emoji, !emoji.isEmpty {
            reactions[storageKey] = emoji
        } else {
            reactions.removeValue(forKey: storageKey)
        }
    }

    /// The Integrations screen's data (docs/INTEGRATIONS.md).
    public func integrations() async throws -> IntegrationsState {
        try await client.integrations()
    }

    /// `GET /v1/integrations/{name}` — the Composio or Tailscale key, as a mask plus the source
    /// that is in force. There is no method here that returns a key, because the host has none.
    public func integrationKey(_ name: String) async throws -> IntegrationKeyState {
        try await client.integrationKey(name)
    }

    /// `POST /v1/integrations/{name}` — store a key typed into the Integrations panel. The answer
    /// is the host's own mask and source, which is what the card redraws from.
    @discardableResult
    public func setIntegrationKey(_ name: String, key: String) async throws -> IntegrationKeyState {
        try requireRemoteAction()
        return try await client.setIntegrationKey(name, key: key)
    }

    /// `DELETE /v1/integrations/{name}` — remove the stored key. An environment key is a different
    /// layer and stays, which the answer's `source` still states.
    @discardableResult
    public func removeIntegrationKey(_ name: String) async throws -> IntegrationKeyState {
        try requireRemoteAction()
        return try await client.deleteIntegrationKey(name)
    }

    /// What a key-based service asks for, as Composio declares it.
    public func integrationKeyFields(slug: String) async throws -> [IntegrationKeyField] {
        try await client.integrationKeyFields(slug: slug)
    }

    /// Hand the owner's key to the host, which passes it to Composio. Nothing comes back but an acknowledgement.
    public func connectIntegrationWithKey(slug: String, values: [String: String]) async throws {
        try requireRemoteAction()
        try await client.connectIntegrationWithKey(slug: slug, values: values)
    }

    /// The hosted Composio page for one service, ready to open in a browser.
    public func connectIntegration(slug: String, alias: String? = nil) async throws -> String {
        try requireRemoteAction()
        return try await client.connectIntegration(slug: slug, alias: alias)
    }

    /// Name a connected account: "personal", "work" — what the owner will call it later.
    public func renameIntegration(slug: String, accountID: String, alias: String) async throws {
        try requireRemoteAction()
        try await client.renameIntegration(slug: slug, accountID: accountID, alias: alias)
    }

    public func disconnectIntegration(slug: String, accountID: String? = nil) async throws {
        try requireRemoteAction()
        try await client.disconnectIntegration(slug: slug, accountID: accountID)
    }

    /// Whether a move in `offset` has anywhere to go — what greys out the menu item at the ends.
    public func canMoveBotCategory(id: String, by offset: Int) -> Bool {
        let ids = botGroups.filter { !$0.isPinned && !$0.isUncategorized }.map(\.id)
        guard let from = ids.firstIndex(of: id) else { return false }
        return ids.indices.contains(from + offset)
    }

    /// `nil` puts the bot back in Uncategorized.
    ///
    /// The host route is `PATCH /v1/bots/{bot}` with `{"category": …}` — a field of the bot — and it
    /// answers with the bot rather than the grouping, so the roster is re-read.
    public func setBotCategory(_ botID: String, to categoryID: String?) async throws {
        try await writeBotCategories(host: { client in
            try await client.assign(bot: botID, category: categoryID)
            return nil
        })
    }

    // MARK: Roster configuration

    /// The soul a new bot starts from, and the one Dunebot itself would use.
    @Published public private(set) var botDefaults: BotDefaults = .empty
    /// Whether the last read of the defaults failed. The pane keeps its box empty and says so
    /// rather than leaving the owner to wonder whether the default is genuinely blank.
    @Published public private(set) var botDefaultsReadFailed = false
    /// One switch for both panes: a save in flight must not be doubled by a second tap.
    @Published public private(set) var rosterBusy = false
    /// The host's own file store (`docs/FILES.md`): what bots have shared, newest first. Each row
    /// carries the signed link the host answered; nothing here builds one.
    @Published public private(set) var hostFiles: [HostFile] = []
    /// Whether the last read failed. An empty list after a failed read is not "no files".
    @Published public private(set) var hostFilesReadFailed = false

    public func loadHostFiles(bot: String? = nil) async {
        do {
            hostFiles = try await client.hostFiles(bot: bot)
            hostFilesReadFailed = false
        } catch {
            hostFilesReadFailed = true
            ClientLog.note("files could not be read: \(error.localizedDescription)",
                           level: .warning, category: "roster")
        }
    }

    /// `nil` on success, or the sentence to show. The row disappears only after the host said so.
    public func deleteHostFile(_ file: HostFile) async -> String? {
        do {
            try await client.deleteHostFile(bot: file.bot, name: file.name)
            hostFiles.removeAll { $0.id == file.id }
            return nil
        } catch {
            ClientLog.note("file delete refused: \(error.localizedDescription)",
                           level: .warning, category: "roster")
            return "The host refused the delete: \(error.localizedDescription)"
        }
    }

    public func loadBotDefaults() async {
        do {
            botDefaults = try await client.botDefaults()
            botDefaultsReadFailed = false
        } catch {
            botDefaultsReadFailed = true
            ClientLog.note("defaults could not be read: \(error.localizedDescription)",
                           level: .warning, category: "roster")
        }
    }

    /// `nil` on success, or the sentence to show. An empty text is the reset, not an error.
    public func saveDefaultSoul(_ text: String) async -> String? {
        rosterBusy = true
        defer { rosterBusy = false }
        do {
            botDefaults = try await client.setDefaultSoul(text)
            botDefaultsReadFailed = false
            return nil
        } catch {
            ClientLog.note("default soul refused: \(error.localizedDescription)",
                           level: .warning, category: "roster")
            return "The host refused the change: \(error.localizedDescription)"
        }
    }

    /// Every bot's config as one document, or nil when the host would not answer.
    public func backupDocument() async -> Data? {
        rosterBusy = true
        defer { rosterBusy = false }
        do { return try await client.exportBackup() }
        catch {
            ClientLog.note("backup failed: \(error.localizedDescription)",
                           level: .warning, category: "roster")
            return nil
        }
    }

    /// The export as a zip: the same document plus each bot's icon.
    public func backupArchive() async -> Data? {
        rosterBusy = true
        defer { rosterBusy = false }
        do { return try await client.exportBackupZip() } catch {
            ClientLog.note("archive failed: \(error.localizedDescription)", level: .warning, category: "roster")
            return nil
        }
    }

    /// The prompt to hand another platform's bot, so its export arrives in a shape this host reads.
    public func importPromptText() async -> String? {
        do { return try await client.importPrompt() } catch {
            ClientLog.note("import prompt failed: \(error.localizedDescription)", level: .warning,
                           category: "roster")
            return nil
        }
    }

    /// What an import would do, without doing it. The owner approves this before anything is written.
    public func previewImport(_ file: Data, mode: BotImportMode) async -> (BackupImportResult?, String?) {
        rosterBusy = true
        defer { rosterBusy = false }
        do { return (try await client.importBackup(file, mode: mode, dryRun: true), nil) } catch {
            return (nil, importFailure(error))
        }
    }

    /// Apply the import, then re-read the roster so the change is visible without a relaunch.
    public func applyImport(_ file: Data, mode: BotImportMode) async -> (BackupImportResult?, String?) {
        guard canPerformRemoteActions else {
            return (nil, remoteActionBlockReason ?? "This action needs an authenticated host connection.")
        }
        rosterBusy = true
        defer { rosterBusy = false }
        do {
            let result = try await client.importBackup(file, mode: mode, dryRun: false)
            await loadBots()
            return (result, nil)
        } catch {
            return (nil, importFailure(error))
        }
    }

    /// The host already refuses a foreign file with a sentence; pass that through rather than a code.
    private func importFailure(_ error: Error) -> String {
        let text = String(describing: error)
        if let range = text.range(of: "detail") {
            return String(text[range.lowerBound...]).prefix(240).description
        }
        return "Import failed: \(error.localizedDescription)"
    }

    /// Rebuild what the document has and this host does not, then re-read the roster so the change is
    /// visible without a relaunch.
    public func restoreBackup(_ document: Data) async -> (BackupRestoreResult?, String?) {
        guard canPerformRemoteActions else {
            return (nil, remoteActionBlockReason ?? "This action needs an authenticated host connection.")
        }
        rosterBusy = true
        do {
            let outcome = try await client.restoreBackup(document)
            rosterBusy = false
            await loadBots()
            await loadBotCategories()
            return (outcome, nil)
        } catch {
            rosterBusy = false
            ClientLog.note("restore refused: \(error.localizedDescription)",
                           level: .warning, category: "roster")
            return (nil, "The host refused the file: \(error.localizedDescription)")
        }
    }

    // MARK: Searching the transcripts

    /// The findings for the query on screen, and the query they belong to.
    @Published public private(set) var searchPage: BotSearchPage = .empty
    @Published public private(set) var searchQuery: String = ""
    @Published public private(set) var searchRunning = false
    /// Which run is current: an answer that arrives after a newer query was typed must not replace
    /// that newer answer.
    private var searchToken = 0

    /// Search every bot's conversation. The caller debounces; this keeps the last answer only.
    public func searchTranscripts(_ query: String) async {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard needle.count >= 2 else {
            searchToken += 1
            searchQuery = needle
            searchPage = .empty
            searchRunning = false
            return
        }
        searchToken += 1
        let token = searchToken
        searchQuery = needle
        searchRunning = true
        do {
            let page = try await client.searchTranscripts(needle, limit: 50, offset: 0)
            guard token == searchToken else { return }
            searchPage = page
        } catch {
            guard token == searchToken else { return }
            // A failed search is not an empty one: the message says so instead of pretending the
            // host has nothing to say about the phrase.
            ClientLog.note("search failed: \(error.localizedDescription)", level: .warning, category: "search")
            searchPage = .empty
        }
        if token == searchToken { searchRunning = false }
    }

    /// The exchanges between two bots — what the pair modal reads.
    public func transfers(between first: String, and second: String) async -> [BotTransfer] {
        do { return try await client.botTransfers(between: first, and: second, limit: 100) }
        catch {
            ClientLog.note("bot transfers failed: \(error.localizedDescription)",
                           level: .warning, category: "search")
            return []
        }
    }

    /// The list, folded into its headings. Pinned above everything, categories by name,
    /// Uncategorized last.
    public var botGroups: [BotGroup] {
        // `drawnCategoryState`, not `botCategoryState`: on a host-owned grouping a bot's group is
        // the bot's own field, so the phone draws exactly the headings the Mac wrote.
        BotGrouping.groups(bots: orderedBots, state: drawnCategoryState, pinned: pinnedBots)
    }

    // MARK: Bot pins

    /// Pin or unpin one bot. Pins are ordered by the host's own list, so there is no pin
    /// timestamp to keep: the set is enough, and toggling is idempotent per bot.
    public func togglePin(botID: String) {
        guard !botID.isEmpty else { return }
        if pinnedBots.contains(botID) {
            pinnedBots.remove(botID)
        } else {
            pinnedBots.insert(botID)
        }
        persistPinnedBots()
    }

    public func isPinned(botID: String) -> Bool { pinnedBots.contains(botID) }

    private var pinnedBotsKey: String { "dunebot.pinnedBots.\(storageScope)" }

    // MARK: Drafts

    /// The key one bot's draft is parked under. Host-scoped: two hosts can serve bots with the
    /// same id, and a draft typed on one must not appear on the other.
    private func draftKey(_ botID: String) -> String { "dunebot.draft.\(storageScope).\(botID)" }

    /// The draft stored for one bot on this host, or "" when none was ever typed.
    public func storedDraft(for botID: String?) -> String {
        guard let botID, !botID.isEmpty else { return "" }
        return Self.defaults.string(forKey: draftKey(botID)) ?? ""
    }

    /// Park a draft for one bot; an empty string clears the stored copy.
    public func storeDraft(_ text: String, for botID: String?) {
        guard let botID, !botID.isEmpty else { return }
        let key = draftKey(botID)
        if text.isEmpty {
            Self.defaults.removeObject(forKey: key)
        } else {
            Self.defaults.set(text, forKey: key)
        }
    }

    private func loadPinnedBots() {
        pinnedBots = Set(Self.defaults.stringArray(forKey: pinnedBotsKey) ?? [])
    }

    /// A pin for a bot the host no longer serves is harmless and is kept: if the profile comes
    /// back, so does its place at the top.
    private func persistPinnedBots() {
        Self.defaults.set(pinnedBots.sorted(), forKey: pinnedBotsKey)
    }

    // MARK: Per-bot model

    /// The model menu for one bot. Scoped, because each profile has its own catalogue and its own
    /// current model — asking globally answers for whichever profile the host defaults to.
    public func modelCatalog(for botID: String) async throws -> ModelCatalog {
        let epoch = navigationEpoch
        let catalogue = try await client.modelCatalogue(bot: botID)
        // The window is the model's: the host reads it from the driver's own registry, so it is
        // known before a single turn has run.
        if navigationIsCurrent(epoch, bot: botID) { applyCatalogueWindow(catalogue) }
        return catalogue
    }

    /// Take the catalogue's context window as the gauge's denominator.
    ///
    /// Only the denominator, and only when the host named one: the numerator stays the newest turn's
    /// own usage, and a driver that states no window leaves the row printing the count with no
    /// denominator rather than against a number this app invented.
    private func applyCatalogueWindow(_ catalogue: ModelCatalog) {
        guard let window = catalogue.contextWindow, window > 0 else { return }
        contextMax = window
    }

    /// Ask for the durable usage without making the caller wait: the synchronous open path calls
    /// this, and the task does the reading.
    private func requestUsageRefresh(for botID: String) {
        Task { @MainActor [weak self] in
            await self?.refreshUsage(for: botID)
        }
    }

    /// What this bot and its conversation have spent (`GET /v1/bots/{bot}/usage`).
    ///
    /// The durable half of the counter: a launch reads it before any frame arrives, and the
    /// conversation totals are what "session total" means. A host that cannot answer (an engine
    /// host, an older bridge) reports nothing rather than a zero.
    @discardableResult
    public func refreshUsage(for botID: String) async -> BotUsage? {
        let epoch = navigationEpoch
        do {
            let usage = try await client.botUsage(bot: botID)
            guard navigationIsCurrent(epoch, bot: botID) else { return usage }
            // The host's own sum, zero included: `0` is a measurement ("no turn has run in this
            // conversation"), and the row prints it rather than drawing nothing and then jumping
            // when the first number lands. `nil` stays nil for a host that never answered.
            // The `+N` beside it is a *frame's* news — the turn that just landed — so a launch that
            // reads the store does not claim one: the newest turn may be from yesterday.
            sessionTokens = usage.conversation.totalTokens
            // …and the gauge: `used` of `window`, which is what the row prints. Keyed to the
            // conversation it describes, exactly like a `message.complete` claim, so a launch cannot
            // paint one chat's occupancy over another's.
            if let occupancy = usage.context, let sid = usage.conversationID {
                claimContextUsage(used: occupancy.used,
                                  max: occupancy.window ?? 0,
                                  session: sid,
                                  botID: botID)
            }
            return usage
        } catch {
            ClientLog.note("usage for \(botID) is not readable: \(error.localizedDescription)",
                           level: .info, category: "usage")
            return nil
        }
    }

    /// Set a bot's profile default model.
    ///
    /// The running conversation is left alone: the host applies the default to unpinned turns, and
    /// a session-level override (if the user ever set one) still wins. When the bot being changed is
    /// the one on screen, its chip is refreshed so the header stops showing the old model.
    @discardableResult
    public func configureModel(botID: String, model: String, provider: String,
                               confirm: Bool) async throws -> ProfileModelChange {
        _ = confirm
        // A bot's model is the `model` key in its binding, and `PATCH /v1/bots/{bot}` writes it.
        try await client.editBot(botID, persona: nil, model: model, driver: nil)
        // The roster is the authority the apps read for a bot's model, so the row is mirrored here:
        // the pill and the list show the new pin immediately.
        if let index = bots.firstIndex(where: { $0.id == botID }) {
            bots[index] = bots[index].withModel(model)
        }
        if botID == selectedBotID {
            modelLabel = model
            modelProvider = provider.isEmpty ? nil : provider
        }
        return .applied(model: model, provider: provider)
    }

    // MARK: Per-bot description

    /// Write a bot's human-readable description to the host, then mirror it locally so the list's
    /// subtitle changes immediately. The host stays the source of truth for the next `loadBots()`,
    /// which is also what makes the text sync to other devices.
    ///
    /// A harness bot's description **is** its binding's persona, and the host's own route is
    /// `PATCH /v1/bots/{bot}` (`HostRoute.botEdit`). `profiles.configure` is the engine's, and
    /// reaching for it here is the same mistake the Add bot sheet made: on a host with no engine it
    /// can only answer `not connected`, so an edit was offered and then refused.
    public func configureDescription(botID: String, description: String) async throws {
        try requireRemoteAction()
        let text = description.trimmingCharacters(in: .whitespacesAndNewlines)
        // The daemon calls it a persona and stores it in the bot's binding.
        try await client.editBot(botID, persona: text, model: nil, driver: nil)
        if let index = bots.firstIndex(where: { $0.id == botID }) {
            bots[index] = bots[index].withDescription(text)
        }
    }

    // MARK: Managing bots

    /// Bots the owner turned off. Published so a row can say "off" without asking the host per
    /// bot, and refreshed with the list.
    @Published public private(set) var disabledBots: Set<String> = []

    /// Refresh which bots are off. A bridge that predates the route answers empty, which reads as
    /// "nothing is off" — the same thing a host with no disabled bots says.
    public func refreshDisabledBots() async {
        if let names = try? await client.disabledBots() { disabledBots = names }
    }

    /// Create a bot and return the name it created.
    ///
    /// **The routing table decides.** `HostRoute.botCreate` is `.host`, and its route is
    /// `POST /v1/bots` — one binding and one home (`duned/src/bot_admin.rs`), answered with or
    /// without an engine, so a containerised host can make a bot from the app at all.
    /// `profiles.create` is the *engine's* route: it goes over the relay, and on a host with no
    /// engine that socket is never dialled — so the sheet used to sit under a red `not connected`
    /// and Create did nothing, which was the whole report.
    ///
    /// A host with no engine therefore takes the host route structurally (that is the answer
    /// `hostPath(for:)` gives it), and an engine host's `profiles.create` still falls back to the
    /// same route when the relay is down: the gate is whether the host answers, not whether a
    /// socket happens to be open.
    ///
    /// `description` is the host's `persona` (the binding is where a harness bot's persona lives), and
    /// `driver`/`model` are named only when the caller has a preference. Left nil, the host picks the
    /// first driver whose program it can actually execute — the app must not invent one.
    ///
    /// The face is the app's business, not the model's: the icon is a bridge-side preference keyed
    /// by bot id, so the caller stores it once it has the id — and a failure there only costs the
    /// default portrait.
    @discardableResult
    public func addBot(name: String, description: String, soul: String,
                       harness: String? = nil, model: String? = nil) async throws -> String {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedDescription = description.trimmingCharacters(in: .whitespacesAndNewlines)
        let slug = trimmedName.lowercased().replacingOccurrences(of: " ", with: "-")
        _ = soul
        return try await createBotOnHost(slug, persona: trimmedDescription,
                                         harness: harness, model: model)
    }

    /// `POST /v1/bots` through the client that owns the route, then make the answer visible.
    ///
    /// `client.createBot` is the seam the routing table names (`HostRoute.botCreate`): the bridge
    /// pointer posts the daemon's `NewBot` body with the device's access token and answers the bot's
    /// name, so no call site here composes a URL or a header. The row the app paints afterwards is
    /// the host's own roster row — one read in the same turn the sheet closes, so nothing the reader
    /// does can race it, and nothing is invented from the sheet's fields.
    private func createBotOnHost(_ name: String, persona: String, harness: String?,
                                 model: String?) async throws -> String {
        // Naming the harness explicitly is what the route asks for (`NewBot.harness`, with `driver`
        // as its alias), and `??`'s autoclosure cannot carry an `await`, so the fallback is spelled
        // out.
        let chosen: String?
        if let harness, !harness.isEmpty {
            chosen = harness
        } else {
            chosen = await firstInstalledDriver()
        }
        let created = try await client.createBot(name: name,
                                                 persona: persona.isEmpty ? nil : persona,
                                                 driver: chosen,
                                                 model: model)
        await adoptHostBot(id: created)
        return created
    }

    /// The driver a fresh bot will run: the first one the host can actually execute.
    ///
    /// Asked of the host (`GET /v1/providers` lists `installed` per driver) rather than
    /// assumed: naming a driver the host has not got is the 422 that used to greet a new bot. A host
    /// that cannot answer leaves it nil, and the daemon makes the same choice itself.
    private func firstInstalledDriver() async -> String? {
        guard let events = botEvents, let drivers = try? await events.providerCredentials() else {
            return nil
        }
        return drivers.first(where: { $0.installed })?.driver
    }

    /// Paint a bot the host just created, and open it.
    ///
    /// The route's answer is the bot's own name, and the row that goes on screen is the host's own
    /// roster row for it: one `GET /v1/bots` in the same turn the sheet closes, so the list draws
    /// what the host wrote instead of a second copy of the sheet's fields. Three writes, in this
    /// order and all of them published: the turn route (what a send consults), the roster and the
    /// list (what every other surface reads), and the selection. The open is a normal open — the
    /// conversation is empty because the bot is new, and the first prompt is the ordinary
    /// `POST /v1/bots/{bot}/messages`, so the stream is subscribed before anything can be sent.
    private func adoptHostBot(id: String) async {
        await loadBots()
        await selectBot(id)
        await openNow(id)
    }

    /// `POST /v1/bots/{profile}/ask` — one question to a bot, answered in the same turn.
    ///
    /// The desktop pet's door: it asks the bot directly rather than typing into the conversation
    /// that is open, so a pet's question never disturbs what is on screen. `from` names the surface,
    /// which is how the host's transcript shows where the question came from. A host timeout is an
    /// answer with no reply, not a failure.
    public func askBot(profile: String, question: String,
                       from: String = BotAsk.fromDesktopPet,
                       timeout: Double = BotAsk.defaultTimeout) async throws -> BotAnswer {
        try await client.ask(profile: profile, question: question, from: from, timeout: timeout)
    }

    /// One bot's SOUL.md and description, straight from the host.
    ///
    /// A harness bot's persona and model are its binding's, and there is no engine profile to
    /// describe: the answer is composed from the roster, so the settings surface shows what the bot
    /// actually runs instead of failing with the engine's absence.
    public func describeBot(_ profile: String) async throws -> ProfileDescription {
        // The roster row **is** the description here: `GET /v1/bots` carries the binding's name,
        // persona and model, and the settings sheet has already read it.
        guard let row = harnessRoster.first(where: { $0.id == profile }) else {
            throw BotEventsError.notHarnessBacked
        }
        return ProfileDescription(name: row.name,
                                  description: row.problem ?? "",
                                  soul: row.persona ?? "",
                                  model: row.model,
                                  provider: nil)
    }

    /// A bot's soul — the text it is told to be — read from the store that serves this bot.
    ///
    /// On a Dunebot host the soul **is** the persona: `binding.json`'s own field, which
    /// `harness::run_turn_with` reads on every turn (`duned/src/instructions.rs`). The app used to
    /// answer this from the roster row, which is the same field but a copy taken at the last
    /// `GET /v1/bots`; reading the instructions route means the editor opens with the host's text,
    /// not with what the list happened to hold. An engine-held bot still asks its profile.
    public func soul(for profile: BotID) async throws -> String {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.getInstructions(bot: profile).persona.text
    }

    /// Replace a bot's soul, through whichever route this host serves it on, and answer with the
    /// text the host now holds.
    ///
    /// The soul is the persona on a host with no engine, so the write is
    /// `PUT /v1/bots/{bot}/instructions` — what the bot reads on its **next** turn. The route's own
    /// answer is returned rather than the text that was sent: the editor draws what the host
    /// stored, which is the whole point of saving to a host. An engine bot keeps
    /// `profiles.configure`, whose soul field is its profile's prompt.
    @discardableResult
    public func saveSoul(_ text: String, for profile: BotID) async throws -> String {
        try requireRemoteAction()
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        let document = try await events.putInstructions(bot: profile, name: nil, text: text)
        // The roster row carries the persona and three surfaces draw it — the list, the settings
        // header and `describeBot`.
        await loadBots()
        return document.text
    }

    /// The Soul pane's fields for one bot: the persona and — on a host that keeps one — the `soul`
    /// document, each on the route that actually holds it.
    ///
    /// The two are **different stores** on a Dunebot host, which is why the pane draws two fields:
    ///
    /// * **Persona** is `binding.json`'s own field, written by `PUT /v1/bots/{bot}/instructions`
    ///   with no name — `saveSoul` below, which is also what the roster's persona comes from.
    /// * **Soul** is `bots/{bot}/harness/instructions/soul.md`, written by
    ///   `PUT /v1/bots/{bot}/instructions/soul` — `saveInstruction(name: "soul")`.
    ///
    /// An engine-held bot has neither store: its one document is its profile's prompt, on
    /// `profiles.configure`, so it gets the single "Soul" field the pane has always drawn.
    ///
    /// The titles, the sentences and the closures are decided here and nowhere else: a shell that
    /// had to wire them itself could wire the persona's text to the soul's route, and the pane would
    /// then say it saved one document while writing another.
    public func soulFields(for bot: BotID) async -> [SoulField] {
        var fields = [
            SoulField(
                id: "persona",
                title: "Persona",
                caption: "",
                empty: "Not written yet.",
                load: { try await self.soul(for: bot) },
                save: { try await self.saveSoul($0, for: bot) }),
            SoulField(
                id: "soul",
                title: "Soul",
                caption: "",
                empty: "Not written yet.",
                load: { try await self.instructionDocument(named: "soul", for: bot) },
                save: { text in
                    let document = try await self.saveInstruction(text, name: "soul", for: bot)
                    return document.text
                }),
        ]
        fields.append(contentsOf: await otherDocumentFields(for: bot))
        return fields
    }

    /// Every **other** document the bot reads, as a field of the same pane.
    ///
    /// The four documents the apps write have panes of their own — persona and `soul` above,
    /// `memory` and `user` in the Memory pane — and this returns the rest: a document somebody wrote
    /// into `bots/{bot}/harness/instructions/` by hand, which the old Skills sheet listed and which
    /// would otherwise have nowhere to be opened. It is not an error to have none, and a host that
    /// cannot be read here simply adds nothing: the two fixed fields still load, and each says its
    /// own failure.
    private func otherDocumentFields(for bot: BotID) async -> [SoulField] {
        guard let instructions = try? await instructions(for: bot) else { return [] }
        let claimed = Set([HostInstructions.requiredNames, [Self.memoryName, Self.userMemoryName]]
            .flatMap { $0 })
        return instructions.documents
            .filter { !claimed.contains($0.name) && !$0.isPersona }
            .map { document in
                SoulField(
                    id: document.name,
                    title: document.name,
                    caption: "",
                    empty: "Not written yet.",
                    load: { try await self.instructionDocument(named: document.name, for: bot) },
                    save: { text in
                        let saved = try await self.saveInstruction(text, name: document.name,
                                                                   for: bot)
                        return saved.text
                    })
            }
    }

    /// One named instruction document's text, with "no file yet" answered as the empty string
    /// rather than as a throw: a document nobody has written is the ordinary state of a new bot,
    /// and the pane's own `empty` sentence is the useful answer.
    private func instructionDocument(named name: String, for bot: BotID) async throws -> String {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        do {
            return try await events.getInstructions(bot: bot, name: name).text
        } catch let refusal as BotEventsError {
            guard case .hostRefused(let status, _) = refusal, status == 404 else { throw refusal }
            return ""
        }
    }

    /// Delete a bot on the host.
    ///
    /// A harness bot goes to the daemon's own `DELETE /v1/bots/{bot}` (which removes its home and its
    /// history); an engine profile keeps the bridge's archived delete. The choice is the bot's route,
    /// not a preference: on a host with no engine the engine route can only answer `not connected`.
    public func deleteBot(_ profile: String) async throws {
        try requireRemoteAction()
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        try await events.deleteHostBot(profile)
        harnessRoster.removeAll { $0.id == profile }
        bots.removeAll { $0.id == profile }
        hiddenBots.remove(profile)
        disabledBots.remove(profile)
        if selectedBotID == profile {
            // The pane cannot outlive the bot it was drawing: the list's own choice takes over.
            selectedBotID = Self.defaultBot(in: bots, hostName: hostName)?.id
            transcript = []
            transcriptOwner = nil
            selectedSessionID = nil
            setStreamed("")
            resetLiveReasoning()
            liveToolStore.clear()
            isStreaming = false
            modelLabel = nil
            modelProvider = nil
            await loadModelLabel()
        }
        await loadBots()
    }

    /// Turn a bot off (its schedules paused) or back on.
    public func setBotEnabled(_ profile: String, _ enabled: Bool) async throws {
        try requireRemoteAction()
        try await client.setBotEnabled(profile, enabled: enabled)
        await refreshDisabledBots()
    }

    /// This bot's routines, read from the host's scheduler rather than from a copy kept here: a
    /// list the app cached could say "every day at 3am" about a job that was paused last Tuesday.
    /// The approval mode in force on every bot profile. A fleet setting, not a per-bot one: the host
    /// stores it in each profile's config, and the bridge keeps the two ends in step.
    public func approvalSettings() async throws -> ApprovalSettings {
        try await client.approvalSettings()
    }

    public func setApprovalMode(_ mode: ApprovalMode) async throws -> ApprovalSettings {
        try requireRemoteAction()
        return try await client.setApprovalMode(mode)
    }

    /// The host's Settings → Chat switch: run every harness without thinking.
    ///
    /// Not a `@Published` preference: the host owns the answer, so the settings views read it when
    /// they appear and write it through, exactly as the approval mode is handled. A local copy
    /// would let one device show "off" while the host still thinks.
    public func reasoningDisabled() async throws -> Bool {
        try await client.reasoningDisabled()
    }

    public func setReasoningDisabled(_ disabled: Bool) async throws -> Bool {
        try requireRemoteAction()
        return try await client.setReasoningDisabled(disabled)
    }

    /// Settings → Voice: which provider hears and which speaks, and whether each has a key.
    ///
    /// Not a `@Published` copy either — the host owns the keys and the choice, so the pane reads it
    /// when it appears and writes through when the owner types.
    public func voiceSettings() async throws -> VoiceSettings {
        try await client.voiceSettings()
    }

    public func setVoiceSettings(keys: [String: String],
                                 clear: [String] = [],
                                 sttProvider: String? = nil,
                                 ttsProvider: String? = nil,
                                 ttsVoice: String? = nil) async throws -> VoiceSettings {
        try await client.setVoiceSettings(VoiceSettings.body(keys: keys,
                                                             clear: clear,
                                                             sttProvider: sttProvider,
                                                             ttsProvider: ttsProvider,
                                                             ttsVoice: ttsVoice))
    }

    /// The voices the active text-to-speech provider offers, for the picker under it.
    public func voiceOptions() async throws -> [VoiceOption] {
        try await client.voiceOptions()
    }


    /// The bot's effort level and aux/vision model, read from its own config on the host.
    public func modelSettings(for profile: String) async throws -> BotModelSettings {
        try await client.modelSettings(profile)
    }

    /// Change one or both of them. Only the fields given travel, so a save of the effort level cannot
    /// rewrite the vision model beside it.
    @discardableResult
    public func setModelSettings(for profile: String,
                                 effort: String? = nil,
                                 visionProvider: String? = nil,
                                 visionModel: String? = nil) async throws -> BotModelSettings {
        try await client.setModelSettings(profile, effort: effort,
                                          visionProvider: visionProvider, visionModel: visionModel)
    }

    // MARK: Routines — the host's own scheduler

    public func usesHostRoutines(_ bot: BotID? = nil) -> Bool { _ = bot; return true }

    /// This bot's routines, from `/v1/routines`.
    public func routines(for profile: String) async throws -> [BotRoutine] {
        try await client.routinesOnHost(profile)
    }

    /// Every bot's routines on this host, for the cross-bot Jobs hub.
    public func allRoutines() async throws -> [BotRoutine] {
        try await client.allRoutinesOnHost()
    }

    // MARK: More hub insights

    /// Messages the host is holding behind a running turn for this bot, in queue order.
    public var queuedEntries: [TranscriptEntry] {
        visibleTranscript.filter { $0.queued != nil }
            .sorted { ($0.queued ?? 0) < ($1.queued ?? 0) }
    }

    /// Choose which queued row an explicit "copy as new message" uses, with draft replacement
    /// confirmed by the screen. The model never writes the draft automatically for a failed edit.
    public func consumeQueuedEditedText() -> String? {
        let text = queuedEditedText
        queuedEditedText = nil
        return text
    }

    public func clearQueueActionFailure() {
        queueActionFailure = nil
        lastQueueTarget = nil
        lastQueueKind = nil
    }

    private func queueTarget(for entry: TranscriptEntry) -> QueueTarget? {
        guard entry.queued != nil, let bot = selectedBotID, let row = entry.rowID,
              let session = selectedSessionID else { return nil }
        return QueueTarget(bot: bot, row: row, entryID: entry.id, text: entry.text,
                           session: session, cacheGeneration: cacheGeneration, botEpoch: botEpoch,
                           openGeneration: openGeneration, navigationEpoch: navigationEpoch)
    }

    private func queueTargetIsCurrent(_ target: QueueTarget) -> Bool {
        cacheGeneration == target.cacheGeneration && botEpoch == target.botEpoch
            && selectedBotID == target.bot
    }

    /// Central gate for remote mutations that can throw. The UI disables controls too, but a
    /// programmatic call must still be refused when the host is not authenticated/ready.
    private func requireRemoteAction() throws {
        guard canPerformRemoteActions else {
            throw RemoteActionUnavailable(remoteActionBlockReason ?? "This action needs an authenticated host connection.")
        }
    }

    private func queueTargetIsViewing(_ target: QueueTarget) -> Bool {
        queueTargetIsCurrent(target) && selectedSessionID == target.session
            && openGeneration == target.openGeneration && navigationEpoch == target.navigationEpoch
    }

    private static func queueElapsedMS(since start: ContinuousClock.Instant) -> Int {
        let d = start.duration(to: .now)
        return Int(d.components.seconds * 1000 + d.components.attoseconds / 1_000_000_000_000_000)
    }

    private func beginQueueOperation(kind: QueueActionKind, target: QueueTarget) -> UUID? {
        guard queueOperationInFlight == nil else { return nil }
        // Edit removes the host row. Declining a later draft replacement cannot undo it.
        if kind == .edit, !draft.isEmpty, draft != target.text {
            publishQueueFailure(kind, target: target,
                                message: "Send or clear your draft before editing a queued message.",
                                detail: nil, retryLabel: "Retry edit", canRefresh: false, copyText: nil)
            return nil
        }
        return claimQueueOperation(kind: kind, target: target)
    }

    // Refresh applies a transcript snapshot, so it must exclude mutations too.
    // It never deletes a row and does not need the edit draft check.
    private func claimQueueOperation(kind: QueueActionKind, target: QueueTarget) -> UUID? {
        guard queueOperationInFlight == nil else { return nil }
        let token = UUID()
        queueOperationInFlight = QueueOperationInFlight(kind: kind, row: target.row,
                                                        entryID: target.entryID, token: token)
        queueActionFailure = nil
        return token
    }

    private func endQueueOperation(token: UUID) {
        if queueOperationInFlight?.token == token { queueOperationInFlight = nil }
    }

    private func publishQueueFailure(_ kind: QueueActionKind, target: QueueTarget,
                                     message: String, detail: String?, retryLabel: String?,
                                     canRefresh: Bool, copyText: String?) {
        guard queueTargetIsViewing(target) else { return }
        queueActionFailure = QueueActionFailure(kind: kind, message: message, detail: detail,
                                                retryLabel: retryLabel, canRefresh: canRefresh,
                                                copyText: copyText)
        lastQueueTarget = target
        lastQueueKind = kind
    }

    private func offlineQueueFailure(_ kind: QueueActionKind, target: QueueTarget) {
        publishQueueFailure(kind, target: target,
                            message: remoteActionBlockReason ?? "You're offline — queued messages can't be changed until the host reconnects.",
                            detail: nil, retryLabel: nil, canRefresh: false, copyText: nil)
    }

    /// Edit a waiting message through a safe remove-then-draft transaction. The composer is not
    /// touched until the host has definitively removed the queued row; on conflict/404 the local
    /// row and draft stay intact and the typed failure bar offers Refresh queue / explicit copy.
    public func editQueuedMessage(_ entry: TranscriptEntry) async {
        guard let target = queueTarget(for: entry) else { return }
        guard canPerformRemoteActions else { offlineQueueFailure(.edit, target: target); return }
        guard beginQueueOperation(kind: .edit, target: target) != nil else { return }
        guard let token = queueOperationInFlight?.token else { return }
        defer { endQueueOperation(token: token) }
        let started = ContinuousClock.now
        do {
            try await client.deleteQueuedMessage(bot: target.bot, row: target.row)
            guard queueTargetIsViewing(target) else {
                ClientLog.note("queue edit token \(token.uuidString.prefix(8)) finished after route changed; result ignored",
                               level: .info, category: "queue")
                return
            }
            transcript.removeAll { $0.rowID == target.row }
            queueActionFailure = nil
            lastQueueTarget = nil
            lastQueueKind = nil
            queuedEditedText = target.text
            ClientLog.note("queue edit row \(target.row) bot \(target.bot) outcome removed \(Self.queueElapsedMS(since: started))ms token \(token.uuidString.prefix(8))",
                           level: .info, category: "queue")
        } catch {
            await handleQueueFailure(kind: .edit, target: target, error: error,
                                     token: token, started: started)
        }
    }

    /// Delete a waiting message. Only an acknowledged deletion (or an authoritative reconciled
    /// absence) removes the local row; a 409 is reconciled rather than assumed to mean anything.
    public func cancelQueued(_ entry: TranscriptEntry) async {
        guard let target = queueTarget(for: entry) else { return }
        guard canPerformRemoteActions else { offlineQueueFailure(.delete, target: target); return }
        guard beginQueueOperation(kind: .delete, target: target) != nil else { return }
        guard let token = queueOperationInFlight?.token else { return }
        defer { endQueueOperation(token: token) }
        let started = ContinuousClock.now
        do {
            try await client.deleteQueuedMessage(bot: target.bot, row: target.row)
            guard queueTargetIsViewing(target) else {
                ClientLog.note("queue delete token \(token.uuidString.prefix(8)) finished after route changed; result ignored",
                               level: .info, category: "queue")
                return
            }
            transcript.removeAll { $0.rowID == target.row }
            queueActionFailure = nil
            lastQueueTarget = nil
            lastQueueKind = nil
            ClientLog.note("queue delete row \(target.row) bot \(target.bot) outcome removed \(Self.queueElapsedMS(since: started))ms token \(token.uuidString.prefix(8))",
                           level: .info, category: "queue")
        } catch {
            await handleQueueFailure(kind: .delete, target: target, error: error,
                                     token: token, started: started)
        }
    }

    /// Promote a waiting message and stop the running turn so it fires next. Never promotes twice
    /// from one tap: duplicate taps coalesce on `queueOperationInFlight` and this row is only
    /// removed/refreshed from authoritative state.
    public func sendQueuedNow(_ entry: TranscriptEntry) async {
        guard let target = queueTarget(for: entry) else { return }
        guard canPerformRemoteActions else { offlineQueueFailure(.promote, target: target); return }
        guard beginQueueOperation(kind: .promote, target: target) != nil else { return }
        guard let token = queueOperationInFlight?.token else { return }
        defer { endQueueOperation(token: token) }
        let started = ContinuousClock.now
        do {
            try await client.sendQueuedMessageNow(bot: target.bot, row: target.row)
            guard queueTargetIsViewing(target) else {
                ClientLog.note("queue promote token \(token.uuidString.prefix(8)) finished after route changed; result ignored",
                               level: .info, category: "queue")
                return
            }
            announceNote("Sending that message next…")
            ClientLog.note("queue promote row \(target.row) bot \(target.bot) outcome accepted \(Self.queueElapsedMS(since: started))ms token \(token.uuidString.prefix(8))",
                           level: .info, category: "queue")
            _ = await reconcileQueue(after: target)
            if queueActionFailure == nil { queueActionFailure = nil }
        } catch {
            await handleQueueFailure(kind: .promote, target: target, error: error,
                                     token: token, started: started)
        }
    }

    /// Re-run only the safe operation this typed failure names (edit/delete after an authoritative
    /// still-queued check, or a promote whose row is still queued). Never sends the composer draft.
    public func retryQueueAction() async {
        guard let failure = queueActionFailure, failure.canRetry,
              let target = lastQueueTarget, let kind = lastQueueKind,
              kind == failure.kind else { return }
        queueActionFailure = nil
        guard queueTargetIsViewing(target), selectedSessionID == target.session,
              transcript.contains(where: { ($0.rowID == target.row || $0.id == target.entryID) && $0.queued != nil })
        else {
            if queueTargetIsViewing(target) {
                ClientLog.note("queue retry \(kind.rawValue) ignored: row \(target.row) is no longer queued in this session",
                               level: .info, category: "queue")
            }
            return
        }
        guard canPerformRemoteActions else {
            offlineQueueFailure(kind, target: target)
            return
        }
        guard beginQueueOperation(kind: kind, target: target) != nil else { return }
        guard let token = queueOperationInFlight?.token else { return }
        defer { endQueueOperation(token: token) }
        let started = ContinuousClock.now
        do {
            if kind == .promote {
                try await client.sendQueuedMessageNow(bot: target.bot, row: target.row)
                guard queueTargetIsViewing(target) else { return }
                announceNote("Sending that message next…")
                _ = await reconcileQueue(after: target)
            } else {
                try await client.deleteQueuedMessage(bot: target.bot, row: target.row)
                guard queueTargetIsViewing(target) else { return }
                transcript.removeAll { $0.rowID == target.row }
                queueActionFailure = nil
                lastQueueTarget = nil
                lastQueueKind = nil
                if kind == .edit { queuedEditedText = target.text }
            }
            ClientLog.note("queue retry \(kind.rawValue) row \(target.row) outcome ok \(Self.queueElapsedMS(since: started))ms token \(token.uuidString.prefix(8))",
                           level: .info, category: "queue")
        } catch {
            await handleQueueFailure(kind: kind, target: target, error: error,
                                     token: token, started: started)
        }
    }

    /// Refresh the queue authoritatively from the host for the failed operation's captured scope.
    public func refreshQueueAction() async {
        guard let failure = queueActionFailure, failure.canRefresh,
              let target = lastQueueTarget, let kind = lastQueueKind,
              kind == failure.kind else { return }
        guard queueTargetIsViewing(target) else { return }
        guard let token = claimQueueOperation(kind: kind, target: target) else { return }
        defer { endQueueOperation(token: token) }
        let outcome = await reconcileQueue(after: target)
        publishQueueOutcome(kind: kind, target: target, outcome: outcome,
                            status: nil, sentence: failure.detail,
                            token: token, started: nil)
    }

    private func reconcileQueue(after target: QueueTarget) async -> QueueReconcileOutcome {
        guard queueTargetIsViewing(target) else { return .stale }
        let reader = queueTranscriptReader
        guard reader != nil || botEvents != nil else { return .failed }
        do {
            let limit = max(Self.harnessTranscriptPage, transcript.count + 20)
            let page: HarnessTranscript
            if let reader {
                page = try await reader(target.bot, limit)
            } else if let events = botEvents {
                page = try await events.transcript(bot: target.bot, limit: limit)
            } else {
                return .failed
            }
            guard queueTargetIsViewing(target) else { return .stale }
            applyQueueReconcilePage(page, target: target)
            guard let row = page.rows.first(where: { $0.id == target.row }) else {
                // Absence from a *limited* page is not authority that the row vanished. Only a
                // page that reaches the start (or covers the full total) may report gone; otherwise
                // the state is unknown and the readable row stands.
                let coversAll = page.cursor == nil || page.total <= page.rows.count
                guard coversAll else { return .unknown }
                transcript.removeAll { $0.rowID == target.row || $0.id == target.entryID }
                return .gone
            }
            return row.queued == nil ? .promoted : .stillQueued
        } catch {
            // A late failure from an old scope must not mutate auth or the current pane.
            guard queueTargetIsViewing(target) else {
                ClientLog.note("queue reconcile token for bot \(target.bot) row \(target.row) ignored: route changed",
                               level: .info, category: "queue")
                return .stale
            }
            if Self.isAuthenticationRefusal(error) { hostAuthorization = .authRequired }
            ClientLog.note("queue reconcile failed for bot \(target.bot) row \(target.row): status \(Self.hostStatus(of: error).map(String.init) ?? "none")",
                           level: .warning, category: "queue")
            return .failed
        }
    }

    private func applyQueueReconcilePage(_ page: HarnessTranscript, target: QueueTarget) {
        let rows = page.rows.compactMap(Self.harnessEntry)
        let hostIDs = Set(rows.map(\.id))
        let hostRowIDs = Set(page.rows.map(\.id))
        let said = Set(rows.filter { $0.role == .assistant }
            .map { $0.text.trimmingCharacters(in: .whitespacesAndNewlines) })
        let pending = transcript.filter { entry in
            guard !hostIDs.contains(entry.id) else { return false }
            // A local row for the same host row id (e.g. a freshly queued message whose wire
            // projection has a different presentation id) is the same message, not a second one.
            if let rowID = entry.rowID, hostRowIDs.contains(rowID) { return false }
            guard entry.role == .assistant else { return true }
            return !said.contains(entry.text.trimmingCharacters(in: .whitespacesAndNewlines))
        }
        transcript = rows + pending
        transcriptOwner = target.bot
        historyTotal = max(page.total, rows.count)
        earlierCursor = page.cursor.map { Int($0) }
        if let newest = page.rows.last?.at { transcriptHostStamp[target.bot] = newest }
        cacheTranscriptSoon(selectedSessionID)
    }

    private func handleQueueFailure(kind: QueueActionKind, target: QueueTarget, error: Error,
                                    token: UUID, started: ContinuousClock.Instant) async {
        guard queueTargetIsViewing(target) else {
            ClientLog.note("queue \(kind.rawValue) token \(token.uuidString.prefix(8)) failure ignored: route changed",
                           level: .info, category: "queue")
            return
        }
        let status = Self.hostStatus(of: error)
        let sentence = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
        let elapsed = Self.queueElapsedMS(since: started)
        if Self.isAuthenticationRefusal(error) {
            hostAuthorization = .authRequired
        }
        let conflictOrAmbig = status == 409 || status == 404 || status == nil
        if conflictOrAmbig {
            let outcome = await reconcileQueue(after: target)
            publishQueueOutcome(kind: kind, target: target, outcome: outcome,
                                status: status, sentence: sentence, token: token, started: started)
            return
        }
        let message: String
        switch kind {
        case .edit, .delete: message = "Could not remove that queued message."
        case .promote: message = "Could not send that message now."
        }
        publishQueueFailure(kind, target: target, message: message, detail: sentence,
                            retryLabel: nil, canRefresh: status == 500, copyText: nil)
        ClientLog.note("queue \(kind.rawValue) row \(target.row) outcome refused status \(status.map(String.init) ?? "none") \(elapsed)ms token \(token.uuidString.prefix(8))",
                       level: .warning, category: "queue")
    }

    private func publishQueueOutcome(kind: QueueActionKind, target: QueueTarget,
                                     outcome: QueueReconcileOutcome, status: Int?,
                                     sentence: String?, token: UUID?, started: ContinuousClock.Instant?) {
        guard queueTargetIsViewing(target) else {
            ClientLog.note("queue \(kind.rawValue) reconcile for bot \(target.bot) ignored: route changed",
                           level: .info, category: "queue")
            return
        }
        let elapsed = started.map { Self.queueElapsedMS(since: $0) } ?? 0
        let tokenText = token.map { "\($0.uuidString.prefix(8))" } ?? "-"
        switch outcome {
        case .stale:
            ClientLog.note("queue \(kind.rawValue) reconcile token \(tokenText) stale scope; no UI change",
                           level: .info, category: "queue")
            return
        case .unknown:
            publishQueueFailure(kind, target: target,
                                message: "Could not confirm whether that queued message changed — the transcript page did not include it.",
                                detail: sentence, retryLabel: nil, canRefresh: true, copyText: nil)
        case .failed:
            let message: String
            switch kind {
            case .edit, .delete: message = "Could not confirm whether that queued message changed — \(hostName) could not be reached."
            case .promote: message = "Could not confirm whether that message is now sending — \(hostName) could not be reached."
            }
            publishQueueFailure(kind, target: target, message: message, detail: sentence,
                                retryLabel: nil, canRefresh: true, copyText: nil)
        case .stillQueued:
            if kind == .promote {
                publishQueueFailure(kind, target: target,
                                    message: "That message is still queued — the host refused to send it now.",
                                    detail: sentence, retryLabel: "Try send now again",
                                    canRefresh: true, copyText: nil)
            } else {
                publishQueueFailure(kind, target: target,
                                    message: "Could not remove that queued message — it is still queued.",
                                    detail: sentence, retryLabel: "Retry removal",
                                    canRefresh: true, copyText: nil)
            }
        case .promoted:
            if kind == .promote {
                queueActionFailure = nil
                lastQueueTarget = nil
                lastQueueKind = nil
                announceNote("Sending that message next…")
            } else if kind == .edit {
                publishQueueFailure(kind, target: target,
                                    message: "This message is no longer queued.",
                                    detail: sentence ?? "It reached the host before it could be removed; you can copy your text as a new message.",
                                    retryLabel: nil, canRefresh: true, copyText: target.text)
            } else {
                publishQueueFailure(kind, target: target,
                                    message: "That message is no longer queued.",
                                    detail: sentence ?? "It was sent to the model before it could be removed.",
                                    retryLabel: nil, canRefresh: true, copyText: nil)
            }
        case .gone:
            if kind == .delete {
                queueActionFailure = nil
                lastQueueTarget = nil
                lastQueueKind = nil
                announceNote("That queued message was already removed.")
            } else {
                publishQueueFailure(kind, target: target,
                                    message: "This message is no longer queued.",
                                    detail: sentence ?? "It was removed or sent elsewhere.",
                                    retryLabel: nil, canRefresh: true,
                                    copyText: kind == .edit ? target.text : nil)
            }
        }
        ClientLog.note("queue \(kind.rawValue) row \(target.row) bot \(target.bot) outcome \(outcome.rawValue) status \(status.map(String.init) ?? "none") \(elapsed)ms token \(tokenText)",
                       level: outcome == .stillQueued || outcome == .failed ? .warning : .info, category: "queue")
    }

    public func hostUsageSummary() async throws -> HostUsageSummary {
        try await client.hostUsageSummary()
    }

    public func hostStatusReport() async throws -> HostStatusReport {
        try await client.hostStatusReport()
    }

    public func tasksOnHost() async throws -> [HostTask] { try await client.tasksOnHost() }
    public func addTask(_ title: String, bot: String? = nil) async throws -> HostTask {
        try requireRemoteAction()
        return try await client.addTaskOnHost(title: title, bot: bot)
    }
    public func setTaskDone(_ id: String, done: Bool) async throws {
        try requireRemoteAction()
        try await client.updateTaskOnHost(id: id, done: done)
    }
    public func deleteTask(_ id: String) async throws {
        try requireRemoteAction()
        try await client.deleteTaskOnHost(id: id)
    }
    public func artifactsOnHost() async throws -> [HostArtifact] { try await client.artifactsOnHost() }

    /// Create a routine from the New Routine form.
    public func createRoutine(_ draft: RoutineDraft, for profile: String) async throws -> BotRoutine {
        try requireRemoteAction()
        return try await client.createRoutineOnHost(profile, draft: draft)
    }

    /// Pause one routine, or put it back on its schedule.
    public func setRoutinePaused(_ jobID: String, paused: Bool, for profile: String) async throws {
        try requireRemoteAction()
        try await client.setRoutinePausedOnHost(profile, jobID: jobID, paused: paused)
    }

    /// Remove a routine from the host's store.
    public func deleteRoutine(_ id: String, for profile: String) async throws {
        try requireRemoteAction()
        try await client.deleteRoutine(profile, id: id)
    }

    /// Fire a routine now.
    public func runRoutineNow(_ id: String, for profile: String) async throws {
        try requireRemoteAction()
        try await client.runRoutine(profile, id: id)
    }

    /// What this bot carries into every turn, read fresh: memory is rewritten by the agent whenever
    /// it learns something, so a cached copy would be a copy of what it knew last week.
    ///
    /// On a Dunebot host "memory" is the **`memory` instruction document** — one named document of
    /// `GET /v1/bots/{bot}/instructions`, replayed into every turn's context. The bridge's own
    /// `/v1/bots/{bot}/memory` is a different store with a stricter name rule, and on this host it
    /// answered `422` for the names the pane shows while the bot's real text sat in its documents.
    /// The pane's second row is the `user` document, whose absence is an ordinary empty state.
    public func memory(for profile: BotID) async throws -> BotMemory {
        let instructions = try await hostInstructions(for: profile)
        return BotMemory(memory: Self.memoryDocument(named: Self.memoryName,
                                                    in: instructions),
                         user: Self.memoryDocument(named: Self.userMemoryName,
                                                   in: instructions))
    }

    /// One memory document, read fresh as the editor opens.
    public func memoryDocument(named name: String, for profile: BotID) async throws -> BotMemoryDocument {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        do {
            let document = try await events.getInstructions(bot: profile, name: name)
            return Self.memoryDocument(document, named: name)
        } catch let refusal as BotEventsError {
            // A document nobody has written yet is a `404`, which is the ordinary state of a new
            // bot: the editor opens empty and the first save creates it.
            guard case .hostRefused(let status, _) = refusal, status == 404 else { throw refusal }
            return Self.emptyMemoryDocument(named: name)
        }
    }

    /// Write one memory document back.
    public func saveMemoryDocument(_ text: String, named name: String,
                                   for profile: BotID) async throws -> BotMemoryDocument {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        let saved = try await events.putInstructions(bot: profile, name: name, text: text)
        return Self.memoryDocument(saved, named: name)
    }

    // MARK: A bot's memory, as the host's instruction documents

    /// The document a Dunebot host keeps a bot's memory in, and the one beside it for what the bot
    /// knows about its owner. Slugs, because that is what the route stores and what its editor
    /// sends back — the `.md` the pane prints is the file's name, not a second name for the route.
    public static let memoryName = "memory"
    public static let userMemoryName = "user"

    /// The instructions resource for a bot the host serves, or the table's refusal.
    private func hostInstructions(for bot: BotID) async throws -> HostInstructions {
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.getInstructions(bot: bot)
    }

    /// One instruction document as the memory pane's own shape.
    ///
    /// The name is the document's slug — what a save sends back — and the label is the pane's
    /// sentence: the host labels a document with its own name, which would print twice in a row
    /// that already shows the name in monospace.
    private static func memoryDocument(_ document: HostInstructionDocument,
                                       named name: String) -> BotMemoryDocument {
        BotMemoryDocument(name: name,
                          label: memoryLabel(for: name),
                          text: document.text,
                          chars: document.chars,
                          bytes: document.bytes,
                          limit: document.limit,
                          present: document.present,
                          modifiedAt: document.modifiedAt,
                          error: document.error)
    }

    /// One instruction document the host has and this list does not: not written yet.
    ///
    /// The ceiling is the route's own (`MAX_DOCUMENT_BYTES` in `duned/src/instructions.rs`), so the
    /// footer shows the budget a save will actually be held to instead of no number at all.
    private static func emptyMemoryDocument(named name: String) -> BotMemoryDocument {
        BotMemoryDocument(name: name,
                          label: memoryLabel(for: name),
                          text: "",
                          chars: 0,
                          bytes: 0,
                          limit: MemoryBudget.instructionMaxBytes,
                          present: false)
    }

    private static func memoryLabel(for name: String) -> String {
        switch name {
        case "memory": return "What it noted for itself"
        case "user": return "What it knows about you"
        default: return name
        }
    }

    /// The document with `name`'s text out of an instructions list, or the empty document that
    /// stands for "not written yet". Never a third store: a row this host does not have is a row
    /// whose first save creates it.
    private static func memoryDocument(named name: String,
                                       in instructions: HostInstructions) -> BotMemoryDocument {
        guard let document = instructions.documents.first(where: { $0.name == name }) else {
            return emptyMemoryDocument(named: name)
        }
        return memoryDocument(document, named: name)
    }

    /// Where this device's banners go while the app is shut.
    ///
    /// Registering is the whole of the setup: the URL is the Bark app's own push address, and the
    /// host keeps it per device. No Apple account, no key — see the bridge's `push.py` for why.
    public func registerPushRelay(_ url: String) async throws {
        try await client.registerPushRelay(url)
    }

    /// Tell the host which bot this device is reading, so its replies are not announced to it.
    public func reportPresence(bot: String?) async {
        try? await client.reportPresence(bot: bot)
    }

    /// One banner right now, from the Settings screen's own button.
    public func sendTestPush() async throws {
        try await client.sendTestPush()
    }

    /// Hand the host each bot's face, so a banner carries the portrait the roster shows.
    ///
    /// Rendering lives in the UI (`PushIcon`), so the model takes a closure rather than importing a
    /// view layer it must not depend on. Unchanged faces cost one request and no write: the hash is
    /// kept here and the host compares it to what it already has.
    public func syncPushIcons(render: @MainActor (String) -> Data?) async {
        for bot in bots {
            guard let data = render(bot.id) else { continue }
            let digest = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
            if pushIconDigests[bot.id] == digest { continue }
            do {
                try await client.uploadPushIcon(bot: bot.id, png: data, sha256: digest)
                pushIconDigests[bot.id] = digest
            } catch {
                // A banner with no image is a smaller loss than a banner that is late: try again on
                // the next launch, say nothing.
                continue
            }
        }
    }

    /// What this device last sent, per bot, so an unchanged face is not re-uploaded every launch.
    private var pushIconDigests: [String: String] {
        get { Self.defaults.dictionary(forKey: "dunebot.pushIconDigests") as? [String: String] ?? [:] }
        set { Self.defaults.set(newValue, forKey: "dunebot.pushIconDigests") }
    }

    /// This bot's own note, read from the host — the same file on every device.
    public func notes(for profile: String) async throws -> BotNotes {
        try await client.notes(profile)
    }

    /// Write the note back. The host holds one file per bot, so this is what the phone and the Mac
    /// both read afterwards: there is no local copy to drift.
    @discardableResult
    public func saveNotes(_ text: String, for profile: String) async throws -> BotNotes {
        try await client.saveNotes(text, for: profile)
    }

    // MARK: Group chats

    /// Group chats, kept here rather than in a sheet's `@State`: a room is host state that outlives
    /// any window, so the list survives a closed sheet, a relaunch and the other device.
    @Published public private(set) var rooms: [RoomSummary] = []
    /// Canonical scope string (origin+account, or hostName in tests) for per-scope local room state.
    public var cacheScopeKey: String { storageScope }

    /// How many bot messages each room has that this device has not read yet.
    ///
    /// Rooms get the same promise a bot's row makes: a count of what is waiting, computed from the
    /// host's own log rather than from a socket the app is not holding.
    @Published public private(set) var roomUnreadCounts: [String: Int] = [:]

    /// The high-water `seq` each room was read to, by this device, persisted per scope.
    private var roomReadSeq: [String: Int] = [:]
    /// Per-room revision bumped whenever read state changes locally; an in-flight unread query
    /// with an older revision is discarded instead of overwriting a cleared/newer state.
    private var roomUnreadRevision: [String: Int] = [:]
    /// Monotonic per-room read-request order; an older unread count never replaces a newer one.
    private var roomUnreadRequest: [String: Int] = [:]
    /// The delivered seq the current unread count covers; a stale/lower read mark cannot clear it.
    private var roomCountedSeq: [String: Int] = [:]
    /// Last room sequence already considered for a completion notification (per scope, in memory).
    private var roomNotifiedSeq: [String: Int] = [:]
    /// Coalesces room list refreshes and fences late responses after a host-scope switch.
    private var roomListGeneration = 0

    private var roomReadKey: String { "dunebot.roomRead.\(storageScope)" }

    private func loadRoomReadSeq() {
        roomReadSeq = (Self.defaults.dictionary(forKey: roomReadKey) as? [String: Int]) ?? [:]
    }

    private func saveRoomReadSeq() {
        Self.defaults.set(roomReadSeq, forKey: roomReadKey)
    }

    /// What the room's badge shows. Zero draws nothing, the same rule the bot badge follows.
    public func roomUnreadCount(_ roomID: String) -> Int { roomUnreadCounts[roomID] ?? 0 }

    public func hasUnreadRoom(_ roomID: String) -> Bool { roomUnreadCount(roomID) > 0 }

    /// Everything waiting in chats that are **not** the one on screen.
    ///
    /// This is what the back button's bubble counts: a bot's chat can be quiet while four other
    /// chats are not, and leaving that fact behind on the list is why answering one bot felt like
    /// starting over. A room's unread counts too — it is a chat with bots in it.
    public func unreadElsewhere(excludingBot botID: String?) -> Int {
        var total = 0
        for (id, count) in unreadCounts where id != botID { total += count }
        for count in roomUnreadCounts.values { total += count }
        return total
    }

    /// Mark a room read up to `seq`. Opening/loading calls this with the *delivered* seq only,
    /// never a global high-water mark that may be ahead of what this device actually loaded.
    public func markRoomRead(_ roomID: String, seq: Int) {
        guard !roomID.isEmpty else { return }
        let mark = max(seq, 0)
        // Zero is a real baseline: storing it lets the first reply after an empty room badge.
        if roomReadSeq[roomID] == nil || mark > roomReadSeq[roomID]! {
            roomReadSeq[roomID] = mark
            saveRoomReadSeq()
        }
        let covered = roomCountedSeq[roomID] ?? 0
        if roomUnreadCounts[roomID] != nil, mark >= covered {
            roomUnreadCounts[roomID] = nil
            roomCountedSeq[roomID] = nil
        }
        clearDeliveredReplyAlerts(for: "room:\(roomID)")
        roomUnreadRevision[roomID, default: 0] &+= 1
        roomUnreadRequest[roomID, default: 0] &+= 1
    }

    public func markRoomRead(_ room: RoomSummary) {
        // Summary-only read is used by explicit mark-all, not by opening a room before load.
        markRoomRead(room.id, seq: room.latestSeq ?? 0)
    }

    /// Hydrate the cached group roster for this scope before/while the network answers.
    public func hydrateCachedRooms() async {
        let cache = diskCache
        let generation = cacheGeneration
        guard let cached = await cache.rooms() else { return }
        guard cache === diskCache, generation == cacheGeneration, rooms.isEmpty else { return }
        rooms = cached
    }

    /// Count what the bots said in each room after this device's mark.
    ///
    /// Drains pages with the *delivered* cursor, associates counts with the revision and scope that
    /// produced them, and never lets a delayed answer overwrite a room that was read or changed in
    /// the meantime. System notices are not replies and are not counted.
    public func refreshRoomUnread(in list: [RoomSummary]) async {
        let scope = storageScope
        let cacheGenerationAtStart = cacheGeneration
        let known = Set(list.map(\.id))
        roomUnreadCounts = roomUnreadCounts.filter { known.contains($0.key) }
        roomCountedSeq = roomCountedSeq.filter { known.contains($0.key) }

        roomsLoop: for room in list {
            if Task.isCancelled { return }
            let latest = room.latestSeq ?? 0
            guard let mark = roomReadSeq[room.id] else {
                markRoomRead(room.id, seq: latest)
                continue
            }
            guard latest > mark else {
                if let counted = roomCountedSeq[room.id], counted > mark {
                    // A newer count covers events past this stale summary; keep it until read.
                    continue
                }
                if roomUnreadCounts[room.id] != nil {
                    roomUnreadCounts[room.id] = nil
                    roomCountedSeq[room.id] = nil
                }
                continue
            }
            let revisionAtStart = roomUnreadRevision[room.id] ?? 0
            roomUnreadRequest[room.id, default: 0] &+= 1
            let unreadRequest = roomUnreadRequest[room.id]!
            do {
                var cursor = mark
                var fresh = 0
                var delivered = mark
                var pages = 0
                var latestBot: RoomMessage?
                while pages < 60, !Task.isCancelled {
                    let page = try await client.roomPage(room.id, since: cursor, before: nil, limit: 200)
                    guard scope == storageScope, cacheGenerationAtStart == cacheGeneration else { return }
                    if (roomUnreadRevision[room.id] ?? 0) != revisionAtStart
                        || (roomUnreadRequest[room.id] ?? 0) != unreadRequest { continue roomsLoop }
                    let sorted = page.messages.filter { $0.seq > cursor }.sorted { $0.seq < $1.seq }
                    if sorted.isEmpty {
                        if page.latestSeq > cursor {
                            // Do not skip an unseen range; keep the last valid state.
                            return
                        }
                        break
                    }
                    if cursor > 0, sorted.first!.seq > cursor + 1 {
                        // A gap before this page is not ours to skip.
                        return
                    }
                    fresh += sorted.filter { $0.isBot }.count
                    if let botReply = sorted.last(where: { $0.isBot && !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }) {
                        latestBot = botReply
                    }
                    delivered = sorted.last!.seq
                    cursor = delivered
                    pages += 1
                    if page.latestSeq <= delivered { break }
                }
                guard scope == storageScope, cacheGenerationAtStart == cacheGeneration else { return }
                if (roomUnreadRevision[room.id] ?? 0) != revisionAtStart
                    || (roomUnreadRequest[room.id] ?? 0) != unreadRequest { continue roomsLoop }
                if fresh > 0 {
                    roomUnreadCounts[room.id] = fresh
                    roomCountedSeq[room.id] = delivered
                    if delivered > (roomNotifiedSeq[room.id] ?? mark), let reply = latestBot {
                        roomNotifiedSeq[room.id] = delivered
                        raiseRoomReplyNotification(roomID: room.id,
                                                   roomName: room.name,
                                                   speaker: reply.speaker,
                                                   rawBody: reply.text,
                                                   at: reply.at ?? Date(),
                                                   eventID: "room:\(room.id):\(reply.eventID)")
                    }
                } else if delivered > (roomReadSeq[room.id] ?? mark) {
                    // Only the owner spoke / system notices: advance covered cursor without badge.
                    markRoomRead(room.id, seq: delivered)
                }
            } catch {
                ClientLog.note("room \(room.id): unread read failed: \(error.localizedDescription)",
                               level: .warning, category: "rooms")
            }
        }
    }

    @Published public var activeRoom: RoomSummary?

    @Published public private(set) var refreshTick = 0

    public func requestRefresh() { refreshTick += 1 }

    /// Show a room in the conversation pane. Opening itself does NOT mark the summary's latest seq
    /// read: only delivered rows confirmed by the room view advance the frontier.
    public func openRoom(_ room: RoomSummary) {
        activeRoom = room
    }

    public func closeRoom() {
        activeRoom = nil
    }

    /// Re-read the host's room list, cache it, and refresh unread counts. Late answers from an old
    /// scope/generation are dropped.
    public func refreshRooms() async {
        let scope = storageScope
        let generation = cacheGeneration
        let cache = diskCache
        roomListGeneration &+= 1
        let listGeneration = roomListGeneration
        do {
            let list = try await client.rooms()
            guard scope == storageScope, generation == cacheGeneration,
                  listGeneration == roomListGeneration else { return }
            rooms = list
            await cache.storeRooms(list)
            guard scope == storageScope, generation == cacheGeneration,
                  listGeneration == roomListGeneration, cache === diskCache else { return }
            await refreshRoomUnread(in: list)
        } catch {
            if scope == storageScope, generation == cacheGeneration,
               listGeneration == roomListGeneration {
                ClientLog.note("rooms.list failed: \(error.localizedDescription)",
                               level: .warning, category: "rooms")
            }
        }
    }

    @discardableResult
    public func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        try requireRemoteAction()
        let scope = storageScope
        let generation = cacheGeneration
        let room = try await client.createRoom(name: name, members: members)
        guard scope == storageScope, generation == cacheGeneration else { return room }
        roomListGeneration &+= 1
        rooms.removeAll { $0.id == room.id }
        rooms.insert(room, at: 0)
        await refreshRooms()
        return room
    }

    @Published public var renameRequest: String?

    public func requestRename(_ roomID: String) { renameRequest = roomID }

    public func renameRoom(_ roomID: String, to name: String) async throws {
        try requireRemoteAction()
        let scope = storageScope
        let generation = cacheGeneration
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        try await client.renameRoom(roomID, name: trimmed)
        guard scope == storageScope, generation == cacheGeneration else { return }
        roomListGeneration &+= 1
        if let index = rooms.firstIndex(where: { $0.id == roomID }) {
            let old = rooms[index]
            rooms[index] = RoomSummary(id: old.id, name: trimmed, members: old.members,
                                       updatedAt: old.updatedAt, latestSeq: old.latestSeq,
                                       lastSpeaker: old.lastSpeaker, lastFromOwner: old.lastFromOwner,
                                       lastText: old.lastText, lastAt: old.lastAt,
                                       supportsAttachments: old.supportsAttachments,
                                       disbanded: old.disbanded)
        }
        if activeRoom?.id == roomID { activeRoom = rooms.first { $0.id == roomID } }
        await refreshRooms()
    }

    public func disbandRoom(_ roomID: String) async throws {
        try requireRemoteAction()
        let scope = storageScope
        let generation = cacheGeneration
        try await client.disbandRoom(roomID)
        guard scope == storageScope, generation == cacheGeneration else { return }
        roomListGeneration &+= 1
        rooms.removeAll { $0.id == roomID }
        if activeRoom?.id == roomID { activeRoom = nil }
        roomUnreadCounts[roomID] = nil
        roomCountedSeq[roomID] = nil
        roomUnreadRevision[roomID, default: 0] &+= 1
        await diskCache.storeRooms(rooms)
    }

    /// Rooms this host hosts, newest first. Falls back to the cached roster when offline.
    public func groupChats() async throws -> [RoomSummary] {
        let scope = storageScope
        let generation = cacheGeneration
        let cache = diskCache
        roomListGeneration &+= 1
        let listGeneration = roomListGeneration
        do {
            let list = try await client.rooms()
            guard scope == storageScope, generation == cacheGeneration,
                  listGeneration == roomListGeneration else {
                throw RoomFailure.scopeChanged
            }
            rooms = list
            await cache.storeRooms(list)
            guard scope == storageScope, generation == cacheGeneration,
                  listGeneration == roomListGeneration, cache === diskCache else {
                throw RoomFailure.scopeChanged
            }
            return list
        } catch {
            if scope == storageScope, generation == cacheGeneration, !rooms.isEmpty {
                return rooms
            }
            throw error
        }
    }

    @discardableResult
    public func startGroupChat(name: String, members: [String]) async throws -> RoomSummary {
        try await createRoom(name: name, members: members)
    }

    /// One page of a room's conversation (forward delta, backward history, or newest tail).
    public func roomPage(_ roomID: String, since: Int?, before: Int? = nil,
                         limit: Int = 200) async throws -> RoomPage {
        let scope = storageScope
        let generation = cacheGeneration
        let page = try await client.roomPage(roomID, since: since, before: before, limit: limit)
        guard scope == storageScope, generation == cacheGeneration else {
            throw RoomFailure.unreadable
        }
        return page
    }

    public func roomPage(_ roomID: String, since: Int?) async throws -> RoomPage {
        try await roomPage(roomID, since: since, before: nil, limit: 200)
    }

    /// Cached recent room transcript for offline/read-only restore; respects cache policy.
    public func cachedRoomPage(_ roomID: String) async -> (page: RoomPage, savedAt: Date)? {
        let cache = diskCache
        let generation = cacheGeneration
        guard let doc = await cache.roomMessages(roomID),
              cache === diskCache, generation == cacheGeneration else { return nil }
        return (RoomPage(messages: doc.messages, latestSeq: doc.latestSeq),
                Date(timeIntervalSince1970: doc.savedAt))
    }

    public func cacheRoomPage(_ roomID: String, page: RoomPage) async {
        let cache = diskCache
        let generation = cacheGeneration
        guard cache === diskCache, generation == cacheGeneration else { return }
        await cache.storeRoomMessages(roomID, messages: page.messages,
                                      latestSeq: page.latestSeq)
    }

    public func sendRoomMessage(_ roomID: String, text: String) async throws {
        try requireRemoteAction()
        try await client.sendRoomMessage(roomID, text: text, eventID: "")
    }

    public func sendRoomMessage(_ roomID: String, text: String, eventID: String) async throws {
        try requireRemoteAction()
        try await client.sendRoomMessage(roomID, text: text, eventID: eventID)
    }

    /// Modern send with staged attachment ids and immediate acceptance receipt.
    public func sendRoomMessage(_ roomID: String, text: String, eventID: String,
                                attachmentIDs: [String]) async throws {
        try requireRemoteAction()
        try await client.sendRoomMessage(roomID, text: text, eventID: eventID,
                                         attachmentIDs: attachmentIDs, asynchronous: true)
    }

    /// The same, with files. Uploads each file under a stable per-message upload id and claims
    /// them atomically with text; files are never base64-packed into the send body.
    public func sendRoomMessage(_ roomID: String, text: String,
                                attachments: [RoomAttachment]) async throws {
        try requireRemoteAction()
        guard !attachments.isEmpty else {
            try await client.sendRoomMessage(roomID, text: text, eventID: "",
                                             attachmentIDs: [], asynchronous: true)
            return
        }
        let eventID = "ios-\(UUID().uuidString.lowercased())"
        var ids: [String] = []
        for (index, file) in attachments.enumerated() {
            guard file.data.count <= 8 * 1024 * 1024 else { throw RoomFailure.uploadTooLarge }
            let mime = file.isImage ? Self.mimeType(for: file.name) : "application/octet-stream"
            let receipt = try await client.uploadRoomAttachment(
                roomID, uploadID: "\(eventID)-\(index)", name: file.name,
                mediaType: mime, data: file.data)
            ids.append(receipt.id)
        }
        try await client.sendRoomMessage(roomID, text: text, eventID: eventID,
                                         attachmentIDs: ids, asynchronous: true)
    }

    public func uploadRoomAttachment(_ roomID: String, uploadID: String, name: String,
                                     mediaType: String, data: Data) async throws -> RoomUploadReceipt {
        try requireRemoteAction()
        let scope = storageScope
        let generation = cacheGeneration
        let receipt = try await client.uploadRoomAttachment(roomID, uploadID: uploadID,
                                                            name: name, mediaType: mediaType, data: data)
        guard scope == storageScope, generation == cacheGeneration else {
            throw RoomFailure.scopeChanged
        }
        return receipt
    }

    public func deleteRoomAttachment(_ roomID: String, attachmentID: String) async throws {
        try requireRemoteAction()
        let scope = storageScope
        let generation = cacheGeneration
        try await client.deleteRoomAttachment(roomID, attachmentID: attachmentID)
        guard scope == storageScope, generation == cacheGeneration else {
            throw RoomFailure.scopeChanged
        }
    }

    public func roomSendStatus(_ roomID: String, eventID: String) async throws -> RoomSendStatus {
        let scope = storageScope
        let generation = cacheGeneration
        let status = try await client.roomSendStatus(roomID, eventID: eventID)
        guard scope == storageScope, generation == cacheGeneration else {
            throw RoomFailure.scopeChanged
        }
        return status
    }

    public func downloadRoomAttachment(_ roomID: String, attachmentID: String) async throws -> Data {
        try await client.downloadRoomAttachment(roomID, attachmentID: attachmentID)
    }

    private static func mimeType(for name: String) -> String {
        let ext = (name as NSString).pathExtension.lowercased()
        switch ext {
        case "png": return "image/png"
        case "gif": return "image/gif"
        case "heic", "heif": return "image/heic"
        case "webp": return "image/webp"
        default: return "image/jpeg"
        }
    }

    // MARK: Latency

    /// Round-trip time of one real request, for the connection chip.
    ///
    /// This is a `ping`: the gateway answers `{"pong": true}` without touching the session
    /// database, so the number measures the wire and not how warm the profile happens to be.
    /// (`session.list` was the earlier probe and it is exactly the call observed taking 60 s
    /// on a cold profile — `fixtures/NOTES.md` §4.) A host that never answers publishes
    /// **nothing**: the chip keeps its label without a number instead of inventing one.
    public func refreshLatency(budget: TimeInterval = 6) async {
        _ = budget
        // The health probe at launch (and `retryConnection`) is the round trip the chip times;
        // there is no second ping route to ask.
    }

    // MARK: Derived state

    /// The bot whose pane is on screen, for the switcher's title and avatar.
    public var selectedBot: Bot? {
        guard let selectedBotID else { return nil }
        return bots.first { $0.id == selectedBotID }
    }

    public var selectedSession: SessionSummary? {
        guard let selectedSessionID else { return nil }
        return sessions.first { $0.id == selectedSessionID }
    }

    public var hasPendingRequests: Bool { !pendingRequests.isEmpty }

    /// The turn is live or the submit is still in flight.
    public var isBusy: Bool { isStreaming || sending }

    /// How full the context is, `0…1`, or `nil` until the host has reported both numbers.
    /// The conversation header draws its gauge from this, so an unreported context is an absent
    /// gauge rather than an empty one. A numerator past the window is **at limit**, not 700%: the
    /// host's figure can exceed the window (a driver that reports a running session total, or a
    /// window the registry under-states), and a bar that overflows its track is a drawing fault
    /// rather than news. The exact numbers stay in `contextUsed`/`contextMax`, which the row's
    /// tooltip and accessibility label spell out.
    public var contextFraction: Double? {
        guard let contextUsed, let contextMax, contextMax > 0 else { return nil }
        return min(1, Double(contextUsed) / Double(contextMax))
    }

    public func clearSendError() { lastSendError = nil }

    // MARK: Approvals

    public func answer(_ request: ServerRequest, choice: String) async {
        await deliver(.object(["choice": .string(choice)]), for: request,
                      failure: "could not send the answer")
    }

    public func answers(_ request: ServerRequest, _ answers: [String: String]) async {
        let value = JSONValue.object(answers.mapValues { JSONValue.string($0) })
        await deliver(.object(["answers": value]), for: request,
                      failure: "could not send the answers")
    }

    /// Refuse a request the client cannot render *at all*.
    ///
    /// This sends JSON-RPC `-32601`, and Dunebot deliberately reads that as "no client here can
    /// answer this" — it *withdraws* the queued approval and tells the agent to update the app.
    /// It is NOT a denial: nothing was refused. Use `deny(_:)` when the user pressed Deny.
    ///
    /// A harness turn has no socket to answer on and no `-32601` to send: the card is dropped here
    /// and the turn's own ask timeout withdraws it with `request.cancel`, which is the same
    /// withdrawal the engine performs. Nothing is pretended: the agent still reads a refusal.
    public func decline(_ request: ServerRequest) async {
        // A turn's card is dropped here; the turn's own ask timeout withdraws it with
        // `request.cancel`.
        pendingRequests.removeAll { $0.id == request.id }
        if let bot = botFor(request) {
            harnessPending[bot]?.removeAll { $0.id == request.id }
        }
        ClientLog.note("\(request.method) cannot be drawn by this build; the turn will withdraw it",
                       level: .info, category: "approvals")
    }

    // MARK: Answering an approval

    /// The tokens the host offers for this request, in the host's own order.
    ///
    /// `tui_gateway/server.py::_approval_request_payload` computes `choices` as `["once"]`,
    /// plus `"session"` unless `smart_denied`/`allow_session is False`, plus `"always"` unless
    /// `allow_permanent is False`, then always `"deny"`. The client renders exactly these: a
    /// smart-denied command legitimately arrives with only `["once","deny"]`.
    public static func choices(for request: ServerRequest) -> [String] {
        guard case .array(let values)? = request.params["choices"] else { return [] }
        return values.compactMap { $0.stringValue }
    }

    /// The session a server request is about. `approval`/`clarify` carry `session`; a resumed
    /// `open_requests` entry carries `session_id`. `nil` means the host did not say.
    public static func sessionID(of request: ServerRequest) -> SessionID? {
        request.params["session_id"]?.stringValue ?? request.params["session"]?.stringValue
    }

    /// Answer with one of `choices(for:)`.
    ///
    /// The wire shape is `{"choice": <token>, "all": <bool>}` — verified in
    /// `tui_gateway/server.py::_emit_approval_request`, which does
    /// `choice = str(result.get("choice") or "deny")`. Any other key is ignored, so a client
    /// that sends `{"approved": true}` is read as a **deny**. That is why this method takes a
    /// token rather than a boolean.
    public func respond(_ request: ServerRequest, choice: String, all: Bool = false) async {
        let params: JSONValue = .object([
            "choice": .string(choice),
            "all": .bool(all),
        ])
        await deliver(params, for: request, failure: "could not send the answer")
    }

    /// Where an answer goes, and what a refusal means on that path.
    ///
    /// An engine turn's card is answered on the relay socket, exactly as before. A harness turn has
    /// no socket request to answer: the frame arrived on the bot's event stream and the answer is
    /// the daemon's own route (`POST /v1/bots/{bot}/messages/{turn_id}/answer`), addressed by the
    /// turn `message.start` announced. `BotEventsClient` refuses to post without that id, so an
    /// answer can never be addressed to "whatever turn is running".
    ///
    /// The row is cleared on success and on `409 request_not_waiting` — both mean "this card is
    /// finished with" — and only a real transport failure leaves it on screen with a banner.
    private func deliver(_ result: JSONValue, for request: ServerRequest, failure: String) async {
        guard canPerformRemoteActions else {
            lastSendError = remoteActionBlockReason ?? "Reconnect to answer this request."
            return
        }
        // The route of the bot that *asked*, not necessarily the one on screen: a card can outlive
        // a bot switch, and its answer belongs to the turn that opened it.
        guard let bot = botFor(request), let events = botEvents else {
            lastSendError = failure
            return
        }
        do {
            try await events.answer(bot: bot, request: request.id, result: result)
            pendingRequests.removeAll { $0.id == request.id }
            harnessPending[bot]?.removeAll { $0.id == request.id }
            pendingRequestCleared?(request.id)
        } catch BotEventsError.notWaiting {
            // Answered on the other device, or withdrawn after its timeout, or never this turn's.
            // That is a stale card, not a failure to fix: say so and drop it, no error banner.
            ClientLog.note("\(request.id) is no longer waiting; the card was stale",
                           level: .info, category: "approvals")
            pendingRequests.removeAll { $0.id == request.id }
            harnessPending[bot]?.removeAll { $0.id == request.id }
            pendingRequestCleared?(request.id)
            announceNote(BotEventsError.notWaiting.message)
        } catch {
            lastSendError = "\(failure): \(error.localizedDescription)"
        }
    }

    /// The bot a `server_request` came from.
    ///
    /// An engine request names its session, and `sessionBots` maps that to the bot. A harness frame
    /// names no session (the stream is already scoped to one bot), so the stream's bot is the
    /// answer while it is open. `selectedBotID` is the last resort for a request that names nothing.
    private func botFor(_ request: ServerRequest) -> BotID? {
        if let named = Self.sessionID(of: request), let bot = sessionBots[named] { return bot }
        if let streaming = harnessStreamBot { return streaming }
        return selectedBotID
    }

    /// Allow, in the strongest form the host offered (`once` by default).
    ///
    /// - Parameter remembering: send `always` instead, which the host records in its own allow-list and
    ///   honours in later sessions (`tools/approval.py: is_approved() honours 'always' choices from
    ///   previous sessions`). This is the same `choice` field the CLI's `[a]lways` sends; the gateway
    ///   advertises it in `choices` only when a permanent answer is allowed, which is why the card asks
    ///   the request before offering the button.
    public func approve(_ request: ServerRequest, remembering: Bool = false) async {
        let offered = Self.choices(for: request)
        let wanted = remembering ? "always" : "once"
        // Only a choice the host advertised is sent: inventing `always` for a request that did not offer
        // it would be this client deciding a security question on the host's behalf.
        let choice = offered.contains(wanted)
            ? wanted
            : (offered.first { $0 == "once" } ?? offered.first ?? "once")
        await respond(request, choice: choice)
    }

    /// Refuse. An explicit `deny` token, never `-32601`: the user said no, and the agent must
    /// be told no rather than "this client cannot answer".
    public func deny(_ request: ServerRequest) async {
        await respond(request, choice: "deny")
    }


    // MARK: Events

    /// The daemon's own turn frames for the bot on screen, folded into the same `apply` the socket
    /// uses.
    ///
    /// One observer per launch: the stream belongs to the model, not to a pane, so switching bots
    /// replaces the subscription underneath it (`syncTurnStream`) rather than racing a second
    /// reader. The frames carry the same `ClientEvent` cases the relay does, which is why the
    /// transcript, the streaming bubble and the approval cards need no second code path.
    private func observeHarnessEvents() {
        guard harnessEventTask == nil, let events = botEvents else { return }
        harnessEventTask = Task { [weak self] in
            for await event in events.events {
                guard let self else { return }
                // Harness frames are attributed to the conversation on screen, so `apply`'s
                // `session == selectedSessionID` guards (and every card's) match unchanged.
                await self.apply(event)
            }
        }
    }

    /// Apply one frame from the bot's event stream.
    private func apply(_ event: ClientEvent) async {
        noteWireEvent(event)
        // A real host event supersedes the optimistic state owned by an awaiting send.
        if let session = Self.session(of: event) {
            sessionActivityRevision[session, default: 0] &+= 1
        }
        // Before any of the branches below: an event for a bot the user is not looking at is still
        // *that bot's* activity, and those branches return early for exactly that reason.
        trackActivity(event)
        // And after every one of them, including the early returns: the model's own run flags are
        // the authority for the open bot, whatever the event said.
        defer { syncActivityWithRunState() }
        // The window shows one conversation. A content frame naming a different session is a frame
        // this pane cannot place; re-read what is on screen instead of drawing it here.
        if let named = Self.session(of: event), Self.carriesContent(event),
           named != selectedSessionID {
            scheduleOpenRefresh()
            return
        }
        switch event {
        case .ready:
            // A ready frame can only arrive on the authenticated events stream; that is enough to
            // record authentication, but keep `.connecting` if the launch's roster read has not
            // confirmed readiness yet.
            hostAuthorization = .authorized
            connection = .connected
            // The wire is back, so a refresh that fails from here is news again rather than the
            // same dead socket said twice.
            refreshFailureNoted = false
            // A session that could not be opened while the socket was down has been opened again
            // by the resume on `ready`; the sentence about it is stale the moment the wire is up.
            if lastSendError?.hasPrefix("could not open this session") == true {
                lastSendError = nil
            }
            // The clock has to exist whatever brought the socket up: a VPN flapping or a phone
            // returning from the background also lands here, and neither goes through `start()`.
            startUnreadSweep()
            // A reconnect can mean events were lost, and the host is the authority — but re-deriving
            // blindly wiped the visible turn. iOS suspends the socket constantly, so every
            // foreground sent `ready` and `select()` cleared the transcript and streaming text
            // mid-turn: the reply demonstrably arrived (audit log: submit accepted, 12 deltas within
            // 4 s) and then vanished from the screen. Reconcile without destroying a live turn.
            if let sid = selectedSessionID {
                await reconcile(afterReconnect: sid)
            }
            // A reaction set on the other device while this socket was down is not in the map, and
            // the host is the authority: one read on every `ready` is cheap and makes the badge the
            // same on both devices after a reconnect.
            refreshReactions()
            // A `ready` after a drop is usually a restarted host — the one moment the running
            // version can change while the app stays open, and the moment this window's number goes
            // stale. `start()` asks too; the host caches the feed for six hours, so the second ask
            // is free. Without this, an app left open across a deploy kept showing the build it was
            // paired to and only the explicit press could refresh it — and that press was broken.
            Task { [weak self] in await self?.checkHostUpdate() }
        case .interimMessage(let session, let text, let alreadyStreamed, let key):
            guard session == selectedSessionID else { return }
            // The same seal can be re-sent; the row is identified by its turn and segment.
            guard sealedInterimKeys.insert(key).inserted else { return }
            beginLiveTurn()
            isStreaming = true
            runningSessions.insert(session)
            // The same words may already have a row: the deltas said them before the first tool
            // call and `sealCommentary` kept them. This is that sentence arriving by another door.
            if sealedCommentary.contains(text.trimmingCharacters(in: .whitespacesAndNewlines)) {
                setStreamed("")
                return
            }
            // Into this turn's commentary row, appended *now*: the cards that follow this
            // commentary belong under it, and waiting for `message.complete` would put the line
            // after the answer it preceded. The row a tool call already sealed is this same
            // commentary, so the paragraph joins it instead of opening a second bubble; the gate in
            // `appendToCommentaryRow` keeps it from being written a second time a minute later
            // (which is what was on screen).
            appendToCommentaryRow(text)
            // When the host says the words already went out as deltas, they are sitting in the
            // live bubble; the row above replaces it, so the bubble must let go of them.
            if alreadyStreamed { setStreamed("") }

        case .messageDelta(let session, let text):
            guard session == selectedSessionID else { return }
            beginLiveTurn()
            // @Published sends even for an equal assignment (or a redundant Set insertion).
            // The frame coalescer cannot help if these flags independently wake the whole app.
            if !isStreaming { isStreaming = true }
            if !runningSessions.contains(session) { runningSessions.insert(session) }
            appendStreamed(text)
        case .thinkingDelta(let session, let text):
            // Same stream discipline as the reply, a different destination: reasoning belongs
            // beside the answer, never inside it. An empty `text` never reaches here (the decoder
            // drops the heartbeat), so accumulated reasoning is only ever *added* to.
            guard session == selectedSessionID else { return }
            beginLiveTurn()
            if !isStreaming { isStreaming = true }
            if !runningSessions.contains(session) { runningSessions.insert(session) }
            appendReasoning(text)
        case .botMessage(_, let entry):
            // The host has already stored it — writing the row into the transcript this window draws
            // is the whole event. A row that a re-read landed first replaces itself by id, so the
            // same exchange can never be drawn twice.
            guard entry.rowID != nil else { return }
            if let index = transcript.firstIndex(where: { $0.id == entry.id }) {
                transcript[index] = entry
            } else {
                transcript.append(entry)
            }
            if let bot = selectedBotID, visibleBotID != bot { unreadBots.insert(bot) }
        case .messageComplete(let session, let text):
            guard session == selectedSessionID else { return }
            if let bot = selectedBotID {
                recordActivity(for: bot)
                // Kept for the one case it can still be true in — a bot selected while no window is
                // showing one (`visibleBotID` nil). The guard at the top of this branch means a reply
                // for a *different* bot never reaches here at all; that bot's dot and banner come
                // from the sweep (`noteRemoteActivity`), which is the only reader that sees every
                // bot's newest message. Believing otherwise is what made the cache shortcut in
                // `endlessSession` look safe.
                if visibleBotID != bot { unreadBots.insert(bot) }
            }
            // A completion with no text would otherwise leave a blank bubble beside the streamed
            // one; the deltas already hold the reply.
            let finalText = text.isEmpty ? streamedText : text
            // The turn's thoughts and tool cards become transcript rows in the order they
            // happened, *before* the answer: appending the assistant message first would push
            // every step underneath the reply it produced.
            flushLiveTurnStep()
            appendAssistantRow(id: UUID().uuidString, text: finalText, at: Date())
            // The list's third line follows the conversation without waiting for a re-list.
            if let bot = selectedBotID, let line = Self.previewLine(finalText) {
                botPreviews[bot] = line
                botPreviewRaw[bot] = finalText
                botPreviewTimes[bot] = Date()
            }
            setStreamed("")
            isStreaming = false
            endLiveActivityTurn(.completed, replyText: finalText)
            if let bot = selectedBotID {
                notifyTurnFinished(botID: bot, text: finalText, outcome: .completed,
                                   at: botPreviewTimes[bot] ?? Date())
            }
            // One value, published after the row exists: the voice loop reads it to know the turn it
            // sent is the turn it may now speak. `finalText` (not `text`) so a completion that
            // carries no body still speaks what the streamed deltas built.
            lastCompletion = TurnCompletion(session: session, text: finalText)
            sealedInterimKeys.removeAll()
            sealedCommentary.removeAll()
            runningSessions.remove(session)
            // The reply just rendered *is* the host's newest message for this bot, so the sweep has
            // nothing to reconcile here; and the session is on screen, so it is no longer unseen.
            markTranscriptCurrent()
            unseenSessions.remove(session)
            unseenSessionOrder.removeAll { $0 == session }
            // The turn is now part of what a re-open should show instantly.
            remember(session, entries: transcript, cursor: earlierCursor, total: historyTotal)
            cacheTranscriptSoon(session)
            // Move this row now, cheaply. A preview sweep here cost one `session.list` per bot
            // after *every* reply just to reorder one row; the host's own timestamps arrive on the
            // next list appearance or foreground, which is when the other device's turns matter.
            if let bot = selectedBotID { recordActivity(for: bot) }
            // The ceiling, once the turn has settled. Deferred into its own task so the reply on
            // screen is finished with before anything moves: a roll here archives this very
            // conversation and puts the fresh one on screen, and doing that inside the completion
            // would tear down the state the lines above are still writing.
            if let bot = selectedBotID {
                Task { @MainActor [weak self] in await self?.rollBotChatAfterTurn(for: bot) }
            }
            // **The one read at the end of a turn.** The completion above is the fast path — it puts
            // the words on screen the moment they exist. This is the check that the pane holds what
            // the *host* holds: one read, only when the host's newest row is one this pane does not
            // have (`reconcileOpenChatWithHost`), and coalesced with the foreground door, so a turn
            // whose deltas were missed while the app was suspended is repaired without a poll. It is
            // deferred for the same reason the roll is: the reply on screen is finished with first.
            Task { @MainActor [weak self] in
                await self?.refreshOpenConversation("the turn ended")
            }
        case .contextUsage(let session, let used, let max, _):
            guard session == selectedSessionID else { return }
            // The pair, the claim and the stored copy move together: the number the user reads,
            // the conversation it was measured on, and what the next launch restores.
            claimContextUsage(used: used, max: max, session: session, botID: selectedBotID)
        case .turnUsage(let session, _, _, let total, let sessionTotal):
            // The daemon's counter, on the frame that ended the turn. It is a *sum*, not a window:
            // the conversation's running total and this turn's own tokens. Both stay what they are —
            // the tooltip's spend — and neither is ever written into the context gauge. The gauge is
            // the `context_used`/`context_max` pair on the same frame, claimed by `.contextUsage`
            // just above; a session total there is what made the row read `over 1M` after a turn.
            guard session == selectedSessionID, sessionTotal > 0 else { return }
            sessionTokens = sessionTotal
            turnTokens = total > 0 ? total : nil
        case .toolStart(let session, let name, let callID, let input):
            guard session == selectedSessionID else { return }
            beginLiveTurn()
            if !isStreaming { isStreaming = true }
            if !runningSessions.contains(session) { runningSessions.insert(session) }
            // Seal commentary before the call, then retain the ordered tool step.
            sealCommentary()
            liveToolStore.start(callID: callID, name: name, input: input)
            noteActivityTool(callID)
        case .toolProgress(let session, let callID, let text):
            guard session == selectedSessionID else { return }
            liveToolStore.progress(callID: callID, text: text)
        case .toolComplete(let session, let name, let callID, let output, _, let durationMS):
            guard session == selectedSessionID else { return }
            liveToolStore.complete(callID: callID, name: name, output: output, durationMS: durationMS)
            noteActivityTool(callID)
        case .request(let request):
            // A question about a session the user is not looking at would sit under the wrong
            // conversation. Only filtered when we can tell: a request that names no session (or
            // arrives with nothing open) is still surfaced, because the agent is blocked on it.
            if let selected = selectedSessionID,
               let named = Self.sessionID(of: request),
               named != selected {
                return
            }
            guard !pendingRequests.contains(where: { $0.id == request.id }) else { return }
            // Show all thoughts that preceded an approval before waiting for the user's answer.
            flushPendingReasoning()
            pendingRequests.append(request)
            if let bot = botFor(request) {
                harnessPending[bot, default: []].removeAll { $0.id == request.id }
                harnessPending[bot, default: []].append(request)
                pendingRequestRaised?(request, bot)
            }
        case .requestCancelled(let id, _):
            // A withdrawal is a dismissal on every surface at once — the card, and the copy kept
            // for a bot switch. It is never turned into a deny.
            pendingRequests.removeAll { $0.id == id }
            pendingRequestCleared?(id)
            for bot in Array(harnessPending.keys) {
                guard let kept = harnessPending[bot] else { continue }
                let remaining = kept.filter { $0.id != id }
                harnessPending[bot] = remaining.isEmpty ? nil : remaining
            }
        case .sessionUpdated, .state:
            // Neither carries detail the pane can use: a conversation refresh comes from the
            // transcript route, and the SSE stream has no transport state of its own.
            break
        case .reactionUpdated(let bot, let session, let message, let emoji, _):
            // The other device reacted. Applied only to the conversation on screen and only for the
            // bot it names: `reactions` holds one conversation, and a frame for another one must
            // not decorate this transcript. A removal arrives as `emoji == nil`.
            //
            // The frame names the session the reacting device sent — the durable id it filed under.
            // `sessionAliases` is the map between that and the runtime id this socket may be
            // attached as, and this is the same resolution the error branch does: comparing the raw
            // string is how a reaction made on one device was dropped by the other because the two
            // apps had spelled one conversation two ways. The badge also goes in under the durable
            // id the rows look up (`filed`), never under the frame's spelling of it.
            guard bot.isEmpty || bot == selectedBotID,
                  let botID = selectedBotID,
                  let filed = reactionSession else { return }
            // The frame names the session the reacting device filed it under — its durable id. It is
            // resolved through the alias table as well, in case this socket is attached to the same
            // conversation under a runtime id.
            let named = Self.resolveSession(session, aliases: sessionAliases)
            guard named == filed || named == selectedSessionID else { return }
            let key = ReactionKey(host: hostName, bot: botID, session: filed, message: message)
            apply(emoji, to: key.storageKey)
            // And the device's copy follows, so a launch with no wire draws the same badge.
            reactionLocal.set(emoji, for: key.storageKey)
        case .error(let session, _, let message):
            // The host's failure text belongs to the conversation it names, and one socket serves
            // every bot this app opens — including the ones it opens in the background to read their
            // previews. Painting those without asking which session they were about put "could not
            // start the assistant … no LLM provider configured" from another bot's session into the
            // `cody` pane, whose own conversation was fine.
            let named = Self.resolveSession(session, aliases: sessionAliases)
            guard !named.isEmpty, named == selectedSessionID else {
                ClientLog.note("host error for \(named.isEmpty ? "no session" : named) while "
                               + "\(selectedSessionID ?? "nothing") is open: \(message)",
                               level: .info, category: "session")
                return
            }
            // The conversation on screen: unchanged, banner and all.
            lastSendError = message
            // The turn named by the error is over — the host said so. Clearing the working state
            // here is what stops a failure leaving a spinner over a turn nothing is running any
            // more (the socket closes, and the next frame is the *next* turn's).
            endLiveActivityTurn(.failed)
            if let bot = selectedBotID {
                notifyTurnFinished(botID: bot, text: nil, outcome: .failed,
                                   failureReason: message)
            }
            isStreaming = false
            runningSessions.remove(named)
            resetLiveReasoning()
            ClientLog.note("host reported an error: \(message)", level: .error, category: "gateway")
        case .unknown:
            // `replay.gap`: the daemon's ring rolled past frames this client was owed, and the one
            // that ends a turn may be among them. `stream.reconnected`: a new dial came up. Both
            // are answered the same way — ask `GET …/turn`, which is the registry, not a guess from
            // the local flag or a timestamp.
            if case let .unknown(type, _) = event,
               type == "replay.gap" || type == "stream.reconnected",
               let bot = selectedBotID {
                await refreshHarnessTurnState(bot)
            }
        }
    }

    // MARK: Activity

    /// Remember which bot a session belongs to, so an event can be attributed to a face.
    private func noteSessionOwner(_ id: SessionID) {
        guard let bot = selectedBotID else { return }
        sessionBots[id] = bot
    }

    /// Reduce one event into the tracker, for the bot the event's session belongs to.
    ///
    /// A session this launch has never seen has no face to move: attributing it to the open bot
    /// because it happens to be open would light up the wrong row.
    private func trackActivity(_ event: ClientEvent) {
        switch event {
        case .toolStart(let session, _, _, _),
             .toolProgress(let session, _, _),
             .toolComplete(let session, _, _, _, _, _),
             .thinkingDelta(let session, _),
             .messageDelta(let session, _),
             .interimMessage(let session, _, _, _),
             .messageComplete(let session, _),
             .error(let session, _, _):
            // `error` belongs here: a failed turn is a bot that is blocked on its own face, and the
            // event names the session, which is how this launch knows which bot it was.
            guard let bot = sessionBots[session] ?? (session == selectedSessionID ? selectedBotID : nil) else { return }
            updateActivity(for: bot) { $0.apply(event, bot: bot) }
            holdDone(for: bot)
        case .request(let request):
            // Waiting is a run paused on the user. A request that names no session still blocks the
            // run the app is showing, so it is the open bot's.
            let session = Self.sessionID(of: request)
            guard let bot = session.flatMap({ sessionBots[$0] }) ?? selectedBotID else { return }
            updateActivity(for: bot) { $0.apply(event, bot: bot) }
            holdDone(for: bot)
        case .ready, .state, .requestCancelled, .contextUsage, .turnUsage, .sessionUpdated,
             .reactionUpdated, .botMessage, .unknown:
            // A transport state is not a bot's state, and a reaction is an emoji rather than work
            // in flight. A usage frame is what a finished turn cost, which `messageComplete`
            // already settled.
            break
        }
    }

    /// Reconcile the open bot's face with the model's own run flags.
    ///
    /// The event stream is not the only authority: `isStreaming` is set by `select`, by a resume and
    /// by `interrupt`, none of which sends a tool event — and a request answered by the user clears
    /// `pendingRequests` without a `request.cancelled`. Both are read here, once, rather than by
    /// each view.
    private func syncActivityWithRunState() {
        guard let bot = selectedBotID else { return }
        if let session = selectedSessionID { sessionBots[session] = bot }
        let streaming = isStreaming || isCompressing || runningSessions.contains(selectedSessionID ?? "")
        let waiting = !pendingRequests.isEmpty
        updateActivity(for: bot) {
            $0.setStreaming(streaming, for: bot)
            $0.setWaitingOnUser(waiting, for: bot)
        }
        holdDone(for: bot)
    }

    /// Reduce a bot's activity locally and publish only a real state transition. Every frame still
    /// reaches the reducer, including the first token, failures and tool progress. Comparing the
    /// full State (not just its face) also preserves turn-clock and waiting/terminal changes.
    private func updateActivity(for bot: BotID, _ update: (inout BotActivityTracker) -> Void) {
        botActivityStore.update(for: bot, update)
    }

    /// Keep the `done` hold honest on screen: schedule the redraw that ends it, or cancel one a new
    /// turn made obsolete.
    ///
    /// The tracker's answer is the only authority here — this reads it rather than duplicating the
    /// four-second rule, so the timer cannot disagree with the face.
    private func holdDone(for botID: BotID) {
        if botActivityStore.activity(for: botID) == BotAvatarActivity.done {
            guard doneExpiry[botID] == nil else { return }
            doneExpiry[botID] = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(BotActivityTracker.doneHold))
                // A cancelled task wakes here too: `try?` swallows the cancellation, and without
                // this guard the task a *new* turn scheduled would be cleared by the old one.
                guard !Task.isCancelled, let self else { return }
                self.doneExpiry[botID] = nil
                self.botActivityStore.expireDone(for: botID)
            }
        } else if let pending = doneExpiry.removeValue(forKey: botID) {
            pending.cancel()
        }
    }

    /// A new turn is starting: the previous turn's tool cards described a turn whose answer has
    /// already landed, so they must not run into this one — they become transcript rows first,
    /// where they stay attached to the turn they belong to.
    /// Commentaries already given a row in this turn, so a later `message.interim` for the same
    /// words does not say them twice.
    private var sealedCommentary: [String] = []

    /// The single commentary row this turn is writing into.
    ///
    /// One long turn reaches for a tool dozens of times, and the model puts a paragraph of intent in
    /// front of each call. A row per paragraph turned that into a stack of similar-looking bubbles —
    /// the same shape the owner asked about on 2026-12-08 — so the turn gets **one** commentary row
    /// and every later paragraph is appended to it, in the order it was said.
    private var commentaryRowID: String?

    /// Turn whatever the live bubble is holding into the turn's commentary row.
    ///
    /// Called when the model reaches for a tool: the text so far is commentary *about* the work,
    /// and the bubble it sits in is the answer's, which the next delta starts filling in. Without
    /// this the commentary is silently replaced instead of staying where it was read.
    private func sealCommentary() {
        let text = streamedText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        appendToCommentaryRow(text)
        setStreamed("")
    }

    /// Append one commentary paragraph to this turn's row, creating that row the first time.
    ///
    /// The row is identified by `commentaryRowID` rather than by position, so a tool card drawn in
    /// between (or an interim that arrives by another door) can never make the next paragraph start
    /// a second bubble. The words are also kept in `sealedCommentary`, which is what stops the same
    /// paragraph arriving twice — as a recoverable `message.interim` after the deltas said it.
    private func appendToCommentaryRow(_ text: String) {
        let paragraph = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !paragraph.isEmpty else { return }
        if !sealedCommentary.contains(paragraph) { sealedCommentary.append(paragraph) }
        if let id = commentaryRowID,
           let index = transcript.firstIndex(where: { $0.id == id }) {
            let row = transcript[index]
            // The live bubble can hold a paragraph the row already carries (a re-stream, a repeated
            // delta); appending it again is the duplication this whole path exists to avoid.
            guard !row.text.contains(paragraph) else { return }
            transcript[index] = TranscriptEntry(id: row.id,
                                                rowID: row.rowID,
                                                role: row.role,
                                                presentation: row.presentation,
                                                text: row.text + "\n\n" + paragraph,
                                                at: row.at,
                                                tool: row.tool,
                                                attachments: row.attachments,
                                                botMessage: row.botMessage)
            return
        }
        let id = "commentary-\(UUID().uuidString)"
        commentaryRowID = id
        appendAssistantRow(id: id, text: paragraph, at: Date(), presentation: .commentary)
    }

    private func beginLiveTurn() {
        guard !isStreaming else { return }
        turnSerial &+= 1
        beginLiveActivityTurn()
        flushLiveTools()
        turnRowStart = transcript.count
        // A new turn gets a new commentary row: the previous one belongs to a turn that is over.
        commentaryRowID = nil
        // The previous turn's `+N` describes a turn that is over; it goes when a new one starts so
        // the row never shows two turns' numbers at once.
        turnTokens = nil
    }

    /// Register the immutable identity of the turn a Live Activity may represent. Started only when
    /// the turn is actually running on the host (first live event or authoritative /turn read), using
    /// the host's own started_at when known.
    private func beginLiveActivityTurn(bot: String? = nil, session: SessionID? = nil, startedAt: Date? = nil) {
        guard let botID = bot ?? selectedBotID, !botID.isEmpty else { return }
        let sid = session ?? selectedSessionID
        let start = startedAt ?? botActivityStore.turnClock(for: botID)?.startedAt ?? Date()
        liveActivityTurn = liveTurnLedger.begin(botID: botID, sessionID: sid, startedAt: start)
    }

    /// Settle the represented turn only when the host confirmed its terminal outcome. Duplicate
    /// terminal frames are idempotent (the second sees no active identity).
    private func endLiveActivityTurn(_ outcome: LiveTurnOutcome,
                                     replyText: String? = nil,
                                     at: Date = Date()) {
        guard let done = liveTurnLedger.end(outcome: outcome, at: at, text: replyText) else { return }
        liveActivityTurn = nil
        completedLiveActivityTurn = done
    }

    /// Where this turn's rows begin in `transcript`, so "the same words again" can be judged against
    /// what *this* turn has already written rather than the previous answer.
    private var turnRowStart = 0

    /// Append an assistant row, unless this turn already ends with exactly those words.
    ///
    /// The same paragraph arrives by several doors: the commentary is sealed when a tool is called,
    /// the host seals it again as `message.interim`, and `message.complete` sends the answer. Each
    /// one used to write its own row, which is the duplicate the user watched appear and then merge.
    /// Identical words at the end of the same turn are the same message.
    @discardableResult
    private func appendAssistantRow(id: String,
                                    text: String,
                                    at date: Date?,
                                    presentation: TranscriptEntry.Presentation = .message) -> Bool {
        // What this turn has not already written. The completion repeats the whole message of the
        // turn, whose sealed commentaries are rows already — appending it verbatim printed them a
        // second time under themselves. Only the unsaid paragraphs are worth a row.
        let fresh = TranscriptVisibility.unsaid(text, by: turnAssistantRows)
        guard !fresh.isEmpty else { return false }
        transcript.append(TranscriptEntry(id: id, role: .assistant, presentation: presentation,
                                          text: fresh, at: date))
        return true
    }

    /// Move the turn's live tool cards into `transcript` as `.tool` rows.
    ///
    /// While a turn runs the cards are separate state, because `tool.start`/`tool.complete` are
    /// events and the host sends no message for them. That state is fragile in exactly two ways
    /// and this call closes both: rows drawn from it render after every transcript entry (so the
    /// answer appears *above* the calls that produced it) and a resume — the host answers with
    /// messages, not tool events — would erase them. The row text is the projection format both
    /// apps already parse back into a card: `name · first line of args · 1.2s`.
    private func flushLiveTools() {
        guard !liveTools.isEmpty else { return }
        transcript.append(contentsOf: liveTools.map(Self.toolEntry(for:)))
        liveToolStore.clear()
    }

    /// The cards of the running turn, as transcript rows.
    ///
    /// The phone draws them from `liveTools`; the Mac's transcript only ever read `transcript`, so
    /// on the desktop the calls of a running turn were invisible until the turn ended and the cards
    /// were flushed. Same rows, same ids, drawn live.
    public var liveToolEntries: [TranscriptEntry] {
        liveTools.map(Self.toolEntry(for:))
    }

    /// Whether the host holds rows older than the ones on screen.
    public var hasEarlierHistory: Bool { (earlierCursor ?? 0) > 0 }

    /// How many rows the automatic fill will pull behind a windowed resume.
    ///
    /// A ceiling, not a target: the newest page plus these is more than anyone scrolls back in one
    /// sitting, and the manual row still fetches further for the reader who does.
    public static let autoBackfillRows = 1200
    /// Rows per background page — the same order as the relay's own page ceiling.
    public static let backfillPage = 400

    /// Fill the pages behind a windowed resume in the background, so going back is not 44 taps.
    ///
    /// A resume carries the newest page and nothing else (`history.shown` says how much), and every
    /// row behind it stayed on the host until the reader asked 150 at a time. The cost of a page is
    /// a read of the relay's own copy of this connection's resume — no engine work, no agent — so a
    /// few pages after an open are cheap; what was expensive was making a person tap for them.
    ///
    /// Bounded (`autoBackfillRows`), chunked (one page, then a breath), silent (no scroll
    /// re-anchor — see `loadEarlierHistory`), and cancelled by a bot switch, by leaving the screen,
    /// or by the next open.
    public func scheduleHistoryBackfill() {
        backfillTask?.cancel()
        backfillTask = nil
        backfillBotID = nil
        guard let sid = selectedSessionID, let botID = selectedBotID,
              (earlierCursor ?? 0) > 0 else { return }
        backfillBotID = botID
        backfillTask = Task { [weak self] in
            guard let self else { return }
            while !Task.isCancelled,
                  self.selectedSessionID == sid,
                  self.selectedBotID == botID,
                  (self.earlierCursor ?? 0) > 0,
                  self.transcript.count < Self.autoBackfillRows {
                let before = self.transcript.count
                // Yield before the page: the fill runs behind a screen somebody is reading, and a
                // page's arrival re-draws the rows that are already on screen. Starting the next
                // page in the same main-actor turn as the last one's arrival is how one 1,200-row
                // fill used to become a single unbounded slice.
                await Task.yield()
                await self.loadEarlierHistory(limit: Self.backfillPage, silent: true)
                // Nothing arrived: a manual tap is in flight, or the host has nothing older. Either
                // way this loop must not spin.
                guard self.transcript.count > before else { return }
                // One page, then a breath: this runs behind a screen somebody is reading, and the
                // socket is also carrying the live conversation.
                try? await Task.sleep(nanoseconds: 120_000_000)
            }
        }
    }

    /// Pull the next page of older rows and put them above what is already drawn.
    ///
    /// The page ends exactly where the oldest row on screen begins — the bridge slices its copy of
    /// this connection's own resume by `cursor` — so this can only extend the transcript, never
    /// repeat or skip a row. Prepending shifts every row down, so the fold is remembered as
    /// `earlierAnchor` and the views re-anchor to it instead of jumping to the newest message.
    public func loadEarlierHistory(limit: Int = 400, silent: Bool = false) async {
        // A tap is the reader going back by hand: the fill stops, so the pages they ask for are the
        // pages that land and no silent one arrives on top of them mid-scroll.
        if !silent {
            backfillTask?.cancel()
            backfillTask = nil
            backfillBotID = nil
        }
        guard !loadingEarlier, let sid = selectedSessionID, (earlierCursor ?? 0) > 0 else { return }
        loadingEarlier = true
        defer { loadingEarlier = false }
        let fold = transcript.first?.id

        // A harness conversation pages on the daemon's own route. `session.history` is the engine's,
        // and it does not know a row this store wrote — so asking it was one more "bad response"
        // over a conversation that was right there.
        if let bot = selectedBotID, let events = botEvents {
            guard let cursor = earlierCursor else { return }
            do {
                let page = try await events.transcript(bot: bot, before: Int64(cursor), limit: limit)
                guard selectedSessionID == sid else { return }
                let fresh = page.rows.compactMap(Self.harnessEntry)
                    .filter { !transcriptIDs.contains($0.id) }
                earlierCursor = page.cursor.map { Int($0) }
                if page.total > 0 { historyTotal = page.total }
                guard !fresh.isEmpty else { return }
                earlierLoads += 1
                earlierAnchor = fold
                transcript.insert(contentsOf: fresh, at: 0)
            } catch {
                ClientLog.note("earlier harness page failed: \(error.localizedDescription)",
                               level: .warning, category: "paging")
            }
            return
        }
    }

    /// The rows the transcript draws. Every other reader (counts, search over history, the last
    /// reply) keeps `transcript`: hiding a card is a display choice, not a loss of history.
    ///
    /// The cache splices a page onto what it already filtered instead of walking the conversation
    /// again — a page landing above the reader is the one moment this list changes while the main
    /// actor is busy drawing, and a 6,400-row walk there is 6,400 rows the reader never asked to
    /// see re-filtered.
    public var visibleTranscript: [TranscriptEntry] {
        visibleTranscriptCache.rows(transcript,
                                    generation: transcriptGeneration,
                                    showToolCalls: showToolCalls,
                                    showReasoning: showReasoning)
    }

    /// The running turn's cards, or nothing when the user turned tool calls off.
    /// The call the bot is working on this moment: the newest one still in flight. `nil` when no
    /// tool is running (thinking, writing, or between calls).
    public var currentLiveTool: LiveTool? { liveTools.last(where: { $0.isRunning }) }

    public var runningLiveToolIDs: Set<String> { liveToolStore.runningRowIDs }

    public var visibleLiveToolEntries: [TranscriptEntry] {
        TranscriptVisibility.showsLiveCards(showToolCalls: showToolCalls, hasLiveTools: !liveTools.isEmpty)
            ? liveToolEntries : []
    }

    /// The running turn's timeline in order: Thought blocks broken by the tool calls that came
    /// between them. This is what the transcript appends below the stored rows while streaming.
    public var visibleLiveTurnEntries: [TranscriptEntry] {
        liveTurnSteps.compactMap { item in
            switch item {
            case .thought(let segment):
                guard showReasoning else { return nil }
                return TranscriptEntry(id: segment.id, role: .reasoning, text: segment.text)
            case .tool(let id):
                guard showToolCalls, let tool = liveTools.first(where: { $0.id == id }) else { return nil }
                return Self.toolEntry(for: tool)
            }
        }
    }

    /// Move the running turn's timeline (thought segments and tool cards) into the transcript in
    /// order. Any tool that arrived without a timeline entry still lands at the end.
    private func flushLiveTurnStep() {
        flushPendingReasoning()
        var entries: [TranscriptEntry] = []
        var seenTools = Set<String>()
        for item in liveTurnSteps {
            switch item {
            case .thought(let segment):
                guard !segment.text.isEmpty else { continue }
                entries.append(TranscriptEntry(id: segment.id, role: .reasoning, text: segment.text))
            case .tool(let id):
                guard let tool = liveTools.first(where: { $0.id == id }) else { continue }
                seenTools.insert(id)
                entries.append(Self.toolEntry(for: tool))
            }
        }
        for tool in liveTools where !seenTools.contains(tool.id) {
            entries.append(Self.toolEntry(for: tool))
        }
        if !entries.isEmpty { transcript.append(contentsOf: entries) }
        liveToolStore.clear()
        resetLiveReasoning()
    }

    /// The agent's task board for the conversation on screen.
    ///
    /// Derived from the rows themselves — the running turn's cards first, then the loaded
    /// transcript — so a resume, a paging adopt or a bot switch all end at the board the host
    /// actually has. The memo is invalidated by every transcript write, never accumulated when
    /// history is reloaded under the reader. Nil means the session has no board, and the strip
    /// above the composer is not drawn at all.
    private var historicalTaskBoardMemo = HistoricalTaskBoardMemo()

    public var taskBoard: TodoBoard? {
        if let board = liveToolStore.boardState.board { return board }
        return historicalTaskBoardMemo.board(from: transcript)
    }

    /// The owner's own words for the turn in flight, or nil when nothing is running.
    ///
    /// The Live Activity's request line is read from here rather than from a second copy of the
    /// send path: the row is the same one the transcript draws, and it is the message the turn is
    /// actually answering. Rows at/after the turn's start are searched first; a locally sent message
    /// sits immediately before that mark (the host starts the turn after the send), so it is the
    /// second answer. A scheduled turn with no user row returns nil rather than the previous turn's
    /// text. Empty text is no request, never a placeholder.
    public var currentTurnRequest: String? {
        guard isStreaming else { return nil }
        /// Only the owner's own words are a request: a bot-to-bot row is `user` on this side of the
        /// exchange but it is not a message the owner typed. Attachment-only sends have no words.
        let requestText: (TranscriptEntry) -> String? = { row in
            guard row.role == .user, row.botMessage == nil else { return nil }
            let text = row.displayText.trimmingCharacters(in: .whitespacesAndNewlines)
            return text.isEmpty ? nil : row.displayText
        }
        let start = min(max(0, turnRowStart), transcript.count)
        guard start > 0 else {
            // A fresh window is the whole transcript; the newest user row is the turn's request.
            guard let latest = transcript.last(where: { $0.role == .user }) else { return nil }
            return requestText(latest)
        }
        // A row appended at/after the turn's start belongs to this turn.
        if start < transcript.count,
           let live = transcript[start...].last(where: { $0.role == .user }) {
            return requestText(live)
        }
        // The local send appends the owner's row *before* the host starts the turn, so the row
        // immediately before `turnRowStart` is this turn's input. If it is not a user row — a
        // scheduled turn, or one that began from another device — there is no request to show.
        let previous = transcript[start - 1]
        return previous.role == .user ? requestText(previous) : nil
    }

    /// One live card as the row the transcript keeps.
    ///
    /// The row keeps the call's arguments *and* its result, so opening it after the turn still
    /// shows what ran and what came back — the projection's rows ship the arguments for the same
    /// reason, and nothing else about the call survives the turn.
    private static func toolEntry(for tool: LiveTool) -> TranscriptEntry {
        let firstLine = tool.input
            .split(separator: "\n", omittingEmptySubsequences: true)
            .first.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) } ?? ""
        let detail = TranscriptEntry.ToolDetail(
            name: tool.name,
            context: firstLine.isEmpty ? nil : String(firstLine.prefix(120)),
            args: tool.input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : tool.input,
            content: tool.output,
            labels: []
        )
        return TranscriptEntry(id: "tool-\(tool.id)",
                               role: .tool,
                               text: toolRowText(tool),
                               tool: detail)
    }

    /// `bash · rsync -a ~/vault/ · 0.8s` — the shape `MobileToolRow.parse` / `TranscriptRowView`
    /// read back. A call with no arguments still names itself; a call that never completed says
    /// so rather than claiming a duration it never had.
    static func toolRowText(_ tool: LiveTool) -> String {
        var parts = [tool.name.isEmpty ? "unknown tool" : tool.name]
        let firstLine = (tool.input.split(separator: "\n", omittingEmptySubsequences: true).first
            .map(String.init) ?? tool.input)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if !firstLine.isEmpty { parts.append(String(firstLine.prefix(120))) }
        if let duration = tool.durationMS {
            parts.append(duration < 1_000
                ? "\(max(0, duration)) ms"
                : String(format: "%.1fs", Double(duration) / 1_000))
        } else if tool.isRunning {
            parts.append("interrupted")
        }
        return parts.joined(separator: " · ")
    }
}

// MARK: - Previews

/// A client that answers nothing, so SwiftUI previews and CI snapshots never touch a network.
///
/// The `scenario` only changes *what the canned stream says*: every case is offline, the
/// same sessions are returned, and no case opens a socket. A preview that needs a pending
/// approval or a half-streamed answer therefore gets it from the event stream — the same
/// path the real client uses — rather than by poking `AppModel`'s state from outside.
public final class PreviewHostClient: HostClientProtocol, @unchecked Sendable {
    public enum Scenario: String, Sendable {
        /// Sessions and a resume, nothing live.
        case sessions
        /// No sessions at all — the first-launch / unpaired sidebar.
        case empty
        /// A turn that is still streaming when the preview settles.
        case streaming
        /// A turn blocked on an approval.
        case approval
        /// A wire that keeps dropping.
        case offline
    }

    public let events: AsyncStream<ClientEvent>
    private let continuation: AsyncStream<ClientEvent>.Continuation
    private let scenario: Scenario

    public init(scenario: Scenario = .sessions) {
        self.scenario = scenario
        var captured: AsyncStream<ClientEvent>.Continuation!
        events = AsyncStream { captured = $0 }
        continuation = captured
    }

    /// Preview has no host, so a key-based service cannot ask it what to collect or send anything to it. These
    /// exist to satisfy the protocol rather than to pretend: the preview Integrations screen shows the cards and
    /// nothing behind them.
    public func exportBackupZip() async throws -> Data { Data() }
    public func importPrompt() async throws -> String { throw BotAdminUnavailable() }
    public func importBackup(_ file: Data, mode: BotImportMode, dryRun: Bool) async throws -> BackupImportResult {
        throw BotAdminUnavailable()
    }

    public func integrationKeyFields(slug: String) async throws -> [IntegrationKeyField] { [] }

    public func connectIntegrationWithKey(slug: String, values: [String: String]) async throws {}

    static let bots: [Bot] = [
        Bot(id: "assistant", displayName: "Assistant"),
        Bot(id: "ops", displayName: "Ops"),
        Bot(id: "charlie", displayName: "Scribe"),
        Bot(id: "night-ops", displayName: "Night shift"),
    ]

    // MARK: HostClientProtocol — the preview's canned answers

    public func previews() async throws -> [String: BotConversationPreview] { [:] }
    public func previews(since marks: [String: Double]) async throws -> BotPreviewFeed { BotPreviewFeed() }
    public func deleteBot(_ profile: String) async throws {}
    public func prewarm(profile: String) async throws {}
    public func createBot(name: String, persona: String?, driver: String?, model: String?) async throws -> String {
        name
    }
    public func editBot(_ profile: String, persona: String?, model: String?, driver: String?) async throws {}
    public func ask(profile: String, question: String, from: String,
                    timeout: Double) async throws -> BotAnswer { throw BotAskError.unreachable }
    public func modelCatalogue(bot: String) async throws -> ModelCatalog {
        throw BotAdminUnavailable()
    }
    public func botUsage(bot: String) async throws -> BotUsage { throw BotAdminUnavailable() }
    public func botBinding(bot: String) async throws -> HostBotBinding { throw BotAdminUnavailable() }
    public func rooms() async throws -> [RoomSummary] { [] }
    public func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        throw BotAdminUnavailable()
    }
    public func roomPage(_ roomID: String, since: Int?) async throws -> RoomPage {
        throw BotAdminUnavailable()
    }
    public func sendRoomMessage(_ roomID: String, text: String) async throws {}
    public func disbandRoom(_ roomID: String) async throws {}
    public func renameRoom(_ roomID: String, name: String) async throws {}
}
#endif
