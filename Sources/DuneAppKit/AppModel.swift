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
/// It owns no sockets and no JSON — all of that is `GatewayClientProtocol`.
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

    @Published public private(set) var connection: Connection = .idle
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
    /// The bot whose sessions and transcript are on screen. `nil` means "not chosen yet", which
    /// is also what an unscoped `session.list` means.
    @Published public private(set) var selectedBotID: String? {
        didSet {
            guard selectedBotID != oldValue else { return }
            // **Every door that changes the selection settles the pill.** There are several of them —
            // `selectBot`, a restore, a reconnect, a delete — and the one that forgot is why the pill
            // printed its fallback word after a switch while the log showed a correct label for the
            // bot before it. Doing it here makes the refresh a property of the selection itself: the
            // remembered name goes up synchronously, then the host is asked again.
            applyCachedModelName(for: selectedBotID)
            modelLabelEpoch &+= 1
            let epoch = modelLabelEpoch
            Task { [weak self] in
                guard let self else { return }
                await self.loadModelLabel()
                _ = epoch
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

    /// Text still streaming into the last assistant bubble.
    @Published public private(set) var streamingText: String = ""

    /// What the turn has actually streamed, token for token.
    ///
    /// `streamingText` is what the screen draws, and it is written on a 40 ms beat rather than once
    /// per token: the host streams faster than any display can draw, and every write to a
    /// `@Published` re-evaluates every view that observes this model — the sidebar, the header, the
    /// panel and the transcript — so a 300-token answer used to mean 300 full body passes to move a
    /// caret (the jitter reported 2026-11-14). This is the copy the turn is *built* from, so nothing
    /// is lost between beats.
    var streamedText: String = ""
    private var streamFlush: Task<Void, Never>?
    /// Turn/segment keys of the interim commentaries already written into the transcript, so a
    /// re-sent seal does not become a second bubble.
    private var sealedInterimKeys = Set<String>()
    @Published public private(set) var isStreaming = false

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
    @Published public private(set) var botActivityTracker = BotActivityTracker()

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

    /// The model's reasoning for the turn in flight, accumulated **separately** from the reply.
    ///
    /// `thinking.delta` is its own stream on the wire (`{"text"}` — plus an empty `{"text":""}`
    /// heartbeat while the model is still deliberating) and never appears in `message.delta`.
    /// Appending it to `streamingText` would print the model's notes inside the answer, which is
    /// why it was dropped instead of merged; dropping it left reasoning invisible.
    @Published public private(set) var reasoningText: String = ""

    /// Tools called during the turn on screen, in the order they started.
    ///
    /// `tool.start` and `tool.complete` are separate events and a turn can be interrupted between
    /// them, so a start with no matching complete stays `isRunning`. The cards are only *live*
    /// state: at the end of the turn they are flushed into `transcript` as `.tool` rows
    /// (`flushLiveTools`), which is what makes them survive the next resume and keeps them above
    /// the answer instead of under it.
    @Published public private(set) var liveTools: [LiveTool] = []

    public struct LiveTool: Identifiable, Equatable {
        /// `tool_id` from the wire — the identity `tool.complete` matches against.
        public let id: String
        public var name: String
        public var input: String
        public var output: String?
        public var isRunning: Bool
        public var durationMS: Int?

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
    /// The tail of the cache's write chain. Writes are chained rather than merely spawned: two
    /// snapshots fired a moment apart (a resume, then a turn completing) must land in the order the
    /// host produced them, or the older copy would win the race to the file.
    private var cacheWriteTask: Task<Void, Never>?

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

    @Published public var draft: String = ""
    /// Picked but not yet sent. Held locally so a cancelled composer leaves nothing on the host.
    @Published public private(set) var pendingAttachments: [PendingAttachment] = []
    @Published public private(set) var sending = false

    /// Set when a send failed, so the UI can offer "retry" instead of losing the draft.
    @Published public private(set) var lastSendError: String?

    private let client: GatewayClientProtocol
    private var eventTask: Task<Void, Never>?
    /// The slow clock that asks the host what the bots nobody is looking at have said.
    private var unreadSweepTask: Task<Void, Never>?
    /// Bumped whenever the selected bot changes. An in-flight `session.list` compares it before
    /// publishing, so a slow answer for the bot we left cannot overwrite the bot we are on.
    private var botEpoch = 0
    /// The same rule for the composer's model pill: one counter per `loadModelLabel` call, and an
    /// answer is published only by the newest one. Two bots means two catalogue reads in flight, and
    /// the slower one arriving last used to print bot A's model on bot B's pill.
    private var modelLabelEpoch = 0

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
    public var deviceName: String = ProcessInfo.processInfo.hostName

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
    public init(client: GatewayClientProtocol,
                hostName: String = "dunebot",
                cache: DuneCacheStore? = nil,
                localReactions: ReactionLocalStore? = nil) {
        self.client = client
        self.hostName = hostName
        self.diskCache = cache ?? DuneCacheStore(host: hostName)
        self.reactionLocal = localReactions ?? ReactionLocalStore(key: Self.defaultReactionLocalKey)
        // A default only applies to a key nobody wrote: `defaults.bool(forKey:)` answers `false`
        // for an unset key, which would ship reasoning and tool output hidden on first launch.
        let defaults = Self.defaults
        showReasoning = defaults.object(forKey: Keys.showReasoning) as? Bool ?? true
        reasoningExpandedByDefault = defaults.object(forKey: Keys.reasoningExpanded) as? Bool ?? false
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
    }

    // MARK: Cache controls

    /// Read the stored switches and measure what is actually on disk.
    ///
    /// Cheap enough to call when the Caching screen appears, and the only place `cacheUsage` is
    /// refreshed: counting files on every turn would be I/O for a number nobody is looking at.
    public func loadCacheState() async {
        cachePreferences = await diskCache.preferences()
        cacheUsage = await diskCache.usage()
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
        cachePreferences = .standard
        cacheUsage = CacheUsage()
        if let name, !name.isEmpty { hostName = name }
    }

    /// Turn one section of the cache on or off. Turning it off deletes what it kept, in the store,
    /// before this returns — and never touches anything on the host.
    public func setCacheSection(_ section: CacheSection, enabled: Bool) async {
        cachePreferences = await diskCache.setSection(section, enabled: enabled)
        cacheUsage = await diskCache.usage()
    }

    /// Set how many chats are kept — one of `CacheChatLimit.options`; anything else lands on the
    /// nearest, because the picker and the store must never disagree about the number.
    ///
    /// Lowering it evicts immediately (chat list and transcripts both), so the Usage numbers move
    /// with the choice instead of at the next open.
    public func setCacheChatLimit(_ chats: Int) async {
        cachePreferences = await diskCache.setChatLimit(chats)
        cacheUsage = await diskCache.usage()
    }

    /// Delete everything this device cached. Switches and the limit stay as the user left them,
    /// because Reset is about storage, not preferences.
    public func resetCache() async {
        guard !cacheBusy else { return }
        cacheBusy = true
        defer { cacheBusy = false }
        await diskCache.reset()
        cacheUsage = await diskCache.usage()
        ClientLog.note("cache reset on \(hostName)", level: .info, category: "cache")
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

    /// Which path each bot's turns take, as the host answered (`GET /v1/bots/{bot}/turn`).
    ///
    /// **One bot, one path.** A bot is either the daemon's (a `harness/binding.json` on the host) or
    /// the engine's, and mixing the two would draw every reply twice and close turns the other path
    /// is still writing. The map is the enforcement: `apply(_:from:)` drops a frame whose origin is
    /// not the bot's route, so a relay `message.delta` cannot land in a harness transcript and a
    /// harness `message.done` cannot end a relay turn. Absent means `.relay`, which is every bot
    /// until the host says otherwise.
    @Published public private(set) var turnRoutes: [BotID: BotTurnRoute] = [:]

    /// Which path `bot`'s turns take. `.relay` until the host has said otherwise.
    public func turnRoute(for bot: BotID) -> BotTurnRoute { turnRoutes[bot] ?? .relay }

    /// Whether this host has an engine behind its relay socket.
    ///
    /// A host that serves harness bots and has no engine is a **supported shape**, not a degraded
    /// one: its bots are sent, streamed, cancelled and read entirely over HTTP, and the relay socket
    /// — which can never speak on such a host — must not be dialled, retried or written to. The
    /// answer is learned once from the engine's own routes (`502 engine unreachable`, or a relay that
    /// closes with the same reason), remembered per host, and never asked again.
    public enum EnginePresence: Sendable, Equatable {
        /// Nothing has said. The first launch against a host lands here, and one dial decides it.
        case unknown
        /// The engine answered: profiles, sessions, categories and rooms are its routes.
        case present
        /// The host is the daemon alone. No dial, no reconnect, no engine-only route.
        case absent
    }

    @Published public private(set) var enginePresence: EnginePresence = .unknown

    /// `GET /v1/bots` answered `harness: true`: this host lists its own bots.
    ///
    /// The daemon's own claim (`duned/src/bots_index.rs`), and the one fact that separates "the
    /// engine listed no bots" from "there is no engine to list them".
    @Published public private(set) var hostServesHarness = false

    /// Per-host, so pairing to a different host asks a different question.
    static func engineKey(_ host: String) -> String { "dunebot.engine." + host }

    /// Whether this host failed this launch with an engine-only route.
    ///
    /// One line per host, ever: a relay that cannot open is retried by its own ladder, and the log
    /// used to carry every rung of it.
    private var engineUnavailableNoted = false

    /// The engine said it is not there. Remember it, stop the socket, and never ask again.
    ///
    /// Called from the one place that can hear the answer — an engine-only RPC or the relay's own
    /// close reason — so every route that needs an engine can consult one flag instead of guessing
    /// from a failed socket.
    private func noteEngineUnavailable(_ why: String) async {
        guard enginePresence != .absent else { return }
        enginePresence = .absent
        Self.defaults.set(true, forKey: Self.engineKey(hostName))
        if !engineUnavailableNoted {
            engineUnavailableNoted = true
            ClientLog.note("this host has no engine (\(why)); its bots are served over HTTP and the "
                           + "relay is not used", level: .info, category: "connection")
        }
        // The ladder has nothing to reach. Cancelling it here is what stops the reconnect storm;
        // `applyRelayState` refuses its frames for the rest of the launch as well.
        await client.disconnect()
    }

    /// Ask the engine question again.
    ///
    /// Only a person's Retry does this: the 25-second sweep and the launch reuse the remembered
    /// answer, because one dial per press is what "remembered" is for.
    private func forgetEnginePresence() {
        enginePresence = .unknown
        engineUnavailableNoted = false
        Self.defaults.removeObject(forKey: Self.engineKey(hostName))
    }

    /// Whether `why` is the host saying "there is no engine here" rather than a network failure.
    ///
    /// The daemon answers the engine's routes `502` with `engine unreachable: …` when its engine
    /// socket is refused, and the relay closes with the same words. Both mean the same thing.
    static func meansNoEngine(_ why: String) -> Bool {
        let text = why.lowercased()
        return text.contains("engine unreachable") || text.contains("engine unavailable")
            || text.contains("(502)") || text.contains("status 502")
    }

    /// Whether a failure is the relay's absence rather than the host's: the socket is not open, so an
    /// engine-only RPC could not be sent. The host may still be answering HTTP, which is why a create
    /// that fails this way is retried on the daemon's own route instead of being reported.
    static func meansNotConnected(_ error: Error) -> Bool {
        if let gateway = error as? GatewayError, gateway == .notConnected { return true }
        let text = error.localizedDescription.lowercased()
        return text == "not connected" || text.contains("not connected")
    }

    /// Whether a bot is served by the daemon's HTTP path.
    ///
    /// Three answers, all the host's: the route it gave for this bot, membership of the roster it
    /// answered, or a host that has told us it has no engine at all (every bot it lists is then the
    /// daemon's). Only a bot none of those name falls back to the relay.
    private func harnessOwns(_ bot: BotID) -> Bool {
        guard botEvents != nil else { return false }
        if turnRoute(for: bot) == .harness { return true }
        if enginePresence == .absent { return true }
        return harnessRoster.contains { $0.id == bot }
    }

    // MARK: - Which route a capability takes

    /// The host, as `HostRoute` sees it.
    ///
    /// `.unknown` reads as `.withEngine`: the engine's answer is not in yet, the socket dial is
    /// still in flight, and `GatewayClient` parks a call made during a reconnect instead of failing
    /// it — so guessing "no engine" here would take away features from a host that has one.
    public var hostKind: HostRoute.HostKind {
        enginePresence == .absent ? .engineFree : .withEngine
    }

    /// Whether the engine (rather than the daemon's harness routes) answers for this bot.
    ///
    /// The per-bot half of the routing decision: a host route serves a bot the daemon owns, and a
    /// bot whose profile the engine holds keeps the engine's own path.
    private func engineServes(_ bot: BotID?) -> Bool {
        guard enginePresence != .absent else { return false }
        guard let bot else { return true }
        return !harnessOwns(bot)
    }

    /// Where a call for `route` goes, for this host and this bot.
    ///
    /// The one decision function. Every engine call site asks it (directly, or through
    /// `requireRoute`) rather than testing `harnessOwns` or `enginePresence` itself, so a route
    /// added to `HostRoute` is answered for by the table and nothing else has to learn about it.
    public func path(for route: HostRoute, bot: BotID? = nil) -> HostRoute.Path {
        route.path(on: hostKind, engineServed: engineServes(bot ?? selectedBotID))
    }

    /// Where a *bot-less* question goes: the roster, a create, the host's own driver logins.
    ///
    /// No bot is being addressed, so "is this bot the engine's?" has no meaning; what decides is the
    /// host. On a host with an engine the engine still answers (`profiles.create`), because that is
    /// the bot shape such a host has.
    public func hostPath(for route: HostRoute) -> HostRoute.Path {
        route.path(on: hostKind, engineServed: hostKind == .withEngine)
    }

    /// Whether `route` can be used right now, for the selected bot.
    ///
    /// The shells gate controls on this; `requireRoute` is the same question asked by a call site
    /// that is about to make the call anyway.
    public func isAvailable(_ route: HostRoute, bot: BotID? = nil) -> Bool {
        if case .unavailable = path(for: route, bot: bot) { return false }
        return true
    }

    /// How a shell should draw the control for `route` on this host.
    public func presentation(of route: HostRoute) -> HostRoute.Presentation {
        route.presentation(on: hostKind)
    }

    /// One short sentence for a capability this host cannot serve, or `nil` when it can.
    public func unavailableReason(_ route: HostRoute) -> String? {
        if case .unavailable(let reason) = path(for: route) { return reason }
        return nil
    }

    /// Refuse before dialling: the typed error a route with no path throws.
    ///
    /// `HostRouteRefusal` rather than `notConnected`, because the two read differently to a person:
    /// "the connection dropped" over a host that answered every other request is the bug the
    /// routing table exists to end.
    private func requireRoute(_ route: HostRoute, bot: BotID? = nil) throws {
        if case .unavailable = path(for: route, bot: bot) { throw HostRouteRefusal(route) }
    }

    /// Whether this capability takes the **engine's** path for `bot` — the table's answer as a Bool.
    ///
    /// For the two shapes a `switch` cannot serve: a `filter` over bots, and a `guard` at the top of
    /// a best-effort call. It is `path(for:)` with nothing added, so a capability added to the table
    /// is answered for here without a second list.
    private func isEnginePath(_ route: HostRoute, bot: BotID? = nil) -> Bool {
        if case .engine = path(for: route, bot: bot) { return true }
        return false
    }

    /// Refuse by name unless the engine is this capability's path on this host.
    ///
    /// The engine-conversation verbs below are reached only for a bot the engine serves. Asking the
    /// table first is what keeps that true: a call site cannot dial the socket without naming its
    /// capability, and a host with no engine reads a sentence instead of a dead socket. A typed
    /// helper that named no capability is how a soul save reported a failure over a route that
    /// worked — the helpers are now `HostRoute.engineMethods`, and this is the door they come by.
    private func requireEngineRoute(_ route: HostRoute, bot: BotID? = nil) throws {
        guard isEnginePath(route, bot: bot) else { throw HostRouteRefusal(route) }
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
        defer { if refresh { hostCheckRunning = false } }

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

    /// Connect, then learn the bots, then read the selected bot's sessions.
    ///
    /// The order is the contract: every session row is scoped to one profile, so a list fetched
    /// before the bot is known would have to be thrown away (or worse, shown).
    public func start() async {
        if let inFlight = startTask {
            await inFlight.value
            return
        }
        let pass = Task { [weak self] in
            guard let self else { return }
            await self.performStart()
        }
        startTask = pass
        await pass.value
        startTask = nil
    }

    private func performStart() async {
        connection = .connecting
        // A fresh dial is a fresh set of questions: the launch gate reads these as the app's own
        // "usable yet", and a reconnect that inherited the last session's answer would open the
        // gate on a roster that has not been read yet.
        rosterAnswered = false
        sessionsAnswered = false
        lastHostReprobeAt = .distantPast
        // **The host first, over HTTP.** `GET /v1/health` is the one route that answers on a host
        // with no engine, and answering it is what "connected" means. The relay socket used to be
        // the gate, and a harness-only host never sends `gateway.ready` — so pairing ended in
        // "Not connected" over a host that had just answered. This answer stands for the rest of the
        // session: `applyRelayState` never writes over it, and only a failed health probe of its own
        // can take it back.
        hostReachable = await probeHost()
        if hostReachable { connection = .connected }
        // What this host said about its engine last time. A host that answered "there is none" is
        // never dialled again: the answer is per host and is only ever set by the host's own routes.
        enginePresence = Self.defaults.bool(forKey: Self.engineKey(hostName)) ? .absent : .unknown
        engineUnavailableNoted = false
        // The device's own marks and pins, before the roster asks about them: the read is where a
        // bot's unread count comes from, and asking without them would draw every badge as zero and
        // then correct it a moment later.
        loadBotActivity()
        loadLastRead()
        loadRoomReadSeq()
        loadHiddenBots()
        loadPinnedBots()
        // **The roster before the socket.** `GET /v1/bots` is one HTTP read (13 ms measured on a
        // host with no engine) and it is the only bot list such a host can give. It used to be read
        // *after* the relay was dialled, and `profiles.list` waits for a reconnection that a
        // harness-only host never completes — so the roster sat behind a call that could not answer
        // and the launch audit printed `bots=0` over a host that had a bot.
        await loadHarnessRoster()
        // Ask the host whether it has a socket at all before dialling one. A direct host answers
        // `"ws": false`, and dialling anyway cost five backoff attempts on every launch — the
        // reconnect storm in the log and the slow first screen that came with it.
        if let client = botEvents, let socket = try? await client.healthSocket(), socket == false {
            await noteEngineUnavailable("this host has no relay: /v1/health answered ws: false")
        }
        // The relay stays for engine bots: their sessions, transcripts and prompts are the socket's.
        // Its failure is a fact about that channel, not about the host — and on a host that has told
        // us it has no engine, it is not dialled at all.
        if enginePresence != .absent {
            do {
                try await client.connect()
                if !hostReachable { connection = .connected }
            } catch {
                if !hostReachable {
                    connection = .failed(error.localizedDescription)
                    ClientLog.note("connect to \(hostName) failed: \(error.localizedDescription)",
                                   level: .error, category: "connection")
                    // A cold start can lose this race against the phone's own network stack. The
                    // failure is reported now rather than after a hidden retry loop; the probe
                    // keeps asking in the background and finishes the boot if the host appears.
                    scheduleLaunchRecovery()
                    return
                }
                if Self.meansNoEngine(error.localizedDescription) {
                    await noteEngineUnavailable(error.localizedDescription)
                }
                ClientLog.note("relay channel unavailable (\(error.localizedDescription)); "
                               + "the host answered /v1/health, so the app is connected "
                               + "and harness bots are served over HTTP",
                               level: .info, category: "connection")
            }
        } else {
            ClientLog.note("relay not dialled: this host has no engine, every bot it lists is "
                           + "served over HTTP", level: .info, category: "connection")
        }
        // A host that did not answer health has not been reached, whatever channel it would have
        // used. The engine-free arm never dials a socket, so on that host there is no `catch` to
        // report the failure — and the launch then read a roster it could not get and left the
        // chip at "connecting" for the rest of the session. An open socket still wins: it is proof
        // the process is up, and `applyRelayState(.open)` promotes health as soon as it speaks.
        if !hostReachable, !connection.isLive {
            connection = .failed("\(hostName) is not answering. Check that it is reachable, "
                                 + "then try again.")
            ClientLog.note("launch reached nothing for \(hostName): /v1/health did not answer",
                           level: .error, category: "connection")
            scheduleLaunchRecovery()
            return
        }
        await observeEvents()
        await loadBots()
        // After the roster, because a category heading with no bots to put in it is a heading
        // nobody can act on — and because connect/reconnect is the moment the other device's
        // new groups have to appear on this one.
        await loadBotCategories()
        await loadModelLabel()
        // What this host is, and whether a newer one exists. After the roster because it is the
        // least urgent thing on the screen, and because a launch that cannot reach the feed must
        // not delay a conversation.
        await checkHostUpdate()
        await loadSessions()
        startUnreadSweep()
    }

    /// `GET /v1/health` through the HTTP client's own endpoint.
    ///
    /// One bearer, one base URL, the same ticket rule as every other bridge call. A model with no
    /// HTTP client injected (the unpaired preview, a test) has only the socket to ask, and the
    /// socket's own outcome decides `connection` exactly as before.
    private func probeHost() async -> Bool {
        guard let botEvents else { return false }
        do {
            return try await botEvents.health()
        } catch {
            ClientLog.note("health probe failed: \(error.localizedDescription)",
                           level: .warning, category: "connection")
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
    private func scheduleLaunchRecovery() {
        guard launchRecoveryTask == nil else { return }
        launchRecoveryGeneration &+= 1
        let generation = launchRecoveryGeneration
        launchRecoveryTask = Task { [weak self] in
            guard let self else { return }
            defer {
                // Only the current probe clears the slot. A cancelled one that wakes after its
                // replacement was scheduled must leave that one its handle.
                if self.launchRecoveryGeneration == generation { self.launchRecoveryTask = nil }
            }
            let deadline = Date().addingTimeInterval(Self.launchRecoveryWindow)
            while Date() < deadline, !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Self.launchRecoveryBeat))
                guard !Task.isCancelled else { return }
                if self.connection.isLive { return }
                // A pass that began after this probe (a Retry, a foreground return) owns the
                // question now; do not race it with a second dial.
                if self.startTask != nil { continue }
                let reachable = await self.probeHost()
                // The probe can take seconds; a window that closed or a person who disconnected
                // while it was out is an answer, and this task must not dial over it.
                guard !Task.isCancelled else { return }
                guard reachable else { continue }
                await self.start()
                if self.connection.isLive { return }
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
    private func applyRelayState(_ state: TransportState) {
        // A host that has told us it has no engine: the relay has nothing to reach, so its ladder
        // is not reported, not retried and not logged. The one line was said when the host was
        // asked (`noteEngineUnavailable`); repeating it per attempt was the reconnect storm in the
        // owner's log.
        if enginePresence == .absent {
            if case .open = state {
                hostReachable = true
                connection = .connected
            }
            return
        }
        switch state {
        case .open:
            hostReachable = true
            connection = .connected
        case .connecting:
            // A dial is not evidence about the host; it speaks only when nothing else has.
            guard !hostReachable else { return }
            connection = .connecting
        case .reconnecting(let attempt):
            // The line that explains every "it stopped answering": the socket dropped and is being
            // retried, and how many times. Logged either way — it is the socket's own diary.
            ClientLog.note("socket reconnecting (attempt \(attempt))", level: .warning, category: "connection")
            guard !hostReachable else {
                // Nothing to reconnect *to*: this host answered health, so its bots are served over
                // HTTP and the ladder is a second channel retrying in the background. Ask the host
                // once whether that is still true rather than painting a banner nobody can clear.
                scheduleHostReprobe()
                return
            }
            connection = .reconnecting(attempt: attempt)
        case .closed, .idle:
            // A clean close is `disconnect()`'s own doing and carries no claim about the host.
            break
        case .failed(let why):
            // The engine is not there. That is the answer the whole host shape turns on, so it is
            // recorded once and the ladder is cancelled rather than climbing over a socket that can
            // never speak.
            if Self.meansNoEngine(why) {
                Task { [weak self] in await self?.noteEngineUnavailable(why) }
                return
            }
            ClientLog.note("socket failed: \(why)", level: .error, category: "connection")
            guard !hostReachable else {
                // The host answered a moment ago, so this failure is the socket's. Health is what
                // decides a host that has really gone — and it is the only thing allowed to turn a
                // working app into a "Not connected" one.
                scheduleHostReprobe()
                return
            }
            connection = .failed(why)
        }
    }

    /// Ask the one question that decides the connection, after the socket has complained.
    ///
    /// Only a host that has stopped answering `/v1/health` is unreachable, and a real outage must
    /// still say so and still offer Retry — that is what this is for. It is not a second poll: one
    /// probe per `hostReprobeInterval`, so a ladder failing every two seconds cannot put a request
    /// per attempt on the wire and a live host never sees a state change from it.
    private static let hostReprobeInterval: TimeInterval = 10
    private var lastHostReprobeAt = Date.distantPast

    private func scheduleHostReprobe() {
        guard hostReachable else { return }
        let now = Date()
        guard now.timeIntervalSince(lastHostReprobeAt) >= Self.hostReprobeInterval else { return }
        lastHostReprobeAt = now
        Task { [weak self] in
            guard let self else { return }
            if await self.probeHost() {
                // Still there: the socket's trouble is the socket's, and nothing on screen changes.
                return
            }
            self.hostReachable = false
            self.connection = .failed("\(self.hostName) is not answering. Check that it is "
                                      + "reachable, then try again.")
            ClientLog.note("host unreachable after a socket failure: \(self.hostName)",
                           level: .error, category: "connection")
        }
    }

    public func stop() async {
        eventTask?.cancel()
        eventTask = nil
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
        await client.disconnect()
        connection = .offline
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

    /// Start the sweep. Idempotent: two windows on one `AppModel` must not double the poll rate.
    public func startUnreadSweep() {
        guard unreadSweepTask == nil else { return }
        unreadSweepTask = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                if await self.transportIsUp() { await self.loadBotPreviews() }
                else if self.hostReachable { await self.refreshHarnessRoster() }
                await self.noteWireSilence()
                try? await Task.sleep(for: .seconds(Self.unreadSweepInterval))
            }
        }
    }

    /// Whether the socket itself is up, not just whether this window's last report said it was.
    ///
    /// `connection` is this model's copy of the transport's state, updated from the socket's own
    /// events; the copy is a frame behind whenever the wire dies. A sweep that lands in that frame
    /// saw `connected` and woke a refresh whose only possible answer was "not connected" — that is
    /// the pair of lines in the owner's log (`sweep saw a newer host message` above
    /// `transcript refresh failed`), five times across an hour. The actor's `state` is written by
    /// the pump that carries the close, so it is the authority: a disconnected transport is not
    /// swept at all, which also stops the poll from spending a 25-second tick on a request that
    /// cannot be sent.
    private func transportIsUp() async -> Bool {
        guard connection.isLive else { return false }
        // `switch` rather than `if case … = await`: the actor's state is the authority, so it is
        // read (and awaited) once, after the cheap local check.
        switch await client.state {
        case .open: return true
        default: return false
        }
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
        // A short name, not the payload: the rows carry the words, this is a diagnostic line.
        lastWireEventLabel = String(describing: event).prefix(80).description
        silenceReported = false
        silenceReadBack = false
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
        // **A harness bot's turn is not on the socket.** Its words arrive on
        // `GET /v1/bots/{bot}/events`, so this clock — which counts socket frames — reads a stream
        // that is answering perfectly as "no socket event for 52s" and blames the wrong wire.
        //
        // It used to answer that by re-dialling the events route, which is how a 20-second quiet
        // turn became a 30-second one: the new dial landed after the daemon had published the turn's
        // frames with nobody attached, so the words were gone and the app drew them a transcript read
        // later. **Quiet is not dead.** The events stream carries a comment line every ten seconds
        // and re-dials itself only when *that* stops (`BotEventsClient.heartbeatTimeout`); here the
        // silence is noted, once, and nothing else is done.
        if let bot = selectedBotID, harnessOwns(bot), botEvents != nil {
            if !silenceReported {
                silenceReported = true
                ClientLog.note("no frame on GET /v1/bots/\(bot)/events for \(Int(quiet))s while a turn runs "
                               + "— the turn is still working; the stream stays open (its heartbeat is the "
                               + "liveness check, not this clock)", level: .info, category: "session")
            }
            return
        }
        if !silenceReported {
            silenceReported = true
            ClientLog.note("no socket event for \(Int(quiet))s while a turn runs "
                           + "(last: \(lastWireEventLabel); wire: \(connection.label))",
                           level: .warning, category: "connection")
        }
        // Never during a compaction or a submit in flight: both are deliberate silence with their own
        // notice, and both would be made worse by a read landing under them. One read per stall —
        // `silenceReadBack` is cleared by the next frame, so the *next* stall may ask again.
        guard !isCompressing, !sending, !silenceReadBack, let sid = selectedSessionID else { return }
        silenceReadBack = true
        ClientLog.note("the wire has been quiet for \(Int(quiet))s with \(sid) on screen: "
                       + "asking the host whether the turn is over",
                       level: .info, category: "session")
        let read = await refreshTranscript(sid)
        if !read {
            await followMovedConversation(insteadOf: sid)
        }
    }

    // MARK: Sessions

    /// Read the bot directory (Dunebot profiles) and settle on a default selection.
    ///
    /// Not fatal on failure: an older host answers `session.list` but not `profiles.list`, and one
    /// unscoped list is still better than a dead window. The reason is kept in `botsError` so the
    /// bot pane can say what happened instead of implying this host has no bots.
    public func loadBots() async {
        botsLoading = true
        // Both exits are an answer: a roster, or a reason there is none. The launch gate wants the
        // arrival, not the verdict — a failed read is handled by its own phase.
        defer {
            botsLoading = false
            rosterAnswered = true
        }
        // **Two sources, merged — the daemon's first.** The engine answers `profiles.list` over the
        // relay; the host answers `GET /v1/bots` over HTTP whether or not an engine exists. Neither
        // may replace the other: a mixed host serves both, and a host with no engine serves only the
        // second. A bot the roster names is a harness bot, and its turn route is the roster's
        // answer, not a guess.
        //
        // The order is the fix for the launch audit's `bots=0`: `profiles.list` **waits for a
        // reconnection** when the relay is not up (`GatewayClientActor.perform`), and a host with no
        // engine never completes one — so a roster read placed after it never happened, and the pane
        // chose its empty state over a host that had a bot. Read the daemon's list first, publish it,
        // then merge whatever the engine adds.
        let roster = await readHarnessRoster()
        if !roster.isEmpty {
            bots = Self.mergeBots(engine: [], harness: roster)
            botsError = nil
            applyHarnessRoster(roster)
        }
        var engine: [Bot] = []
        var engineError: Error?
        // Not asked at all when the host has said it has no engine: `profiles.list` is the
        // capability's engine path (`HostRoute.botsList` with no bot in hand), and on that host the
        // table answers `.host` — the daemon's own list, which was just read above.
        if case .engine = hostPath(for: .botsList) {
            do {
                engine = try await client.listBots()
                enginePresence = .present
            } catch {
                // A `502 engine unreachable` is not a bot-list failure: it is the host saying what
                // it is. Painting it as `botsError` over a list the daemon answered would be the
                // app blaming the wrong thing; only a real failure to read goes in the error slot.
                if Self.meansNoEngine(error.localizedDescription) {
                    await noteEngineUnavailable(error.localizedDescription)
                } else {
                    engineError = error
                }
            }
        }
        let merged = Self.mergeBots(engine: engine, harness: roster)
        if !merged.isEmpty {
            bots = merged
            botsError = nil
            await diskCache.storeBots(merged)
        } else if let engineError {
            botsError = engineError.localizedDescription
            ClientLog.note("profiles.list failed: \(engineError.localizedDescription)",
                           level: .error, category: "bots")
            // Read-through: a host that cannot answer does not mean the user has no bots. Draw the
            // last roster this device saw, with `botsError` still set so the list can say it is the
            // cached copy rather than pretending the host just answered.
            if bots.isEmpty, let cached = await diskCache.chatList(), !cached.bots.isEmpty {
                bots = cached.bots.map(\.bot)
                applyCachedPreviews(cached)
                ClientLog.note("drawing \(bots.count) cached bots for \(hostName)",
                               level: .info, category: "cache")
            }
        }
        if !roster.isEmpty { applyHarnessRoster(roster) }
        if selectedBotID == nil || !bots.contains(where: { $0.id == selectedBotID }) {
            // [B2 bootstrap] The first roster after a cold start picks a bot to draw; nothing is
            // on screen to be moved, and the branch cannot fire while a bot is selected.
            selectedBotID = Self.defaultBot(in: bots, hostName: hostName)?.id
        }
        // The bot list's third line belongs to the list, so it is loaded with the list: a caller that
        // only knows about `loadBots` (connect, a pull-to-refresh) still gets it, which is exactly
        // what the desktop app was missing.
        await loadBotPreviews()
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
        guard let events = botEvents else { return [] }
        let marks: [String: Double] = lastRead.reduce(into: [:]) { into, pair in
            into[pair.key] = pair.value.timeIntervalSince1970
        }
        do {
            let document = try await events.roster(since: marks)
            hostServesHarness = document.harness
            for row in document.bots {
                // Remembered in both places: this model draws by `turnRoutes`, and the client must
                // not ask `GET /v1/bots/{bot}/turn` a question the roster already answered.
                turnRoutes[row.id] = .harness
                await events.rememberRoute(.harness, for: row.id)
            }
            return document.bots
        } catch BotEventsError.notHarnessBacked {
            return []
        } catch {
            ClientLog.note("GET /v1/bots failed: \(error.localizedDescription)",
                           level: .info, category: "bots")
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
        bots = Self.mergeBots(engine: [], harness: roster)
        return roster
    }

    /// One list from two answers. The engine's order is kept; a harness-only bot is appended; a bot
    /// both name keeps the engine's label and description (they are the host's own words) and takes
    /// the binding's model and persona, which are the only authority a harness bot has.
    static func mergeBots(engine: [Bot], harness: [HarnessBot]) -> [Bot] {
        var merged = engine
        for row in harness {
            guard let index = merged.firstIndex(where: { $0.id == row.id }) else {
                merged.append(row.bot)
                continue
            }
            let existing = merged[index]
            merged[index] = Bot(id: existing.id,
                                name: existing.name,
                                // A label the engine sent that says more than the id is a real name;
                                // one that merely repeats the id is no name at all, and the roster's
                                // is used instead.
                                displayName: existing.displayName == existing.id
                                    ? row.bot.displayName : existing.displayName,
                                label: existing.label,
                                avatarInitials: existing.avatarInitials,
                                description: existing.description,
                                model: row.model ?? existing.model,
                                persona: row.persona ?? existing.persona,
                                // The roster is the authority for a harness bot's group, including
                                // clearing it: `nil` here means Uncategorized, not "unchanged".
                                category: row.category)
        }
        return merged
    }

    /// Paint what the roster says: the third line, the stamp, and the badge.
    ///
    /// Called on every roster read (launch, reconnect, the sweep), so the values are written, not
    /// merged — the route's answer is a snapshot of this bot's conversation.
    private func applyHarnessRoster(_ roster: [HarnessBot]) {
        harnessRoster = roster
        harnessUnread = roster.reduce(into: [:]) { into, row in into[row.id] = row.unread }
        for row in roster {
            if let line = row.previewLine { botPreviews[row.id] = line }
            if let at = row.lastAt {
                recordActivity(for: row.id, at: at)
                noteRemoteActivity(for: row.id, at: at)
                botPreviewTimes[row.id] = at
            }
            // The bot on screen has been read by definition: the answer was counted against a mark
            // taken before `noteRemoteActivity` moved it for the visible bot.
            if row.id == visibleBotID {
                unreadCounts[row.id] = 0
                unreadBots.remove(row.id)
                continue
            }
            unreadCounts[row.id] = row.unread
            if row.unread > 0 { unreadBots.insert(row.id) } else { unreadBots.remove(row.id) }
        }
    }

    /// Read the host's roster again — the sweep's own tick when the relay is not up.
    ///
    /// On a harness-only host `transportIsUp()` is false (there is no socket to be up), so the
    /// 25-second clock that keeps every other bot's preview and badge current used to do nothing at
    /// all. This is that clock's other arm: one HTTP read, the same painting `loadBots` does.
    public func refreshHarnessRoster() async {
        let roster = await readHarnessRoster()
        guard !roster.isEmpty else { return }
        applyHarnessRoster(roster)
    }

    /// Paint the cached third lines and times for any bot the host has not covered.
    ///
    /// Unread counts are deliberately *not* applied: a badge is a claim about right now, and a
    /// cached one would announce messages that may already have been read on another device.
    private func applyCachedPreviews(_ document: CachedChatList) {
        for (bot, preview) in document.previews where botPreviews[bot] == nil {
            if let line = Self.previewLine(preview.text) { botPreviews[bot] = line }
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
        // The transport question comes first: a bot the roster has not named yet would otherwise be
        // asked of the engine, and on a host with no engine that request is the "bad response" the
        // owner saw. `GET /v1/bots/{bot}/turn` answers without an engine (200 harness / 404 engine).
        if let bot, botEvents != nil, turnRoutes[bot] == nil {
            await resolveTurnRoute(for: bot)
        }
        // A harness bot has no engine session list. `session.list` is the engine's, and asking it on
        // a host with no engine answered "bad response from the server" over a bot that was working.
        // Its conversation is the one the daemon stores, so the list is that one row.
        if let bot, case .host = path(for: .sessionsList, bot: bot) {
            guard epoch == botEpoch else { return }
            let session = BotEventsClient.transcriptSession(for: bot)
            sessions = [SessionSummary(id: session,
                                       title: selectedBot?.displayName ?? bot,
                                       updatedAt: botPreviewTimes[bot],
                                       preview: botPreviews[bot],
                                       running: runningSessions.contains(session),
                                       messageCount: historyTotal)]
            return
        }
        // No engine, no `session.list`: it is the engine's route, and on a host without one it is a
        // request that can only wait for a reconnection that never comes.
        guard case .engine = path(for: .sessionsList, bot: bot) else {
            guard epoch == botEpoch else { return }
            sessions = []
            return
        }
        do {
            let loaded = try await client.listSessions(limit: 50, profile: bot, includeHidden: true)
            // Rows requested for the bot we have since left are *another bot's* sessions. Landing
            // them under this name is exactly the mix the switcher exists to prevent.
            guard epoch == botEpoch else { return }
            sessions = loaded
        } catch {
            guard epoch == botEpoch else { return }
            // A silent gateway must not look like "no sessions" — surface it. But a failed
            // `session.list` is *the engine's* list, not the connection's: a host with no engine
            // answers `/v1/health` and simply has nothing on this route, and painting that as
            // "not connected" is the bug this whole funnel exists to stop. Health decides the
            // connection; the failure is still logged, and the launch gate still sees it answered.
            if !hostReachable {
                connection = .failed("could not load sessions: \(error.localizedDescription)")
            }
            ClientLog.note("session.list failed for \(bot ?? "no profile"): \(error.localizedDescription)",
                           level: .error, category: "sessions")
        }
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

    /// Read every bot's newest message. `loadBotPreviews` is what callers use.
    private func readPreviews(force: Bool) async {
        let ids = bots.map(\.id)
        guard !ids.isEmpty else { return }
        // The engine's preview feed is the relay's. A host whose socket is not up has nothing to read
        // there, and a harness host's roster (just merged by `loadBots`) is the answer instead —
        // asking anyway produced one "not connected" warning per sweep over a working host.
        guard await transportIsUp() else { return }
        if previewsInFlight && !force { return }
        previewsInFlight = true
        defer { previewsInFlight = false }

        // First source: the bridge, which reads the host's own message table and answers every
        // bot in one request. It is the *newest* message whatever role wrote it — the gateway's
        // `session.list` preview is the first **user** message of the session (a title stand-in),
        // which is why a row built from it repeated the opening request for days.
        var covered: Set<String> = []
        // The marks travel with the request: the host counts what it wrote after them, in the same
        // read that produces the third line. A bot this device has never opened has no mark, and
        // `noteRemoteActivity` seeds one on first sight — so a fresh install does not badge every
        // row (the same rule the unread dot already follows).
        let marks: [String: Double] = lastRead.reduce(into: [:]) { into, pair in
            if ids.contains(pair.key) { into[pair.key] = pair.value.timeIntervalSince1970 }
        }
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
        if let cached = await diskCache.chatList() { applyCachedPreviews(cached) }

        var feed: BotPreviewFeed?
        do {
            feed = try await client.botPreviews(since: marks)
        } catch {
            ClientLog.note("bots.previews failed: \(error.localizedDescription)",
                           level: .warning, category: "sessions")
        }

        // Older than an answer this list already has: it was computed before that one and knows
        // less, so it is dropped whole rather than merged field by field.
        var fromBridge: [String: BotConversationPreview] = [:]
        if let feed, requestID >= previewsAppliedID {
            previewsAppliedID = requestID
            unreadCounts = feed.unread.filter { ids.contains($0.key) }
            fromBridge = feed.previews
        } else if feed != nil {
            fromBridge = feed?.previews ?? [:]
        }
        // A harness bot is not in the engine's feed at all, so the line above would have emptied its
        // badge and its exact count. The roster's own numbers go back on top, unchanged.
        for (bot, count) in harnessUnread where ids.contains(bot) {
            unreadCounts[bot] = bot == visibleBotID ? 0 : count
        }

        // Write-through after the host answered, and read-through when it did not: the third line
        // is the one piece of the list that is expensive to fetch (one request per bot on a host
        // without the bridge route), so it is worth keeping between launches.
        if let feed {
            let rows = feed.previews.filter { ids.contains($0.key) }
            let unread = feed.unread.filter { ids.contains($0.key) }
            await diskCache.storePreviews(rows.mapValues { CachedPreview($0) }, unread: unread)
        } else if let cached = await diskCache.chatList() {
            applyCachedPreviews(cached)
        }
        // The third line and the order still apply from a stale answer — they are text and time,
        // not a claim about how much is waiting.
        if !fromBridge.isEmpty {
            for (bot, preview) in fromBridge where ids.contains(bot) {
                covered.insert(bot)
                let line = Self.previewLine(preview.text)
                if let line { botPreviews[bot] = line }
                // The host's own timestamp for the newest message, so both devices order the list
                // the same way. Ordering by local activity meant a reply read on the phone never
                // moved that bot up on the Mac.
                if let at = Self.seconds(preview.timestamp) {
                    recordActivity(for: bot, at: at)
                    noteRemoteActivity(for: bot, at: at)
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

        // Second source, for the bots the bridge did not cover (an older bridge, or a profile with
        // no conversation row yet): the gateway's coarse preview, which is still better than an
        // empty third line. A harness bot is skipped: `session.list` is the engine's, and the roster
        // has already answered for it.
        let wanted = ids.filter {
            !covered.contains($0) && isEnginePath(.sessionsList, bot: $0)
                && (force || botPreviews[$0] == nil)
        }
        guard !wanted.isEmpty else { return }
        let client = self.client
        let batch = 4
        var start = 0
        while start < wanted.count {
            let chunk = Array(wanted[start ..< min(start + batch, wanted.count)])
            start += batch
            await withTaskGroup(of: (String, SessionSummary?).self) { group in
                for bot in chunk {
                    group.addTask {
                        let rows = try? await client.listSessions(limit: 1,
                                                                 profile: bot,
                                                                 includeHidden: true)
                        return (bot, rows?.first)
                    }
                }
                for await (bot, row) in group {
                    guard let row else { continue }
                    // A bot that answers nothing keeps whatever it had: absence is not "empty".
                    if let line = Self.previewLine(row.preview) { botPreviews[bot] = line }
                    if let at = row.updatedAt {
                        recordActivity(for: bot, at: at)
                        noteRemoteActivity(for: bot, at: at)
                        botPreviewTimes[bot] = at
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
            let read = await self.refreshTranscript(sid)
            if !read {
                // The id on screen does not resolve any more: the host moved this bot's
                // conversation, and the reply whose event could not be placed is in the new one.
                await self.followMovedConversation(insteadOf: sid)
            }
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
        // The transport after the cheap checks: a harness bot is served over HTTP, an engine bot
        // needs the socket, and a refresh woken with neither can only fail. Written as an `if`
        // rather than `harnessOwns(bot) || await transportIsUp()` because `await` may not appear in
        // `||`'s autoclosure.
        if !harnessOwns(bot) {
            guard await transportIsUp() else { return }
        }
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
        if enginePresence == .absent { await refreshHarnessRoster() }
        // Coming back to the app is the moment a turn that ended while it was away shows up here.
        // The transcript read below is deliberately skipped while this window believes a turn is
        // running (`reconcileOpenChatWithHost`), so the spinner has to be settled first or the
        // foreground would keep a thinking badge over an answer already on the host.
        if let bot = selectedBotID, harnessOwns(bot) {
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
        guard harnessOwns(bot), let events = botEvents else { return }
        // A submit in flight has set `isStreaming` but has not necessarily claimed its turn on the
        // host yet: asking now can answer `running: false` about the *previous* turn and clear a
        // spinner that belongs to the message being posted. The after-send call passes
        // `evenWhileSending` because by then the POST has answered (a claim, or a refusal).
        guard evenWhileSending || !sending else { return }
        guard let status = try? await events.turnStatus(bot: bot) else { return }
        guard selectedBotID == bot else { return }

        // A turn *is* running. This pane may have been showing another bot while it streamed, and
        // the daemon's event ring holds 256 frames — a chatty turn rolls them over in seconds — so
        // coming back to a bot that is answering gave a blank pane with no badge and no words until
        // the next live frame, which for a long tool call is minutes. The host keeps the running
        // answer outside that ring for exactly this read: say the turn is live, and put back what it
        // has said so far. Only into an empty bubble, so a pane that already has the words is not
        // folded onto itself.
        if status.running {
            if !sending { isStreaming = true }
            if let sid = selectedSessionID { runningSessions.insert(sid) }
            if streamedText.isEmpty, let live = status.text, !live.isEmpty {
                setStreamed(live)
                ClientLog.note("GET /v1/bots/\(bot)/turn resumed a live turn with \(live.count) characters",
                               level: .info, category: "session")
            }
            return
        }

        guard isStreaming || !runningSessions.isEmpty else { return }

        // Keep what this window already received: the host may not have persisted the answer yet,
        // and a foreground that dropped the visible words would be the bug this replaces. The row
        // append dedupes against what this turn already wrote.
        let finalText = streamedText
        if !finalText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            appendAssistantRow(id: "recovered-\(bot)-\(UUID().uuidString)",
                               text: finalText, at: Date())
        }
        flushLiveTools()
        setStreamed("")
        reasoningText = ""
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
        // A person pressing Retry is the one moment the remembered "no engine" is asked again: an
        // engine installed on the host since the last launch must not stay invisible for ever. One
        // dial settles it again, one way or the other.
        forgetEnginePresence()
        let previous = selectedSessionID
        await start()
        // `start()` swallows its own connect error into `connection`, so without this the resume
        // ran against a socket that had never come up — and painted the socket's failure as a
        // session that could not be opened.
        guard connection.isLive else { return }
        if let previous, sessions.contains(where: { $0.id == previous }) {
            await select(previous)
        }
    }

    /// Bring the wire up now instead of waiting out the reconnect backoff.
    ///
    /// Two callers know something is late before the transport does: a resume that died with the
    /// socket, and a notification about a reply this app has not drawn yet. Both used to sit through
    /// the ladder's pause (up to 30 s between attempts) because nothing outside the transport could
    /// shorten it — which is the delay behind "the message arrives after its notification".
    ///
    /// Returns whether the wire is up; `state` is read back from the client rather than from the
    /// event stream, which may not have delivered `.ready` yet.
    @discardableResult
    public func connectNow(reason: String) async -> Bool {
        if connection.isLive { return true }
        ClientLog.note("dialling now (\(reason); \(connection.label))", level: .info, category: "connection")
        await client.retryNow()
        let wire = await client.state
        if case .open = wire {
            connection = .connected
            // A reconnect is usually a restarted host — the one moment the running version can
            // change while the app stays open, so the update row is re-read here.
            await checkHostUpdate()
            return true
        }
        return false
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
        let line = text
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty }
        guard let line, !line.isEmpty else { return nil }
        return String(line.prefix(120))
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
        guard openingBotID != botID else { return false }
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
        // An engine bot has no child to warm; the route would 404 and this would be a wasted call
        // per open.
        guard harnessOwns(botID) else { return }
        let now = Date()
        if let asked = prewarmedAt[botID], now.timeIntervalSince(asked) < Self.prewarmRepeatWindow {
            return
        }
        prewarmedAt[botID] = now
        Task { [weak self] in
            guard let self else { return }
            do {
                try await self.client.prewarmBot(botID)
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
            return await inFlight.value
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
            self.openFailure = OpenFailure(botID: botID,
                                           message: "the host has not answered in "
                                                    + "\(Int(Self.openDeadline))s",
                                           timedOut: true)
        }
        let opened = await work.value
        watchdog.cancel()
        // A newer open owns the state now: its own `openNow` will clear what it set.
        guard generation == openGeneration else { return opened }
        openTask = nil
        isOpeningConversation = false
        openingBotID = nil
        openStartedAt = nil
        if let opened {
            // It answered after all, possibly after the deadline: take the sentence away.
            openFailure = nil
        } else if !work.isCancelled {
            // Not a cancellation: the host answered, and refused. The reason is already in
            // `lastSendError` (see `reportOpenFailure`).
            openFailure = OpenFailure(botID: botID,
                                      message: lastSendError ?? "the conversation could not be opened",
                                      timedOut: false)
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
        // The pill is part of the pane, and the pane was just reset with it. Two steps, in this
        // order: put back what is remembered for this bot (synchronous, so the switch never shows
        // the fallback word when an answer is already known), then re-read from the host.
        applyCachedModelName(for: resolved)
        // This used to be missing on this door alone, so switching bots left the previous bot's
        // model printed until something else happened to refresh it.
        await loadModelLabel()
        // Picking a bot is picking a different conversation: the room it is replacing must not come
        // back when the next launch restores the pane.
        activeRoom = nil
        if let resolved { restoreConversation(for: resolved) }
        await loadSessions()
        // The bot's turn path decides which transport feeds this pane; the stream follows the
        // selection so one bot is subscribed at a time (see `syncTurnStream`).
        if let resolved { await syncTurnStream(bot: resolved) }
        // Back to a harness bot: the cards its turn is still blocked on, as they were. A relay bot
        // keeps whatever `select`'s resume put there.
        if let resolved, turnRoute(for: resolved) == .harness {
            pendingRequests = harnessPending[resolved] ?? []
        }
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
        // The *socket*, not just the pairing: this sweep warms conversations with `session.resume`,
        // which is the engine's call. A harness-only host is connected (`hostReachable`) with no
        // relay up, and its bots' transcripts are read on open over HTTP — there is nothing here to
        // warm and no engine to ask.
        guard await transportIsUp(), bots.count > 1, !isPrefetching else { return }
        // The two calls this sweep makes are the engine's: the live-session read that decides what
        // is already somebody's pane, and the release that follows it. Both are asked of the table.
        guard isEnginePath(.sessionsList), isEnginePath(.sessionClose) else { return }
        // A sweep is a convenience; an open is what the person asked for. Never start one behind an
        // open, and never begin one at all while the screen is not idle.
        guard openingBotID == nil, !Task.isCancelled else { return }
        isPrefetching = true
        defer { isPrefetching = false }
        // Which user open this sweep is walking under. A tap bumps it, and the walk stops: the host
        // answers one `session.resume` at a time, so every bot left in this loop is a bot the
        // person opening a chat would be queued behind.
        let sweepUnder = userOpenGeneration

        // The host's own view of what it is holding, taken before the sweep: a runtime id here is a
        // pane somebody has attached, and the sweep must never close it. Unknown (a client with no
        // registry, a failed read) means "nothing is live", which is the safe direction — the sweep
        // then releases everything it resumes, and a fresh resume of a live session simply reattaches.
        let alreadyLive = (try? await client.liveSessionIDs()) ?? []

        var warmed = 0
        var attempted = 0
        var resumeSeconds: [Double] = []
        var failures: [String] = []
        var stranded: [String] = []
        for bot in bots.prefix(Self.conversationCacheLimit) {
            guard connection.isLive else { break }
            // Somebody is opening a chat right now: the walk ends here — `return`, not `break`, so
            // not even the closing lines run behind their resume. A tap cancels this task outright
            // (`beginOpen`), which is what makes an open preempt the sweep: the one warm already on
            // the wire finishes (0.03–0.7 s measured) and nothing more is started. The host answers
            // one `session.resume` at a time, so a client cannot reorder one it has already sent —
            // cancelling the walk is the priority queue, and this guard is the belt to that brace
            // (a sweep started before `prefetchTask` existed still stops at the next bot).
            if Task.isCancelled || openingBotID != nil || sweepUnder != userOpenGeneration { return }
            // The conversation on screen has its own lifecycle; the sweep must not touch it.
            if bot.id == selectedBotID { continue }
            // Already warm and recent: another read buys nothing.
            if let stamp = conversationCacheStamp[bot.id],
               Date().timeIntervalSince(stamp) < conversationCacheFreshness,
               conversationCache[bot.id]?.entries.isEmpty == false {
                continue
            }
            attempted += 1

            // One resolve, one resume. A stale id earns exactly one second attempt with everything
            // this device remembered about that bot forgotten first; a second failure is the only
            // thing that becomes a report.
            var attempt = 0
            var warmedThisBot = false
            var lastError: Error?
            while attempt < 2 {
                guard let stored = await resolvedConversationID(for: bot.id,
                                                                forgettingStale: attempt > 0)
                else { break }
                do {
                    let started = Date()
                    // The resume's answer *is* the transcript, and its `id` is the runtime id this
                    // warm minted — the only id `session.close` below will accept.
                    let resumed = try await client.warmResume(stored, profile: bot.id)
                    let seconds = Date().timeIntervalSince(started)
                    warmedThisBot = await warmConversation(bot.id, session: stored, resumed: resumed)
                    if warmedThisBot { resumeSeconds.append(seconds) }
                    // Released before the next bot: one at a time is the whole point. A session that
                    // was already live answers with *its* runtime id and is not ours to close, and a
                    // turn in flight is never closed either — the cache is a read, not an interrupt.
                    if mayReleaseWarmSession(resumed, alreadyLive: alreadyLive, for: bot.id) {
                        do { try await client.closeSession(resumed.id) }
                        catch { stranded.append("\(bot.id): \(error.localizedDescription)") }
                    }
                    break
                } catch is CancellationError {
                    // Superseded: a person opened a chat, or the app went away. Not a failure, and
                    // not something to report — the summary would be about a walk nobody finished.
                    return
                } catch {
                    lastError = error
                    guard attempt == 0, Self.isStaleSessionError(error) else { break }
                    // The host has never seen that id *for this bot*: it re-minted the bot's
                    // conversation. Say so once, quietly, and let the second resolve answer.
                    ClientLog.note("prefetch: \(bot.id)'s conversation id was stale; asking the "
                                   + "host for the current one", level: .info, category: "cache")
                    attempt += 1
                }
            }
            if warmedThisBot {
                warmed += 1
            } else if let lastError {
                failures.append("\(bot.id): \(lastError.localizedDescription)")
            }
            // Sequential and gentle: this runs behind a screen the person is already using, and a
            // burst of resume calls is what makes a host feel slow.
            try? await Task.sleep(nanoseconds: 150_000_000)
        }
        // One line for the whole sweep, with the count it affected and what a warm cost, so the
        // report is "17 of 18 in 0.1 s each" rather than nothing until the first switch.
        if attempted > 0 {
            let average: Double? = resumeSeconds.isEmpty
                ? nil : resumeSeconds.reduce(0, +) / Double(resumeSeconds.count)
            let timing = average.map { String(format: " (resume %.1fs avg)", $0) } ?? ""
            // A sweep that warmed something is a fact; one that warmed nothing is only a warning
            // when something actually failed (a roster of empty chats warms nothing, by design).
            ClientLog.note("cache prefetched \(warmed) of \(attempted) conversation(s) at launch"
                           + timing,
                           level: failures.isEmpty ? .info : .warning, category: "cache")
        }
        // One line for the whole sweep, with the count it affected: eighteen identical
        // "session not found" lines is a log nobody can read, and a per-bot error is a fact about
        // one conversation rather than a failure of the launch.
        if !failures.isEmpty {
            ClientLog.note("cache prefetch could not warm \(failures.count) of \(attempted): "
                           + Self.summarise(failures), level: .warning, category: "cache")
        }
        // The release half is a different failure from the warm half and gets its own line: the
        // transcript is cached, but the host is still holding a session this sweep minted.
        if !stranded.isEmpty {
            ClientLog.note("cache prefetch left \(stranded.count) runtime session(s) on the host: "
                           + Self.summarise(stranded), level: .warning, category: "cache")
        }
    }

    /// Whether a warm resume's runtime session is the sweep's to release.
    ///
    /// Three separate reasons to leave it alone, and each one is a real session somebody is using:
    /// the host was already holding it (a pane, in this app or another device), a turn is running on
    /// it (`inflight` — closing it is an interrupt), or the person switched to that bot while the
    /// sweep was mid-walk (their pane resume has just reattached the same runtime id).
    private func mayReleaseWarmSession(_ resumed: SessionResume, alreadyLive: Set<SessionID>,
                                       for botID: String) -> Bool {
        !alreadyLive.contains(resumed.id) && !resumed.isStreaming && selectedBotID != botID
    }

    /// Up to four named failures, then a count — one line, and never eighteen of them.
    private static func summarise(_ entries: [String], limit: Int = 4) -> String {
        let shown = entries.prefix(limit).joined(separator: "; ")
        return entries.count > limit ? shown + "; and \(entries.count - limit) more" : shown
    }

    /// The conversation the host says this bot has right now, or `nil` when it has none yet.
    ///
    /// `forgettingStale` is the stale-id half of the sweep: the identity this device cached, and the
    /// id it remembered across launches, are both dropped before the host is asked again. Anything
    /// remembered is a hint; the host's own Bot Chat is the authority.
    private func resolvedConversationID(for botID: String, forgettingStale: Bool) async -> SessionID? {
        if forgettingStale {
            canonicalChatIDCache.removeValue(forKey: botID)
            canonicalChatIDStamp.removeValue(forKey: botID)
            Self.defaults.removeObject(forKey: Self.endlessKey(botID))
        }
        // The host's own Bot Chat first — the identity that opening a bot uses — so the sweep
        // fills both the transcript cache and the identity cache in one pass. Then the sweep's
        // first switch already has the answer and costs a resume and nothing more.
        if let canonical = await canonicalChatIdentity(for: botID) { return canonical }
        let plan = CanonicalBotChat.plan(host: await canonicalChatState(for: botID),
                                        legacy: await bridgePointerID(for: botID),
                                        local: Self.defaults.string(forKey: Self.endlessKey(botID)))
        switch plan.step {
        case .resume(let id), .adopt(let id):
            return id
        case .create:
            // Nothing to read yet, and minting one here would be the sweep inventing a
            // conversation. It stays empty until the person opens it.
            return nil
        }
    }

    /// File a warm resume's rows as this bot's snapshot.
    ///
    /// The **stored** id is what is filed, never `resumed.id`: that is the runtime id the warm
    /// minted, it is released a line later, and after that the host refuses it (`4007`). Every user
    /// of a snapshot — `restoreConversation`, a re-open, the session list, the bridge pointer —
    /// addresses the conversation by its durable id, which is the only one a later resume accepts.
    ///
    /// `false` when the host holds no rows: an empty answer is not a failure, it is a conversation
    /// with nothing in it yet.
    @discardableResult
    private func warmConversation(_ botID: String, session: SessionID,
                                  resumed: SessionResume) async -> Bool {
        let entries = resumed.entries
        guard !entries.isEmpty else { return false }
        // The vault join (one small JSON read, plus the bytes of the pictures this chat sent) is
        // disk work: it is done off the main actor, because this sweep runs behind a screen the
        // person is already using, and a roster-wide pass used to hold the main thread for it.
        let decorated = await SentAttachmentVault.decorated(entries, sessionID: session)
        conversationCache[botID] = ConversationSnapshot(
            sessionID: session,
            entries: decorated,
            // No cursor, and deliberately: paging is answered from the bridge's copy of *this*
            // connection's resume, and this one is closed before the next bot. "Load earlier"
            // therefore waits for the real resume on open — which a paged snapshot always gets,
            // because it is not allowed to stand in for one (see the flag below).
            earlierCursor: nil,
            historyTotal: resumed.historyTotal > 0 ? resumed.historyTotal : entries.count,
            openRequests: [],
            contextUsed: nil,
            contextMax: nil)
        conversationCacheStamp[botID] = Date()
        // The sweep read this page from the host seconds ago, so it IS the host's current state
        // as of now. Recording a fake distant-past stamp made `latestHostStamp` look newer for
        // every bot and forced a full resume the moment the person opened one — the visible
        // "it preloads, then loads again" (reported 2026-11-17).
        conversationCacheHostStamp[botID] = Date()
        // Read off the wire just now, which is the only way this app can *know* the host has
        // nothing newer without being told: a captured transcript's stamp is about the rows it
        // contains, not about the moment it was taken.
        //
        // …but only a COMPLETE transcript may stand in for a resume. `earlierCursor != nil` means the
        // host shipped the newest page of a long conversation, so the older half is still over there
        // and this snapshot has no way to page to it (the release took the paging copy with it).
        // Keeping that one without a resume would show a conversation starting mid-thread with a dead
        // "load earlier"; leaving the flag false brings the resume that fills it in.
        conversationCacheReadFromHost[botID] = resumed.earlierCursor == nil
        conversationCacheOrder.removeAll { $0 == botID }
        conversationCacheOrder.append(botID)
        while conversationCacheOrder.count > Self.conversationCacheLimit {
            let evicted = conversationCacheOrder.removeFirst()
            conversationCache.removeValue(forKey: evicted)
            conversationCacheStamp.removeValue(forKey: evicted)
            conversationCacheHostStamp.removeValue(forKey: evicted)
            conversationCacheReadFromHost.removeValue(forKey: evicted)
        }
        return true
    }

    /// Remember what is on screen for the bot being left.
    ///
    /// Called before anything is cleared: at this point `transcript` still holds the rows the user
    /// was reading, which is exactly what should come back instantly on a return visit.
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
        // The count first, and synchronously: it is the half of the row that a fresh launch used to
        // lose. `restoreContextUsage` paints from the last number this device heard for the bot —
        // keyed to the session it was measured on — or draws nothing at all when it never had one.
        // When a snapshot is here too, its own numbers (captured with its session) outrank the disk.
        restoreContextUsage(for: botID, session: conversationCache[botID]?.sessionID)
        // …and the durable sum, off the host's own route, without blocking the paint: the number a
        // harness host reports is the conversation's total (`GET /v1/bots/{bot}/usage`), and a
        // launch that has never heard a frame still draws it a moment later. Started, never waited
        // on: this method is synchronous on purpose (see `docs/APPS.md`), and a host that cannot
        // answer leaves the row as it was.
        requestUsageRefresh(for: botID)
        guard let snapshot = conversationCache[botID] else {
            ClientLog.note("no cached conversation for \(botID): the pane has to wait for a resume",
                           level: .info, category: "cache")
            return false
        }
        ClientLog.note("restored \(snapshot.entries.count) cached rows for \(botID)",
                       level: .info, category: "cache")
        selectedSessionID = snapshot.sessionID
        replaceTranscript(snapshot.entries)
        transcriptOwner = botID
        earlierCursor = snapshot.earlierCursor
        historyTotal = snapshot.historyTotal
        pendingRequests = snapshot.openRequests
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
        botEpoch += 1
        backfillTask?.cancel()
        backfillTask = nil
        backfillBotID = nil
        decorationGeneration &+= 1
        selectedSessionID = nil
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
        reasoningText = ""
        liveTools = []
        isStreaming = false
        runningSessions = []
        pendingRequests = []
        // Including the claim: the pair on screen was measured on the bot being left, and the next
        // bot's own record (if it has one) is restored a line later by `restoreConversation`.
        clearContextUsage()
        compactionNotice = nil
        sending = false
        lastSendError = nil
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
        guard unreadBots.contains(botID) || (unreadCounts[botID] ?? 0) > 0 else { return }
        unreadBots.remove(botID)
        unreadCounts[botID] = nil
        markRead(botID, at: hostActivityStamp(botID) ?? Date())
        ClientLog.note("cleared \(botID)'s badge: its transcript is current",
                       level: .info, category: "session")
    }

    /// Follow the bot on screen into a conversation the socket is naming instead.
    ///
    /// The bot has **one** conversation and the window follows it. When an event names a session id
    /// this window is not showing, one of three things is true, and they must not be confused:
    ///
    /// - it is the open bot's own conversation under a new name (the host mints a runtime id per
    ///   attach, and a *new* session — Reset chat, a retired Bot Chat, a runtime turnover — is a new
    ///   id outright). Adopt it: re-resume **once** and paint it.
    /// - it is another bot's traffic. Never draw it here; it is only counted as unseen.
    /// - it cannot be resumed. Say so in the log and keep the current transcript rather than
    ///   blanking a pane the reader is using.
    ///
    /// Returns true when the transcript on screen is now the named conversation, so the caller can
    /// let the event through to the branch that would have applied it.
    private func adoptMovedConversation(_ session: SessionID, insteadOf open: SessionID?) async -> Bool {
        guard let bot = selectedBotID else { return false }
        // A session this launch has already seen belong to another bot is that bot's, full stop.
        if let owner = sessionBots[session], owner != bot { return false }
        guard connection.isLive else { return false }
        // One attempt per moved id: a session the host refuses must not be asked about on every
        // frame of a turn, and a host that keeps minting ids must not become a resume storm.
        guard adoptAttempted.insert(session).inserted else { return false }
        // Bounded: a host that keeps minting ids must not grow this map without end. Clearing it is
        // the cheap answer — the cost of forgetting is one extra resume, not a wrong row.
        if adoptAttempted.count > 64 { adoptAttempted.removeAll() }
        let epoch = botEpoch
        do {
            let resumed = try await client.resumeSession(session, profile: bot)
            // The screen may have moved while the host was answering. Both facts are re-read after
            // the await: a different bot is a different window, and a different session in the same
            // bot means the reader chose something while this was in flight.
            guard epoch == botEpoch, selectedBotID == bot, selectedSessionID == open else { return false }
            // Whose conversation is this? The host's answer is the only authority the app has, and it
            // names the durable id beside the runtime one. Acceptable:
            //   - the durable id this window already holds — the same conversation under a new
            //     runtime name, which is the reported B3 case;
            //   - no durable id at all — nothing to contradict, and the resume was answered under
            //     this bot's own profile;
            //   - this bot holds no conversation yet — no other window to protect, and the bot's one
            //     chat is whatever the socket is naming.
            // Anything else is a *different* conversation (another bot's, or one this bot no longer
            // owns) and must never be drawn here: that refusal is what keeps "a bot's window shows
            // another bot's messages" impossible rather than unlikely.
            let held = open ?? Self.defaults.string(forKey: Self.endlessKey(bot))
            let durable = resumed.storedSessionID
            let nothingHeld = open == nil && (held ?? "").isEmpty
            guard durable == nil || durable == session || durable == held || nothingHeld else {
                ClientLog.note("a different conversation for \(bot) (\(durable ?? session)) tried to "
                               + "take the window; \(held ?? "nothing") stays", level: .info,
                               category: "session")
                return false
            }
            paintAdoptedConversation(resumed, named: session, bot: bot, was: open)
            return true
        } catch is CancellationError {
            return false
        } catch {
            // .info, not .warning: another bot's message names a session this window has never seen,
            // and that is an ordinary event on a host with several bots — the attempt is one cheap
            // local RPC and the refusal below is the answer.
            ClientLog.note("a moved session for \(bot) would not resume (\(session)): "
                           + error.localizedDescription, level: .info, category: "session")
            return false
        }
    }

    /// Put the conversation the host just named on screen, as this bot's one conversation.
    ///
    /// The one place both ways of moving a window end: an event naming a newer id (the socket moved
    /// the conversation while the pane was showing the old one), and a read of the id on screen being
    /// refused because the host no longer holds it (`followMovedConversation`). They must land on the
    /// same rows, so they share this rather than each writing its own order of assignments.
    ///
    /// A moved conversation is a *different* conversation: the older rows on screen belong to
    /// it, so they are not merged with its page (that is what `adoptResume` is for).
    private func paintAdoptedConversation(_ resumed: SessionResume, named session: SessionID,
                                          bot: String, was open: SessionID?) {
        transcript = []
        resetForMovedConversation()
        selectedSessionID = session
        sessionBots[session] = bot
        if resumed.id != session { sessionAliases[resumed.id] = session }
        if let stored = resumed.storedSessionID, stored != session {
            sessionAliases[stored] = session
        }
        adoptResume(resumed.entries, cursor: resumed.earlierCursor,
                    total: resumed.historyTotal, sessionID: session, botID: bot)
        pendingRequests = resumed.openRequests
        adopt(resumed, session: session)
        remember(session, entries: transcript, cursor: resumed.earlierCursor,
                 total: resumed.historyTotal)
        markTranscriptCurrent()
        unseenSessions.remove(session)
        unseenSessionOrder.removeAll { $0 == session }
        cacheTranscriptSoon(session)
        ClientLog.note("followed \(bot) into \(session) (\(open ?? "nothing") was on screen)",
                       level: .info, category: "session")
        // The window moved to another conversation: its reactions are that conversation's, and the
        // map still holds the ones it left behind.
        refreshReactions()
    }

    /// Follow a bot's conversation to the id the host says it owns now.
    ///
    /// The sibling of `adoptMovedConversation` for the case no event announces. The id on screen stops
    /// resolving (`4001`/`4007` — the host retired the Bot Chat, turned the runtime over, or re-minted
    /// the session), so every frame after it is either refused or names an id this window never
    /// learned, and re-reading the id it holds can only fail again. That is how a reply ended up
    /// visible in the list's preview and absent from the open pane until the reader switched bots:
    /// the switch is what re-resolved the bot's conversation from scratch.
    ///
    /// So the read asks the host which conversation the bot owns — the same answer opening the bot
    /// uses (the Bot Chat by name, then the newest conversation that actually holds messages) — and
    /// adopts it without a bot switch and without a resume of a dead id.
    private func followMovedConversation(insteadOf stale: SessionID) async {
        guard connection.isLive, let bot = selectedBotID, selectedSessionID == stale else { return }
        guard let moved = await newestExistingConversation(for: bot), moved != stale else { return }
        let epoch = botEpoch
        do {
            let resumed = try await client.resumeSession(moved, profile: bot)
            // Re-read after the await: another bot, or another conversation in this one, means the
            // reader moved while the host was answering and this answer belongs to neither.
            guard epoch == botEpoch, selectedBotID == bot, selectedSessionID == stale else { return }
            // The host names the durable id beside the runtime one. It has to be the conversation the
            // roster offered, or this read is about to draw something else in a window nobody asked
            // to move — the refusal that keeps one bot's words out of another's chat.
            guard resumed.storedSessionID == nil || resumed.storedSessionID == moved else {
                ClientLog.note("\(bot)'s conversation moved to \(moved) but the host answered "
                               + "\(resumed.storedSessionID ?? "-"); the window stays on \(stale)",
                               level: .info, category: "session")
                return
            }
            paintAdoptedConversation(resumed, named: moved, bot: bot, was: stale)
        } catch {
            ClientLog.note("\(bot)'s moved conversation \(moved) would not resume either: "
                           + error.localizedDescription, level: .info, category: "session")
        }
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
        reasoningText = ""
        liveTools = []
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
                                   text: entry.text, at: entry.at, tool: entry.tool,
                                   attachments: attachments)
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
        guard let id, !draftSessionIDs.contains(id), !transcript.isEmpty else { return }
        let entries = transcript
        let cursor = earlierCursor
        let total = historyTotal
        let previous = cacheWriteTask
        let cache = diskCache
        cacheWriteTask = Task {
            _ = await previous?.value
            await cache.storeMessages(entries, for: id, cursor: cursor, total: total)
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
        let hint = pinnedSessionPicks[botID] ?? Self.defaults.string(forKey: Self.endlessKey(botID))
        guard let hint, !hint.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return false
        }
        return await paintCachedConversation(hint, botID: botID)
    }

    /// Put the last cached copy of a chat on screen before the host answers.
    ///
    /// Shared by both open paths — a plain `select` and the endless-chat opener — so a cold launch
    /// shows the conversation immediately instead of an empty pane for however long the resume
    /// takes. It is also what an offline launch falls back to. When the host answers, `adoptResume`
    /// merges its rows over these, keeping the cached earlier pages.
    @discardableResult
    private func paintCachedConversation(_ id: SessionID, botID: String? = nil) async -> Bool {
        guard transcript.isEmpty, let cached = await diskCache.messages(for: id) else { return false }
        let index = await diskCache.links(for: id)
        // After the reads, not before them: the point of the check is what moved while they ran.
        let owner = botID ?? selectedBotID
        if let owner, !mayOwn(owner, writing: "a cached transcript") { return false }
        // The vault join reads one small file and the bytes of the pictures this chat sent, so it
        // runs off the main actor; the owner is checked again afterwards because a bot switch during
        // that read is exactly what the check exists to catch.
        let decorated = await SentAttachmentVault.decorated(cached.messages, sessionID: id)
        if let owner, !mayOwn(owner, writing: "a cached transcript") { return false }
        selectedSessionID = id
        replaceTranscript(decorated)
        // The same rewrite ids cannot see: the paint fills in what a transcript without the vault
        // lacks, keeping every id exactly where it was.
        if let index { replaceTranscript(index.attachMissing(to: transcript)) }
        transcriptOwner = owner
        earlierCursor = cached.cursor
        historyTotal = cached.total
        turnRowStart = transcript.count
        ClientLog.note("painted \(cached.entries.count) cached rows before the resume",
                       level: .info, category: "cache")
        return true
    }

    /// The two codes the host uses for "I have never seen that session id in this process".
    private static func isUnknownSession(_ error: GatewayError) -> Bool {
        guard case .rpc(let rpc) = error else { return false }
        return rpc.code == 4001 || rpc.code == 4007
    }

    /// The host already writes a good sentence ("session busy — Dunebot is still replying…"); an
    /// opaque NSError text does not help anyone decide what to do next.
    private static func compactionReason(_ error: Error) -> String {
        if case let GatewayError.rpc(rpc) = error, !rpc.message.isEmpty { return rpc.message }
        if let gateway = error as? GatewayError { return gateway.message }
        let ns = error as NSError
        // "The operation couldn't be completed. Software caused connection abort" is errno 53, which
        // is a sentence about a socket, not about the conversation the user asked to compact.
        if ns.domain == NSURLErrorDomain || ns.domain == NSPOSIXErrorDomain {
            return "the connection dropped before the host answered"
        }
        return error.localizedDescription
    }

    public func select(_ id: SessionID) async {
        // A pick is a visit, not a change of ownership: the number on screen belongs to the
        // conversation being left, so the claim is dropped *before* the id moves. Dropping it here
        // (rather than letting the observer see S1 → S2) is what keeps the bot's own record alive
        // for the conversation this pick will return to.
        clearContextUsage()
        selectedSessionID = id
        noteSessionOwner(id)
        // Reactions belong to the conversation, not to the pane: read them for the one being
        // opened, off the transcript's critical path.
        refreshReactions()
        // Paint what this process already knows before touching the network: a long chat costs the
        // host ~4 s to resume, and an empty pane for those seconds reads as "the app is broken".
        if let cached = recentTranscripts[id] {
            // The remembered page may differ from the host's rows only in what it carries — the
            // vault's decorations on top of ids the host re-sends verbatim — so it is a rewrite.
            replaceTranscript(SentAttachmentVault.decorate(cached.entries, sessionID: id))
            earlierCursor = cached.earlierCursor
            historyTotal = cached.total
        } else {
            transcript = []
            earlierCursor = nil
            historyTotal = 0
        }
        // Everything above is this bot's: the session was chosen for it and the epoch that guards
        // the resume was read after the switch.
        transcriptOwner = selectedBotID
        turnRowStart = 0
        setStreamed("")
        reasoningText = ""
        liveTools = []
        isStreaming = false
        // The count belongs to the conversation being opened: drop whatever the previous one left,
        // then put back the number this device last heard for *this* session, if it has one. A
        // session nobody reported usage for draws nothing, exactly as before.
        clearContextUsage()
        restoreContextUsage(for: selectedBotID, session: id)
        pendingRequests = []
        // A draft has no row on the host yet: resuming it answers 4007 "session not found", which
        // used to be painted as an unreachable host. Its pane is empty by definition, so adopt it
        // locally and let the first prompt persist the row — the next select is a real resume.
        if draftSessionIDs.contains(id) { return }
        // Cache-first, online or not: the device's own copy goes up immediately, and the host's
        // answer replaces it when it lands. Waiting for the resume painted an empty pane for the
        // ~4 s a long chat takes to come back, so an enabled Messages cache bought nothing while
        // the socket was live — which is the only state a launch is normally in.
        if transcript.isEmpty {
            await paintCachedConversation(id)
        }
        // A resume that is still in flight when the bot (or the session) changes must not land:
        // it carries the transcript of the thing the user just left.
        // A harness conversation has no engine session to resume: its stored page is the read, and
        // `session.resume` on a host with no engine answered the error that painted a dead host.
        if let bot = selectedBotID, harnessOwns(bot),
           id == BotEventsClient.transcriptSession(for: bot) {
            _ = await refreshHarnessTranscript(bot)
            return
        }
        let epoch = botEpoch
        do {
            let resumed = try await client.resumeSession(id, profile: selectedBotID)
            guard epoch == botEpoch, selectedSessionID == id else { return }
            adoptResume(resumed.entries, cursor: resumed.earlierCursor,
                        total: resumed.historyTotal, sessionID: id)
            pendingRequests = resumed.openRequests
            adopt(resumed, session: id)
            remember(id, entries: transcript, cursor: resumed.earlierCursor, total: resumed.historyTotal)
            cacheTranscriptSoon(id)
        } catch is CancellationError {
            // SwiftUI cancels the `.task` when the screen goes away — backgrounding, the app
            // switcher, a pushed sheet. That is not a failed session, and surfacing it painted a
            // red "could not open this session" banner every time the user came back.
            return
        } catch {
            guard epoch == botEpoch, selectedSessionID == id else { return }
            let failure = error
            // A resume that died with the socket is not a session that cannot be opened. iOS aborts
            // an idle WebSocket and the bridge closes one that stops answering its 20 s pings, so
            // the first call after a chat has been asleep lands on a transport that is already
            // gone — and the old code painted that as a red banner that stayed until the next send.
            // Reconnect and ask once more; only a second failure is worth a sentence.
            if Self.isLostAnswer(failure) {
                await start()
                do {
                    let retried = try await client.resumeSession(id, profile: selectedBotID)
                    guard epoch == botEpoch, selectedSessionID == id else { return }
                    adoptResume(retried.entries, cursor: retried.earlierCursor,
                                total: retried.historyTotal, sessionID: id)
                    pendingRequests = retried.openRequests
                    adopt(retried, session: id)
                    remember(id, entries: transcript, cursor: retried.earlierCursor,
                             total: retried.historyTotal)
                    cacheTranscriptSoon(id)
                    ClientLog.note("session.resume recovered on a fresh socket",
                                   level: .info, category: "session")
                    return
                } catch {
                    // Fall through: the second failure is the one the reader hears about.
                }
            }
            // A session that cannot be opened is not a dead host: the socket is fine, and blaming
            // the connection here painted "cannot connect to the server" over a session-level
            // error (and then suppressed the reconnect that would have fixed a real drop).
            lastSendError = "could not open this session: \(Self.openReason(failure))"
            ClientLog.note("session.resume failed for \(id): \(failure.localizedDescription)",
                           level: .error, category: "session")
            // Read-through: the host could not answer, so draw the last copy this device kept
            // rather than an empty pane.
            await paintCachedConversation(id)
        }
    }

    /// One sentence for a failed open. The host's own refusal is worth repeating; a POSIX errno
    /// rendered as "Software caused connection abort" is not — it names the operating system's
    /// plumbing, not anything the reader can act on.
    private static func openReason(_ error: Error) -> String {
        if let gateway = error as? GatewayError {
            switch gateway {
            case .rpc(let rpc) where !rpc.message.isEmpty:
                return rpc.message
            case .timeout:
                return "the host did not answer in time"
            case .notConnected, .transportClosed:
                return "the connection dropped before the host answered"
            default:
                return gateway.message
            }
        }
        return "the connection dropped before the host answered"
    }

    /// Adopt the host's answer about the turn that was in flight.
    ///
    /// The resume is the authority, not this client's own flag: a turn that finished while the
    /// socket was down leaves no `message.complete` to receive, so an app that kept streaming set
    /// waited forever — observed as "stuck on Thinking…" with the finished reply on the host.
    /// `inflight == nil` and `streaming: false` both mean nothing more is coming; a non-streaming
    /// inflight still carries its partial text, so the bubble keeps what the model already wrote.
    private func adopt(_ resumed: SessionResume, session: SessionID) {
        noteSessionOwner(session)
        // The host answers with the *runtime* id (minted per attach) and names the durable one
        // separately; events carry the runtime id. Both are recorded as this conversation, so an
        // event that names either reaches the branch that belongs to it instead of being dropped.
        noteSessionOwner(resumed.id)
        if resumed.id != session { sessionAliases[resumed.id] = session }
        if let stored = resumed.storedSessionID, stored != session {
            noteSessionOwner(stored)
            sessionAliases[stored] = session
        }
        // …and the durable id is remembered for this conversation, because that is the one a
        // reaction is filed under on every device.
        durableIDs[session] = resumed.storedSessionID ?? session
        if let stored = resumed.storedSessionID, stored != session {
            durableIDs[stored] = stored
        }
        setStreamed(resumed.liveText)
        isStreaming = resumed.isStreaming
        reasoningText = ""
        liveTools = []
        if resumed.isStreaming {
            runningSessions.insert(session)
        } else {
            runningSessions.remove(session)
        }
    }

    // MARK: Turn

    /// Re-derive state after a reconnect without destroying a turn that is still arriving.
    ///
    /// iOS closes the socket whenever the app leaves the foreground (close code 1001), so `ready`
    /// fires often — several times per session. The host is the authority, but replacing the view
    /// unconditionally meant a reply that had already been received disappeared the moment the user
    /// came back, leaving "thinking" on screen with the answer on the host.
    ///
    /// Idle: just re-select. Mid-turn: give the socket's replay (`session.events.since`) a beat,
    /// then adopt the host's view *without* discarding locally received text.
    private func reconcile(afterReconnect sid: SessionID) async {
        // A harness bot has no engine session to resume: its transcript is the daemon's and its
        // authority is the event stream's own frames. Asking the engine would answer 4001 and paint
        // a failure over a pane that is healthy.
        if let bot = selectedBotID, turnRoute(for: bot) == .harness { return }
        guard !isStreaming else {
            let localText = streamedText
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            guard selectedSessionID == sid else { return }
            guard let resumed = try? await client.resumeSession(sid, profile: selectedBotID) else { return }
            guard selectedSessionID == sid else { return }

            if resumed.inflight?.streaming == true {
                // Still running on the host: keep what we have, adopt its partial text only when
                // ours is empty (we may have missed the deltas that arrived while suspended).
                if streamedText.isEmpty { setStreamed(resumed.inflight?.assistantText ?? "") }
                isStreaming = true
                return
            }

            // Nothing is running, so nothing more is coming. Anything we already hold is the answer:
            // the host may not have persisted it yet, and dropping it is the bug this method exists
            // to prevent.
            var entries = resumed.entries
            if !localText.isEmpty,
               !entries.contains(where: { $0.role == .assistant && $0.text == localText }) {
                entries.append(TranscriptEntry(id: "recovered-\(sid)-\(entries.count)", role: .assistant, text: localText))
            }
            adoptResume(entries, cursor: resumed.earlierCursor,
                        total: resumed.historyTotal, sessionID: sid)
            pendingRequests = resumed.openRequests
            setStreamed("")
            reasoningText = ""
            liveTools = []
            isStreaming = false
            runningSessions.remove(sid)
            return
        }
        await refreshTranscript(sid)
    }

    /// Re-read the open transcript **in place**: no empty pane, no cleared turn state, no flicker.
    ///
    /// A foreground sends `gateway.ready`, and the old path answered it with `select(sid)` — which
    /// sets `transcript = []` before the resume starts (a miss in the in-memory cache meant a blank
    /// chat for the whole 4 s host read) and resets `turnRowStart`, the live bubble and the context
    /// gauge for a conversation that was only asleep. iOS suspends the socket constantly, so this ran
    /// on every return to the app. A refresh keeps what is on screen until the host's copy replaces
    /// it, and says so with `transcriptReloads` so the shell can land at the end.
    ///
    /// A read is also the app's last authority on a turn: if this window believes one is running and
    /// the host answers that nothing is, the completion event is not coming and the read finishes the
    /// turn instead (see `finishTurn`). That is the path that puts a reply on screen with no
    /// interaction when its `message.complete` was lost or named a session this window could not place.
    ///
    /// - Returns: whether the host answered with this conversation's rows. `false` means the id no
    ///   longer resolves (or the wire died mid-read), which is the caller's cue to ask the host where
    ///   the bot's conversation went now (`followMovedConversation`).
    @discardableResult
    private func refreshTranscript(_ sid: SessionID) async -> Bool {
        guard !draftSessionIDs.contains(sid) else { return false }
        // A harness conversation is read from the daemon's stored transcript: `session.resume` is the
        // engine's call, and there is no engine session behind `harness-<bot>`.
        if let bot = selectedBotID, harnessOwns(bot),
           sid == BotEventsClient.transcriptSession(for: bot) {
            return await refreshHarnessTranscript(bot)
        }
        // Captured before the first `await`: this is what the turn had already streamed when the read
        // started, and it is the answer if the host says the turn is over whether or not the host had
        // persisted it by the time it answered.
        let streamed = streamedText
        let wasStreaming = isStreaming
        do {
            let resumed = try await client.resumeSession(sid, profile: selectedBotID)
            guard selectedSessionID == sid else { return false }
            if wasStreaming, !resumed.isStreaming {
                // Nothing is running on the host: the turn is over and its `message.complete` is not
                // coming. Adopting the rows alone would leave the bubble up and the words this app
                // already received on the floor, so the turn is finished from the host's answer.
                finishTurn(from: resumed, session: sid, streamed: streamed)
                return true
            }
            adoptResume(resumed.entries, cursor: resumed.earlierCursor,
                        total: resumed.historyTotal, sessionID: sid)
            pendingRequests = resumed.openRequests
            adopt(resumed, session: sid)
            remember(sid, entries: transcript, cursor: resumed.earlierCursor, total: resumed.historyTotal)
            markTranscriptCurrent()
            unseenSessions.remove(sid)
            unseenSessionOrder.removeAll { $0 == sid }
            cacheTranscriptSoon(sid)
            transcriptReloads += 1
            settleCompactionWait()
            return true
        } catch is CancellationError {
            return false
        } catch {
            // A failed refresh leaves the transcript that is on screen alone: it is still the last
            // thing the host said, and blanking it would invent a loss.
            if let gateway = error as? GatewayError, Self.isUnknownSession(gateway) {
                ClientLog.note("the conversation on screen no longer resolves (\(sid)): asking the "
                               + "host which conversation \(selectedBotID ?? "this bot") owns now",
                               level: .info, category: "session")
            } else {
                // One line per disconnect: a sweep that lands while the socket is down fails the
                // same way every 25 seconds, and repeating that turned one dead wire into five
                // warnings, each paired with the sweep line that woke it.
                if !refreshFailureNoted {
                    refreshFailureNoted = true
                    ClientLog.note("transcript refresh failed: \(error.localizedDescription)",
                                   level: .warning, category: "connection")
                }
            }
            return false
        }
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
    private func finishTurn(from resumed: SessionResume, session: SessionID, streamed: String) {
        var entries = resumed.entries
        // This turn's cards are events, not messages: the host answers a resume with messages, so
        // they would vanish with the transcript that is being replaced.
        entries.append(contentsOf: liveToolEntries)
        let text = streamed.isEmpty ? resumed.liveText : streamed
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty,
           !entries.contains(where: { $0.role == .assistant && $0.text.contains(trimmed) }) {
            entries.append(TranscriptEntry(id: "recovered-\(session)-\(entries.count)",
                                           role: .assistant, text: trimmed))
        }
        adoptResume(entries, cursor: resumed.earlierCursor,
                    total: resumed.historyTotal, sessionID: session)
        pendingRequests = resumed.openRequests
        // The host's own verdict: `isStreaming` false, the bubble's text gone with it.
        adopt(resumed, session: session)
        setStreamed("")
        reasoningText = ""
        liveTools = []
        sealedInterimKeys.removeAll()
        sealedCommentary.removeAll()
        runningSessions.remove(session)
        turnRowStart = transcript.count
        remember(session, entries: transcript, cursor: resumed.earlierCursor, total: resumed.historyTotal)
        markTranscriptCurrent()
        unseenSessions.remove(session)
        unseenSessionOrder.removeAll { $0 == session }
        cacheTranscriptSoon(session)
        transcriptReloads += 1
        settleCompactionWait()
        ClientLog.note("finished \(session) from the host's answer: it is not running, "
                       + "\(trimmed.isEmpty ? "no" : "the") streamed words are committed "
                       + "(\(transcript.count) rows)", level: .info, category: "session")
    }

    // MARK: - Editing and deleting a message

    /// The destructive verb the owner just chose, waiting for a confirmation.
    ///
    /// Nothing has been sent at this point — this is only the sentence ("this message and the 12
    /// after it will be retired"), and the shells draw it as an alert with a destructive button.
    /// `PendingMessageAction` owns the wording so the Mac and the phone cannot say different things.
    @Published public var pendingMessageAction: PendingMessageAction?

    /// The message an edit is rewriting, and the conversation it belongs to.
    ///
    /// Held until the edited text is sent: `send()` retires that message and everything after it
    /// **first**, so the turn the model is fed has one ask and one answer rather than the old answer
    /// still sitting above a new question. The session travels with the row id because a bot switch
    /// between choosing the verb and pressing send must not truncate the wrong conversation.
    public struct PendingEdit: Equatable, Sendable {
        public let rowID: Int64
        public let session: SessionID
    }
    @Published public private(set) var pendingEdit: PendingEdit?

    /// The conversation as both devices know it: the durable (stored) id. A retire addresses rows by
    /// that id — the runtime id a resume mints is a key no row in `state.db` carries.
    public var durableSessionID: SessionID? { reactionSession }

    /// "Edit and resend" on one of the owner's own messages.
    ///
    /// Offered on any of the owner's messages, not only the last turn's: truncating from an older
    /// ask is exactly as meaningful ("ask that again, differently"), and the confirmation names how
    /// many later messages go with it, so the cost is stated rather than hidden by a restriction.
    public func requestEditAndResend(_ entry: TranscriptEntry) {
        guard client.bridgeAvailable, let rowID = entry.rowID, !isStreaming,
              durableSessionID != nil else { return }
        pendingMessageAction = PendingMessageAction(kind: .editAndResend,
                                                    rowID: rowID,
                                                    text: entry.displayText,
                                                    trailing: trailingMessages(after: entry))
    }

    /// Delete on any message. Withheld while a turn is answering: the host refuses it too (409), but
    /// a verb that can only fail is not a verb worth showing.
    public func requestDelete(_ entry: TranscriptEntry) {
        guard client.bridgeAvailable, let rowID = entry.rowID, !isStreaming else { return }
        pendingMessageAction = PendingMessageAction(kind: .delete,
                                                    rowID: rowID,
                                                    text: entry.displayText,
                                                    trailing: 0)
    }

    public func cancelMessageAction() { pendingMessageAction = nil }

    /// Drop an edit that has not been sent — "never mind". The composer keeps what is in it; only the
    /// link to the old message goes, so the next send is an ordinary message.
    public func cancelEdit() {
        pendingEdit = nil
    }

    /// The confirmation's count: how many messages are painted *after* this one in the transcript on
    /// screen. Counted here, from the transcript, because the confirmation must say the true number
    /// before anything reaches the host.
    public func trailingMessages(after entry: TranscriptEntry) -> Int {
        guard let index = transcript.firstIndex(where: { $0.id == entry.id }) else { return 0 }
        return max(0, transcript.count - index - 1)
    }

    /// Run the confirmed verb. Both paths are one host call, and both end with a re-resume.
    ///
    /// The alert hands its own presented value back rather than letting this read the published
    /// property again: SwiftUI writes `isPresented = false` while the button's action is being
    /// dispatched, and the binding's setter clears `pendingMessageAction` — so a version of this
    /// method that looked the action up itself found nil and returned, which is a confirmation that
    /// appears and then does nothing. The parameter is that bug, closed.
    public func confirmMessageAction(_ presented: PendingMessageAction? = nil) async {
        guard let action = presented ?? pendingMessageAction else { return }
        pendingMessageAction = nil
        switch action.kind {
        case .editAndResend:
            // Nothing is destroyed yet: the composer opens with the old words and the retire happens
            // when the owner sends (`send()`), so a change of mind costs nothing.
            replyTarget = nil
            draft = action.text
            if let session = durableSessionID {
                pendingEdit = PendingEdit(rowID: action.rowID, session: session)
            }
        case .delete:
            await deleteMessage(rowID: action.rowID)
        }
    }

    /// Retire one message on the host, then rebuild the conversation from its rows.
    public func deleteMessage(rowID: Int64) async {
        guard let bot = selectedBotID, let session = durableSessionID else { return }
        do {
            let result = try await client.deleteMessages(bot: bot, session: session,
                                                         messageIDs: [rowID])
            ClientLog.note("retired message \(rowID) in \(session): \(result.retired) row(s), "
                           + "\(result.displayCount) left", level: .info, category: "session")
            lastSendError = nil
            // The host has moved the row out of the display set; take it off the screen now rather
            // than leaving it to the resume. `TranscriptPaging.merge` joins at the incoming page's
            // first row and keeps everything the app already held above that join, so a message in
            // the older, already-paged half would survive the re-read and stay drawn until a full
            // reload — while the host's database was already right.
            transcript.removeAll { $0.rowID == rowID }
            await reloadAfterRetire()
        } catch {
            // The host's own sentence: "still answering — wait for the turn to finish", or "no such
            // message". Nothing changed, so the transcript stays exactly as it is.
            lastSendError = Self.retireReason(error)
        }
    }

    /// Re-resume the open conversation after a retire.
    ///
    /// This is not decoration: the route **closed** the engine's live copy before it moved the rows,
    /// so the socket's session no longer exists and a resume is what rebuilds the transcript from the
    /// database (and what the next prompt is submitted into). The retired rows do not come back
    /// because they are no longer in the display set — which is also why the other device converges:
    /// it resumes the same rows.
    @discardableResult
    public func reloadAfterRetire() async -> Bool {
        guard let sid = selectedSessionID else { return false }
        // A moved conversation was adopted under its runtime id; the durable one is what a resume of
        // "this chat" means. Normally they are the same and this is a no-op.
        let durable = durableIDs[sid] ?? sid
        if durable != sid {
            await select(durable)
            return true
        }
        return await refreshTranscript(sid)
    }

    /// A refusal said in a sentence a person can act on. The host already writes one; a dropped
    /// socket does not, and "The operation couldn't be completed" is not a sentence about a message.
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

    public func send() async {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        // An attachment on its own is a complete message: a PDF with no comment is a normal thing
        // to send, and refusing it here made "attach a file, tap send" look like a dead button.
        guard let sid = selectedSessionID, !sending,
              !text.isEmpty || !pendingAttachments.isEmpty else { return }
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
        if isStreaming, !text.isEmpty, pendingAttachments.isEmpty,
           let bot = selectedBotID, let turn = await liveHostTurn(for: bot) {
            // Claim the turn while the route answers, exactly as an ordinary send does: a
            // second ⌘↩ in the same instant must not post the correction twice.
            sending = true
            defer { sending = false }
            draft = ""
            await steer(text, turnID: turn)
            return
        }
        // Claim the turn **synchronously**, before the first await. The edit below (and the
        // attachment upload) each take a round trip, and a second Send or ⌘↩ that arrives while
        // `sending` is still false re-enters this method and submits the same message twice.
        // `defer` releases the claim on every exit path, including the refusals that return early
        // with the draft restored.
        sending = true
        defer { sending = false }
        // Which path this bot's turns take, asked before the first frame of the launch. A send that
        // went down the wrong one is a lost turn, not a rendering bug: the daemon's engine branch
        // would forward it to an engine that has no session, and the harness branch would 404.
        if let bot = selectedBotID, botEvents != nil, turnRoutes[bot] == nil {
            await resolveTurnRoute(for: bot)
        }
        // An edit in progress retires the old message — and everything painted after it — **before**
        // this turn is sent, so the model is fed one ask and one answer. It runs before the draft is
        // cleared: a refusal here leaves the words exactly where they are
        // ("If truncation fails, the text stays in the composer and nothing is lost"), and the owner
        // can send again or give up without retyping anything.
        // Editing a sent message is the engine's `truncate` route. A harness bot has no such route,
        // so the edit is retired with a sentence and the words go as a new message — never a failed
        // truncate standing between the person and Send.
        if let edit = pendingEdit, edit.session == sid, harnessOwns(selectedBotID ?? "") {
            pendingEdit = nil
            ClientLog.note("an edit on \(selectedBotID ?? "a harness bot") is sent as a new message: "
                           + "there is no truncate route", level: .info, category: "send")
            announceNote("This bot cannot edit a sent message — it was sent as a new one.")
        }
        if let edit = pendingEdit, edit.session == sid {
            do {
                _ = try await client.truncateMessages(bot: selectedBotID ?? "",
                                                      session: edit.session,
                                                      fromMessageID: edit.rowID)
                pendingEdit = nil
                // The host has retired this row and everything painted after it; drop them from
                // the screen here rather than waiting for the resume to do it. `TranscriptPaging.merge`
                // joins at the incoming page's first row and keeps everything above it, so a retired
                // row in the older, already-paged half would survive the re-read and stay drawn.
                if let start = transcript.firstIndex(where: { $0.rowID == edit.rowID }) {
                    transcript.removeSubrange(start...)
                }
                // The route closed the engine's live copy, so a resume is what puts this conversation
                // back on the socket with the retired rows gone — and what the prompt below needs in
                // order to have a session to be submitted into.
                await reloadAfterRetire()
            } catch {
                // The link to the old message survives a refusal the owner can wait out (a busy turn,
                // an unreachable host): pressing Send again then retries the *same* operation. A
                // message the host no longer has is the one case where it cannot — the edit applies
                // to nothing, so the text becomes an ordinary message instead of a promise to
                // truncate a row that is gone.
                if let refusal = error as? MessageRetireError,
                   case .refused(let status, _) = refusal, status == 404 {
                    pendingEdit = nil
                }
                draft = text
                lastSendError = Self.retireReason(error)
                ClientLog.note("truncate before resend failed: \(Self.retireReason(error)); "
                               + "the text stays in the composer",
                               level: .error, category: "send")
                return
            }
        } else {
            // An edit chosen in another conversation is not this conversation's to truncate.
            pendingEdit = nil
        }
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
        if !pendingAttachments.isEmpty {
            // A harness turn carries **references**, not bytes: the host stores the file in the bot's
            // own profile folders and answers with the `@image:`/`@file:` line the daemon parses
            // (`harness/images.rs`). The relay's `session.attach` is the engine's RPC, and on a host
            // with no engine it answered "bad response from the server".
            // A harness bot's attachments go to the daemon's route; an engine bot's are the
            // socket's `file.attach`/`image.attach_bytes`. `HostRoute.attach` lists both names.
            let harness = selectedBotID.map { !isEnginePath(.attach, bot: $0) } ?? false
            do {
                for attachment in pendingAttachments {
                    if harness, let events = botEvents, let bot = selectedBotID {
                        let uploaded = try await events.upload(bot: bot, name: attachment.name,
                                                               data: attachment.data,
                                                               isImage: attachment.isImage)
                        refs.append(uploaded.reference)
                        // Cached under the reference the transcript will quote back, so a relaunch
                        // draws the picture without a second round trip.
                        let location = AttachmentLocation.reference(profile: bot,
                                                                    path: uploaded.relativePath)
                        AttachmentImageStore.save(attachment.data, as: location.cacheKey)
                        continue
                    }
                    let receipt = try await client.attach(session: sid, name: attachment.name,
                                                          data: attachment.data,
                                                          isImage: attachment.isImage)
                    if let ref = receipt.refText { refs.append(ref) }
                    // Every file is cached under the key the transcript's later read uses — the
                    // fingerprint of profile + reference (`AttachmentLocation.cacheKey`), never the
                    // bare name: two profiles may hold the same name, and a re-attach with the same
                    // name must not serve this send's stale bytes. The receipt's `path` is exactly
                    // what the row will quote (`@image:<path>`), so this write and the reader's
                    // lookup agree without a host round trip after a relaunch.
                    let sendProfile = selectedBotID ?? ""
                    let cacheLocation = receipt.path.map {
                        AttachmentLocation.reference(profile: sendProfile, path: $0)
                    } ?? AttachmentLocation.uploaded(profile: sendProfile, name: attachment.name)
                    AttachmentImageStore.save(attachment.data, as: cacheLocation.cacheKey)
                }
                pendingAttachments = []
            } catch {
                lastSendError = error.localizedDescription
                ClientLog.note("send with attachments failed: \(error.localizedDescription)",
                               level: .error, category: "send")
                draft = text
                return // keep both the words and the attachments: nothing was sent
            }
        }
        var outgoing = text.isEmpty
            ? refs.joined(separator: "\n")
            : (refs.isEmpty ? text : refs.joined(separator: "\n") + "\n\n" + text)

        // A reply quotes what it answers, in the form every markdown reader knows.
        if let reply = replyTarget {
            let quoted = reply.snippet
                .split(separator: "\n", omittingEmptySubsequences: false)
                .map { "> \($0)" }
                .joined(separator: "\n")
            outgoing = "\(quoted)\n\n" + outgoing
            replyTarget = nil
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
        transcript.append(TranscriptEntry(id: optimisticID, role: .user, text: bubbleText,
                                          at: Date(), attachments: sentAttachments))
        // Remembered for the next launch: a transcript reloaded from the host has no pictures.
        SentAttachmentVault.record(sessionID: sid, text: bubbleText, attachments: sentAttachments)
        if !isMidTurn {
            setStreamed("")
            reasoningText = ""
            compactionNotice = nil
            isStreaming = true
            runningSessions.insert(sid)
        }
        do {
            let delivery = try await submitTurn(sid: sid, text: outgoing)
            if isMidTurn { announce(delivery) }
            // The first prompt is what persists a draft into a real row, so from now on this
            // session resumes like any other.
            draftSessionIDs.remove(sid)
        } catch {
            // **A refused id is not a lost message.** The host's runtime turns over (a restart, a
            // rotation), and the id this pane is holding can be one the host no longer knows: the
            // bridge answers `4007 unknown_session` and the person sees "session not found" over a
            // chat that exists 80 messages deep. Ask the host where that bot's Bot Chat is now, adopt
            // it, and send once more — the transcript is the same conversation either way.
            if let gateway = error as? GatewayError, Self.isForgottenSession(gateway),
               let botID = selectedBotID,
               let canonical = await canonicalChatIdentity(for: botID) {
                ClientLog.note("\(sid) was refused (code \(gateway.rpcError?.code ?? 0)); "
                               + "re-sending to \(botID)'s Bot Chat \(canonical)",
                               level: .info, category: "session")
                if case .opened(let reopened) = await openStoredConversation(canonical, botID: botID,
                                                                             publish: true) {
                    Self.defaults.set(reopened, forKey: Self.endlessKey(botID))
                    do {
                        let delivery = try await submitTurn(sid: reopened, text: outgoing)
                        if isMidTurn { announce(delivery) }
                        draftSessionIDs.remove(reopened)
                        return
                    } catch {
                        ClientLog.note("re-send after re-resolving the Bot Chat failed too: "
                                       + error.localizedDescription, level: .error, category: "send")
                    }
                }
            }
            // A turn the host is already answering is not a dead end — it is the correction path.
            // The fast path above decides by *local* state (`isStreaming`), and a pane re-open or a
            // restored cache drops that flag, so the send left as a second prompt and came back
            // `409 turn_running`: the composer showed "the bot is already answering a turn" and the
            // owner's words went nowhere. Ask the host — `GET /v1/bots/{bot}/turn` is the registry
            // that knows, and it is asked here rather than read from the cached id, because a pane
            // that has forgotten the turn has forgotten the id too, which is the whole failure.
            if Self.isTurnAlreadyRunning(error), let bot = selectedBotID, let events = botEvents,
               let live = try? await events.turnStatus(bot: bot),
               live.running, let turn = live.turnID {
                transcript.removeAll { $0.id == optimisticID }
                if !isMidTurn { isStreaming = true }
                draft = ""
                ClientLog.note("prompt.submit answered 409 turn_running; steering \(turn) instead",
                               level: .info, category: "send")
                await steer(text, turnID: turn)
                return
            }
            if !isMidTurn { isStreaming = false }
            lastSendError = error.localizedDescription
            ClientLog.note("prompt.submit failed: \(error.localizedDescription)",
                           level: .error, category: "send")
            draft = text // never lose what the user typed
            // By id, not by position: switching bots or sessions while the submit was in flight
            // empties the transcript, and a blind `removeLast()` would trap on it.
            transcript.removeAll { $0.id == optimisticID }
        }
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
    private func submitTurn(sid: SessionID, text: String) async throws -> TurnDelivery {
        // A bot the host says runs on the daemon is **never** written to the relay socket, and a
        // host that has told us it has no engine has no socket to write a turn to at all. Without
        // the HTTP client there is no path for such a bot, so refusing is the honest answer — not
        // the socket, which on that host waits for a reconnection that never comes.
        let daemonBot = selectedBotID.map { turnRoute(for: $0) == .harness } ?? false
        if (daemonBot || enginePresence == .absent), botEvents == nil {
            throw BotEventsError.notHarnessBacked
        }
        // The table's answer, not a second opinion (`HostRoute.send`).
        guard let bot = selectedBotID, case .host = path(for: .send, bot: bot),
              let events = botEvents else {
            return try await client.submit(session: sid, text: text)
        }
        // Subscribe **before** the prompt, and wait for the stream to be open. The daemon publishes
        // a turn's frames to whoever is attached at that moment, so a POST that beats the dial is a
        // turn the person watches as "nothing happening" — the 15-second gap in the owner's log.
        // `ensureStream` is idempotent for this bot and conversation, so a stream already open
        // (opened when the bot was selected) costs nothing and is never re-dialled per turn.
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
        harnessStreamBot = bot
        observeHarnessEvents()
        _ = try await events.send(bot: bot, text: text)
        // A turn can end before this POST returns (a refusal, or an answer with no text). The
        // spinner follows the host's registry from the first moment, not a local timer: if `/turn`
        // already says it is over, this clears it now instead of waiting for a terminal frame that
        // may have been published before the stream attached.
        await refreshHarnessTurnState(bot, evenWhileSending: true)
        return .unknown
    }

    /// Ask the host which path serves `bot`, and remember the answer for this launch.
    ///
    /// `GET /v1/bots/{bot}/turn` is the daemon's own statement — `200` for a bot with a harness
    /// binding, `404` for one without — so the client never infers the path from a reply or a guess.
    /// A host that cannot answer (offline, 5xx) caches nothing: the bot stays on the relay path it
    /// has always had, and the question is asked again on the next send.
    private func resolveTurnRoute(for bot: BotID) async {
        guard let events = botEvents else { return }
        guard let route = try? await events.route(for: bot) else { return }
        turnRoutes[bot] = route
    }

    /// Point the event stream at the bot on screen, or at nothing when that bot runs on the relay.
    ///
    /// Called when a bot is selected and before the first send. `start` is idempotent for the same
    /// bot and conversation, so a re-appearing view cannot open a second stream and double a delta.
    private func syncTurnStream(bot: BotID) async {
        guard let events = botEvents else { return }
        await resolveTurnRoute(for: bot)
        guard turnRoute(for: bot) == .harness else {
            if harnessStreamBot != nil {
                await events.stop()
                harnessStreamBot = nil
            }
            return
        }
        // The conversation the frames are drawn into: the one on screen for this bot, or the
        // daemon's own `harness-<bot>` when nothing is open yet — without an id the frames would
        // land nowhere, and a turn started on another device must still be visible here.
        let session: SessionID
        if selectedBotID == bot, let open = selectedSessionID {
            session = open
        } else {
            session = BotEventsClient.transcriptSession(for: bot)
        }
        await events.start(bot: bot, session: session)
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
        guard let events = botEvents else { return nil }
        let epoch = botEpoch
        let session = BotEventsClient.transcriptSession(for: botID)
        selectedSessionID = session
        isOpeningConversation = true
        defer { isOpeningConversation = false }
        await syncTurnStream(bot: botID)
        do {
            let page = try await events.transcript(bot: botID, limit: Self.harnessTranscriptPage)
            // The bot may have been left (or another tap started) while the page was in flight; a
            // late answer must not fill a pane that now belongs to somebody else.
            guard epoch == botEpoch, selectedBotID == botID else { return nil }
            transcript = page.rows.compactMap(Self.harnessEntry)
            transcriptOwner = botID
            historyTotal = page.total
            earlierCursor = page.cursor.map { Int($0) }
            earlierLoads = 0
            earlierAnchor = nil
            if let newest = page.rows.last?.at { transcriptHostStamp[botID] = newest }
            selectedSessionID = session
            return session
        } catch BotEventsError.notHarnessBacked {
            // The roster said harness and the transcript route says engine. The route is the same
            // authority the send path uses, so follow it rather than argue with it.
            turnRoutes[botID] = .relay
            await botEvents?.rememberRoute(.relay, for: botID)
            ClientLog.note("\(botID) has no stored harness transcript; the relay serves it",
                           level: .warning, category: "session")
            lastSendError = "this bot's conversation is served by the engine"
            return nil
        } catch {
            lastSendError = "could not open the conversation: \(error.localizedDescription)"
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
        guard let events = botEvents else { return false }
        do {
            let page = try await events.transcript(
                bot: botID,
                limit: max(Self.harnessTranscriptPage, transcript.count)
            )
            guard selectedBotID == botID else { return false }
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
            return true
        } catch {
            ClientLog.note("harness transcript refresh failed: \(error.localizedDescription)",
                           level: .warning, category: "session")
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
                               text: row.text, at: row.at)
    }

    /// Say what the host did with a mid-turn message, in the composer's own words, then let it go.
    private func announce(_ delivery: TurnDelivery) {
        let text: String
        switch delivery {
        case .steered: text = "Steered into the turn that is running"
        case .redirected: text = "The running turn is being redirected to this"
        case .queued: text = "Queued — it runs as soon as this turn ends"
        case .streaming, .unknown: text = "Sent — joining the turn that is running"
        }
        announceNote(text)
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
        if let bot = selectedBotID, case .host = path(for: .cancel, bot: bot),
           let events = botEvents {
            announceNote("Stopping…")
            do {
                _ = try await events.stop(bot: bot)
            } catch {
                ClientLog.note("stop of \(bot) failed: \(error.localizedDescription)",
                               level: .warning, category: "session")
                announceNote("Could not stop the turn: \(error.localizedDescription)")
            }
            // The owner pressed Stop; the composer is idle the moment they did. A turn that was
            // already finishing publishes `turn.idle` on its own, and one the host could not find
            // costs the owner nothing to be told "nothing to stop" while the field is usable again.
            isStreaming = false
            return
        }
        guard let sid = selectedSessionID else { return }
        try? await client.interrupt(session: sid)
    }

    // MARK: Sessions (macOS workspace additions)

    /// Start a fresh session on the host and open it.
    ///
    /// The list is reloaded *before* selecting so the new row exists in the sidebar by the
    /// time the conversation pane switches to it.
    public func newSession(model: String? = nil, provider: String? = nil) async {
        // On a host that serves this bot, "a new session" **is** the conversation reset: one bot
        // has one endless conversation, and starting another means putting this one away. The
        // daemon's route is the same one `resetConversation` uses (`POST …/conversation/reset`), so
        // `/new` and `/reset` land in the same place instead of one of them being the menu item
        // that cannot work on the very host the app is pointed at.
        if let bot = selectedBotID, case .host = path(for: .sessionCreate, bot: bot) {
            await startHostConversation(bot, announced: "Started a new conversation")
            return
        }
        // A capability this host cannot serve says so before anything is dialled. On an engine host
        // whose engine is absent this is the refusal, not a socket error.
        if case .unavailable(let why) = path(for: .sessionCreate, bot: selectedBotID) {
            lastSendError = why
            announceNote(why)
            return
        }
        sessionsLoading = true
        defer { sessionsLoading = false }
        do {
            let created = try await client.createSession(model: model, provider: provider, profile: selectedBotID)
            // `session.create` mints a **draft**: the gateway deliberately writes no row until the
            // first prompt (so abandoned launches do not litter "Untitled" sessions). A draft is
            // therefore not resumable — `session.resume` answers 4007 "session not found" — and the
            // create reply is already everything the pane needs. Adopt it instead of selecting it,
            // which used to fire that resume and paint "could not resume session" as a dead host.
            draftSessionIDs.insert(created)
            selectedSessionID = created
            transcript = []
            // An empty pane owns nobody: the next resume states whose rows these are, and a stale
            // owner here would refuse that write.
            transcriptOwner = nil
            setStreamed("")
            isStreaming = false
            pendingRequests = []
            lastSendError = nil
            if isEnginePath(.sessionsList, bot: selectedBotID) {
                sessions = try await client.listSessions(limit: 50, profile: selectedBotID,
                                                         includeHidden: true)
            } else {
                sessions = []
            }
        } catch {
            lastSendError = "could not start a session: \(error.localizedDescription)"
            ClientLog.note("session.create failed: \(error.localizedDescription)",
                           level: .error, category: "session")
        }
    }

    /// True while a created session has no row on the host yet (see `newSession`).

    // MARK: Endless conversation

    /// The one conversation this bot has: open the host's canonical Bot Chat, or make this bot's
    /// existing conversation into it.
    ///
    /// Dunebot already has an answer to "where is the forever-chat": the session titled exactly
    /// `Bot Chat`, born hidden, resolved by name on every open, and shared by Desktop, the TUI,
    /// `dunebot -p <bot> chat -c "Bot Chat"`, cron `bot-chat` delivery and bot-to-bot messages. This
    /// method opens **that** session, so the conversation here is the same conversation the official
    /// app and the desktop show — and so a routine's report or another bot's DM lands in the chat the
    /// user is actually reading. `CanonicalBotChat` holds the decision; this carries it out:
    ///
    /// 1. the host names a Bot Chat → resume its **live tip** (the id rotation compaction moves the
    ///    registry name away from);
    /// 2. the host has none, but this bot already had a Dunebot conversation → open it and give it the
    ///    canonical name, so the user's history becomes the shared chat instead of being stranded
    ///    behind a fresh empty one;
    /// 3. neither → mint the canonical chat exactly as Desktop does (`title`, `hidden`,
    ///    `follow_profile_config`).
    ///
    /// The bridge pointer (`GET`/`PUT /v1/bots/{profile}/session`) demotes to a cache: it still
    /// answers for the bot list's previews and for an older build or an unreadable host, but it no
    /// longer decides which conversation the app considers this bot's. Every identity read fails
    /// open — a host that cannot be asked leaves this device on its cached conversation, and nothing
    /// about that leg lands in `lastSendError`.
    ///
    /// A stored id stays resumable until the host forgets the session: `4001` is "session not
    /// found" and `4007` is the same for an id from another profile, and only those two justify
    /// opening a new conversation. Any other failure (a timeout, a dead socket) is reported
    /// instead — starting a blank conversation over a transient error would hide the user's
    /// history behind a new empty one.
    /// Hand-picked sessions waiting to be honoured once, by bot.
    ///
    /// `endlessSession(for:)` resolves the host's canonical `Bot Chat` on every appear, so a
    /// conversation picked by hand has to be recorded here or it is overruled a moment later.
    private var pinnedSessionPicks: [String: SessionID] = [:]

    /// Open a session the user picked by hand (the All Sessions sheet) and make the pick stick.
    ///
    /// The bot is switched first because the sheet's rows are scoped to the selected bot and the
    /// model only lists sessions for the conversation it holds; the pick is recorded before the
    /// resume so an appear that lands mid-request still honours it.
    public func openSession(_ id: SessionID, for botID: String) async {
        if botID != selectedBotID {
            captureConversation(for: selectedBotID)
            resetForBotSwitch()
            // [B2 navigation] a row in All Sessions: the owner picked a conversation on this bot.
            selectedBotID = botID
            await loadModelLabel()
        }
        // A harness bot has exactly one stored conversation, and it is the daemon's, not a list of
        // engine sessions. Opening it is the same read as the bot row — there is no id to resume.
        if harnessOwns(botID) {
            pinnedSessionPicks[botID] = nil
            _ = await openHarnessConversation(botID)
            return
        }
        pinnedSessionPicks[botID] = id
        if selectedSessionID != id { await select(id) }
    }

    /// Which conversation a bot owns, **without moving the screen**.
    ///
    /// A pure lookup for anything that needs the id rather than the conversation: a notification
    /// body, a background sweep, a second screen. `endlessSession(for:)` resolves *and selects*, and
    /// a background caller using it is what made the selection oscillate (and the transcript reset
    /// behind the owner's back) — so the two are separate doors now, and this one touches no
    /// published state, sends no `session.resume` and paints nothing.
    ///
    /// `endlessSession(for:select: false)` is this same answer through the other door, for a caller
    /// that already thinks in terms of the open.
    ///
    /// [B2 lookup] Order is the same one the open uses: a pick made by hand outranks everything, then
    /// the host's own canonical Bot Chat, then whatever id this device remembered.
    public func conversationID(for botID: String) async -> SessionID? {
        if let pinned = pinnedSessionPicks[botID] { return pinned }
        if let canonical = await canonicalChatIdentity(for: botID) { return canonical }
        guard let stored = Self.defaults.string(forKey: Self.endlessKey(botID)),
              !stored.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return stored
    }

    /// The one door that both **resolves a conversation and moves the screen**.
    ///
    /// `select` is the whole point (B2). Only navigation may ask for it — a bot row, the workspace's
    /// restore, Reset chat, the empty chat's "start", Compress on a bot with nothing open. Anything
    /// that merely needs to know which conversation a bot owns passes `select: false` (or calls
    /// `conversationID(for:)` directly) and gets the id with no published state touched: no capture
    /// of the transcript, no pane reset, no `selectedBotID` write.
    ///
    /// The failure this splits apart: a *lookup* — a preview, a notification body, a background
    /// summary, an unread sweep — reached this door, ran the side effects below, and selected the bot
    /// it only meant to ask about. Several of those in flight at once is the selection oscillating
    /// between bots while the owner reads one conversation, and the transcript repainting under them.
    /// Every call site carries a `[B2 navigation]` or `[B2 lookup]` marker saying which it is.
    public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {
        // A lookup is not a navigation: answer with the id and stop. The branch is first on purpose —
        // everything below it, including the capture/reset/select block, is navigation's work.
        guard select else { return await conversationID(for: botID) }
        if botID != selectedBotID {
            // The transcript, tools and streaming state on screen belong to the bot being left —
            // but they are worth keeping first: a return visit paints from the snapshot and lets
            // the resume below refresh it, instead of starting from an empty pane.
            captureConversation(for: selectedBotID)
            resetForBotSwitch()
            let previous = selectedBotID
            // [B2 navigation] the move itself: this branch is reached only with `select: true`, and a
            // lookup returned at the guard above.
            selectedBotID = botID
            // The one thing worth a log line here: navigation should be the only caller, so a second
            // name inside a few seconds is an oscillation rather than a person clicking.
            ClientLog.note("opened \(botID) (was \(previous ?? "nothing"))",
                           level: .info, category: "session")
        }
        // Cached, so the pane has something the instant it is asked; nothing cached means the
        // resume is the first thing that will exist, and the pane should say "opening", not
        // "start the conversation".
        let restored = restoreConversation(for: botID)
        isOpeningConversation = !restored
        defer { isOpeningConversation = false }
        // **A harness bot has no engine conversation to resolve.** Its transcript is the daemon's
        // `harness-<bot>`, read over HTTP, and it is subscribed on the bot's event stream. Before
        // this branch the open ran `session.list` and `session.resume` against an engine that is not
        // there, and reported the failure as a dead host — the screen the owner reported as "There
        // was a bad response from the server". It sits after the cached paint on purpose: like the
        // engine path, the pane must have its rows before the first round trip.
        if botEvents != nil {
            if turnRoutes[botID] == nil { await resolveTurnRoute(for: botID) }
            if turnRoute(for: botID) == .harness {
                return await openHarnessConversation(botID)
            }
        }
        // **The disk copy, before either round trip.** This is the whole difference between a cold
        // tap on an 8,000-row chat showing its newest rows at once and showing "Opening…" for two
        // round trips first: `loadModelLabel` (`model.options`) and `canonicalChatIdentity`
        // (`session.list`) used to run before `openStoredConversation` reached the cache at all, so
        // the only copy of a long chat a fresh launch had was behind both of them.
        //
        // The hint is the id this device remembered (or a pick made in All Sessions) — all the cache
        // needs. The canonical identity below may disagree; the resume then replaces the pane with
        // the host's rows, and the cache is never the authority, only the first frame.
        if await paintDiskCopy(for: botID) { isOpeningConversation = false }
        // A cache is only allowed to stand in for a host read when the app can *prove* the host has
        // written nothing since. Three independent facts say otherwise, and any one of them means
        // the resume runs (the cached rows stay on screen while it does, so the pane is never
        // blank):
        //
        //   - the bot's unread badge is up: something arrived after the snapshot was taken;
        //   - the host's own newest stamp for this bot is newer than the stamp the snapshot
        //     contains (`botPreviewTimes`, a *host* stamp, compared only with another host stamp,
        //     so no device clock is involved);
        //   - the socket named a session for this bot that is not the one on screen.
        //
        // An **unknown** host stamp is not proof of quiet. A preview the sweep has not delivered
        // yet leaves `botPreviewTimes` nil, and reading that as "nothing new" is exactly how a reply
        // stayed invisible for the whole freshness window — reported as "a message arrives but the
        // thread does not show it until you switch away and back", with the sweep finding the newer
        // message a moment later. So the cache is kept only when the newest stamp is known to be no
        // newer, or when the snapshot itself was read off the host during this launch's sweep.
        let cachedHost = conversationCacheHostStamp[botID] ?? .distantPast
        let hostNewest = botPreviewTimes[botID]
        // A newer stamp is only news when the message it belongs to is one the snapshot does not
        // already hold. The list's third line *is* that message, projected the same way, so when
        // the snapshot's last row reads as that line the host has confirmed the snapshot rather
        // than outrun it. This is the fact a capture cannot record (see `holdsNewestLine`), and
        // without it every return visit inside the window re-read a thread that had not moved.
        let listNamesSomethingNew = botPreviews[botID].map { !holdsNewestLine($0, for: botID) } ?? true
        let hostIsAhead = (hostNewest ?? .distantPast) > cachedHost && listNamesSomethingNew
        // A sweep read is the host's own state as of that moment, so an unreported stamp adds
        // nothing to it; a captured transcript needs the stamp before it can be called current.
        let hostIsKnown = hostNewest != nil || conversationCacheReadFromHost[botID] == true
        let hostKnownQuiet = hostIsKnown && !hostIsAhead
        let unread = unreadBots.contains(botID) || (unreadCounts[botID] ?? 0) > 0
        // The session this bot's snapshot holds, not whichever id the *previous* bot left selected:
        // the comparison used to be made against the old window's session, which is never in
        // `unseenSessions`, so a moved conversation read as "the socket said nothing".
        let cachedSession = conversationCache[botID]?.sessionID ?? selectedSessionID
        // Translate before comparing: an id the socket announced may be a *runtime* id for a session we
        // already hold, and comparing it raw read as "the socket named a newer session" on every return
        // (see `noteUnseen`), which resumed and re-painted the transcript for no reason.
        let socketSaidSo = unseenSessions.contains { announced in
            let known = sessionAliases[announced] ?? announced
            return known == cachedSession || sessionBots[known] == botID
        }
        // **The ceiling, before anything is opened.** A Bot Chat at or past the owner's "Start a new
        // chat after" setting is rolled here, so this open lands on the fresh conversation instead
        // of spending its whole deadline on the 4.5 MB one (`cody`: 6,806 messages, 120 s timeout,
        // no open at all).
        //
        // It sits above the cached-pane shortcut on purpose: a snapshot of a 6,000-row chat paints
        // instantly, and trusting that paint would postpone the roll for as long as the owner keeps
        // coming back. `max(historyTotal, transcript.count)` is what this device already knows about
        // the conversation — 0 on a cold open, where the host must be asked; the restored total
        // otherwise — and it is only used to decide whether asking the host is worth a round trip.
        // The decision itself is always the host's count, inside `rollBotChatIfNeeded`.
        //
        // A pick from All Sessions outranks it: the owner asked for a specific conversation, and a
        // roll changes which chat the *bot* owns.
        let knownSize = max(historyTotal, transcript.count)
        if pinnedSessionPicks[botID] == nil, let ceiling = botChatLimit,
           knownSize == 0 || knownSize >= ceiling,
           let rolled = await rollBotChatIfNeeded(for: botID) {
            ClientLog.note("opened \(botID) on the fresh Bot Chat \(rolled) the ceiling minted",
                           level: .info, category: "session")
            return rolled
        }
        if restored, pinnedSessionPicks[botID] == nil, connection.isLive,
           let stamp = conversationCacheStamp[botID],
           Date().timeIntervalSince(stamp) < conversationCacheFreshness,
           hostKnownQuiet, !unread, !socketSaidSo {
            ClientLog.note("returned to \(botID) from cache "
                           + "(\(Int(Date().timeIntervalSince(stamp)))s old), no resume: the cache "
                           + "already holds the host's newest message",
                           level: .info, category: "cache")
            return selectedSessionID
        }
        // The mirror of that line, so a resume the cache made necessary is never silent either: it
        // names which fact overruled the snapshot.
        if restored, let stamp = conversationCacheStamp[botID],
           Date().timeIntervalSince(stamp) < conversationCacheFreshness,
           pinnedSessionPicks[botID] == nil, connection.isLive,
           (!hostKnownQuiet || unread || socketSaidSo) {
            var reasons: [String] = []
            if unread { reasons.append("the bot has unread activity since the snapshot") }
            if hostIsAhead { reasons.append("the host's newest message is newer than the snapshot") }
            if hostNewest == nil && conversationCacheReadFromHost[botID] != true {
                reasons.append("the host's newest message is not known yet")
            }
            if socketSaidSo { reasons.append("the socket named a newer session for this bot") }
            ClientLog.note("returned to \(botID) from cache "
                           + "(\(Int(Date().timeIntervalSince(stamp)))s old), resuming: "
                           + reasons.joined(separator: "; "),
                           level: .info, category: "cache")
        }
        // A pick made in All Sessions outranks the canonical chat exactly once, and it is checked
        // after the cached paint (a pick may have nothing cached, and the pane must not flash
        // empty while the resume runs) and before the canonical plan (which would otherwise resume
        // `Bot Chat` and replace the conversation the user just chose). Consumed here, so the
        // *following* visit goes back to the bot's endless conversation, which must not drift.
        if let picked = pinnedSessionPicks.removeValue(forKey: botID) {
            await loadModelLabel()
            // `self.` because the `select:` parameter of this function shadows the method of the same name.
            await self.select(picked)
            return selectedSessionID
        }
        await loadModelLabel()
        // **One authority: the host's own canonical chat, found by identity.** The host keeps exactly
        // one endless conversation per bot as a row titled "Bot Chat" in that bot's own store, and its
        // id is durable (aria's, for instance, survived a `ws_orphan_reap` with its 80 messages). The
        // hero client never stores an id at all — it looks the identity up — which is why it has no
        // session problems to have. Anything this device remembered is a hint at best: a runtime id
        // stops resolving the moment the host's runtime turns over, and the ladder below then used to
        // mint a blank conversation over one that still existed.
        if let canonical = await canonicalChatIdentity(for: botID) {
            if case .opened(let opened) = await openStoredConversation(canonical, botID: botID, publish: true) {
                Self.defaults.set(opened, forKey: Self.endlessKey(botID))
                return opened
            }
            ClientLog.note("the host's own Bot Chat for \(botID) (\(canonical)) would not open; "
                           + "falling back to the remembered ids", level: .info, category: "session")
        }
        let key = Self.endlessKey(botID)
        let plan = CanonicalBotChat.plan(host: await canonicalChatState(for: botID),
                                        legacy: await bridgePointerID(for: botID),
                                        local: Self.defaults.string(forKey: key))
        switch plan.step {
        case .resume(let stored):
            switch await openStoredConversation(stored, botID: botID, publish: plan.publishCache) {
            case .opened(let opened): return opened
            case .failed: return nil
            // The host forgot that id. Before minting a blank conversation, adopt the newest one this
            // bot actually has — a stale id is not the same thing as an empty bot, and treating it as
            // one is what made an existing conversation look deleted.
            case .forgotten:
                if let recovered = await newestExistingConversation(for: botID),
                   recovered != stored,
                   case .opened(let opened) = await openStoredConversation(recovered, botID: botID,
                                                                          publish: plan.publishCache) {
                    ClientLog.note("recovered \(botID)'s conversation as \(recovered) after \(stored) "
                                   + "was refused", level: .info, category: "session")
                    return opened
                }
                return await mintCanonicalChat(for: botID)
            }
        case .adopt(let stored):
            switch await openStoredConversation(stored, botID: botID, publish: plan.publishCache) {
            case .opened(let opened):
                // The conversation this bot already had becomes the shared chat. Doing this after
                // the resume, not before, keeps a failed open from renaming a session the user
                // never got to see.
                await adoptAsCanonicalChat(opened, botID: botID)
                return opened
            case .failed: return nil
            case .forgotten: return await mintCanonicalChat(for: botID)
            }
        case .create:
            return await mintCanonicalChat(for: botID)
        }
    }

    /// What an attempt to open a stored conversation came to.
    enum OpenOutcome {
        case opened(SessionID)
        /// The host answered `4001`/`4007`: this id no longer exists for this bot.
        case forgotten
        /// Reported to the user; the conversation is not open.
        case failed
    }

    /// Resume one stored id and put it on screen.
    ///
    /// A cold start is the case this got wrong. The socket may still be coming up, and the first
    /// resume then failed as a *transport* failure — which reached the user as "could not open the
    /// conversation: … Software caused connection abort" with the cached transcript behind a banner,
    /// and no retry anywhere, so the only cure was to back out of the bot and come in again.
    ///
    /// A transport failure now dials once (silently, ahead of the backoff) and asks again. A resume
    /// the host *refused* — `4001`/`4007`, a forgotten id — is still never papered over: that path is
    /// unchanged, because replacing it is how a live conversation gets mistaken for an empty bot.
    func openStoredConversation(_ stored: SessionID, botID: String,
                                publish: Bool) async -> OpenOutcome {
        // Read *before* the first await: a bot switch (or a second open) moves `botEpoch` while the
        // resume is in flight, and the answer that lands afterwards belongs to a conversation the
        // user has already left. That late write is the "a bot's window shows another bot's
        // messages" report — it lands in whichever window is now on screen.
        let epoch = botEpoch
        // Cache-first here too: the stored id is resumed the slow way, so the copy this device
        // already has belongs on screen now rather than after the call returns.
        if transcript.isEmpty {
            await paintCachedConversation(stored, botID: botID)
        }
        do {
            try await adoptStoredConversation(stored, botID: botID, publish: publish,
                                              epoch: epoch)
            return .opened(stored)
        } catch is CancellationError {
            // Leaving the screen cancels the open-in-flight; the next visit resumes normally.
            return .failed
        } catch {
            if let gateway = error as? GatewayError, Self.isForgottenSession(gateway) {
                return await forgetStoredConversation(stored, botID: botID)
            }
            guard TransportFailure.isTransport(error) else {
                return await reportOpenFailure(error, stored: stored, botID: botID)
            }
            // One silent retry, never two: a socket that is still down after a forced dial is a
            // failure the user has to see.
            ClientLog.note("resume of \(stored) hit the transport (\(error.localizedDescription)); "
                           + "reconnecting once", level: .warning, category: "session")
            guard await connectNow(reason: "a resume hit a dead socket") else {
                return await reportOpenFailure(error, stored: stored, botID: botID)
            }
            do {
                try await adoptStoredConversation(stored, botID: botID, publish: publish,
                                              epoch: epoch)
                return .opened(stored)
            } catch is CancellationError {
                return .failed
            } catch {
                if let gateway = error as? GatewayError, Self.isForgottenSession(gateway) {
                    return await forgetStoredConversation(stored, botID: botID)
                }
                return await reportOpenFailure(error, stored: stored, botID: botID)
            }
        }
    }

    /// One resume, applied to the screen. Throws so the caller decides what a failure means: a
    /// forgotten id is recoverable, a dead socket is retryable, anything else is the user's to read.
    ///
    /// `epoch` is `botEpoch` as it stood when the open began. A resume that answers after a bot
    /// switch is thrown away rather than drawn: the rows belong to the conversation the user left.
    private func adoptStoredConversation(_ stored: SessionID, botID: String,
                                         publish: Bool, epoch: Int) async throws {
        let resumed = try await client.resumeSession(stored, profile: botID)
        // After the await, never before it: the counter exists to notice what moved while we waited.
        guard epoch == botEpoch, selectedBotID == botID else {
            ClientLog.note("dropped a resume for \(botID) (\(stored)): "
                           + "\(selectedBotID ?? "no bot") is on screen now",
                           level: .info, category: "session")
            throw CancellationError()
        }
        selectedSessionID = stored
        // The host has just named the conversation this bot owns, which is the one fact an open can
        // offer about a stored number: if the record was measured on *this* session it is put back
        // (a cold launch's number, or one a pick in All Sessions pushed off screen); if it was not,
        // nothing is drawn. Nothing on the wire reports usage here — see `restoreContextUsage`.
        restoreContextUsage(for: botID, session: stored)
        adoptResume(resumed.entries, cursor: resumed.earlierCursor,
                    total: resumed.historyTotal, sessionID: stored, botID: botID)
        pendingRequests = resumed.openRequests
        adopt(resumed, session: stored)
        markTranscriptCurrent()
        unseenSessions.remove(stored)
        unseenSessionOrder.removeAll { $0 == stored }
        captureConversation(for: botID)
        cacheTranscriptSoon(stored)
        // The resume carried the newest page only; fetch a few more behind it so scrolling back
        // does not mean tapping "load earlier" forty times.
        scheduleHistoryBackfill()
        // Reactions belong to the conversation, not to the pane: read the host's the moment it is
        // the one on screen. Waiting for the next socket `ready` is what left a badge set on the
        // other device invisible in a conversation that had just been opened.
        refreshReactions()
        // Whatever actually opened is the best cache this device can keep — including a host id
        // that replaced a different local one. The DURABLE key is what gets stored: the runtime id
        // is minted per attach and stops resolving when the host's runtime goes away, which is how
        // a device ends up being told "session not found" about its own conversation and opening a
        // blank one instead (seen live 2026-11-16 22:48 for `aria`).
        Self.defaults.set(resumed.storedSessionID ?? stored, forKey: Self.endlessKey(botID))
        if publish {
            await publishSharedSession(stored, for: botID)
        }
    }

    /// The host does not know this id any more: drop the hint, keep the cache honest, and let the
    /// caller mint or adopt a real conversation.
    private func forgetStoredConversation(_ stored: SessionID, botID: String) async -> OpenOutcome {
        // Forget it locally too, so an offline open does not retry a dead id.
        Self.defaults.removeObject(forKey: Self.endlessKey(botID))
        await diskCache.discard(stored)
        return .forgotten
    }

    /// Say why the open failed, and put whatever this device already had back on screen.
    private func reportOpenFailure(_ error: Error, stored: SessionID,
                                   botID: String) async -> OpenOutcome {
        lastSendError = "could not open the conversation: \(error.localizedDescription)"
        ClientLog.note("resume of the stored session failed: \(error.localizedDescription)",
                       level: .error, category: "session")
        await paintCachedConversation(stored, botID: botID)
        return .failed
    }

    /// The id of the host's canonical chat for this bot, or nil when it has none yet.
    ///
    /// The host's own rule: one endless conversation per bot, titled `Bot Chat`, living in that bot's
    /// store. `aria`'s carries `ws_orphan_reap` as its end reason and still holds its 80 messages,
    /// because the host exempts that row from reaping and un-archives it after an accident (#92687) —
    /// lifetime rules a client cannot invent, only use. Hidden rows are preferred; a row filed by hand
    /// under the same name is only taken when no hidden one exists.
    func canonicalChatIdentity(for botID: String) async -> SessionID? {
        // One lookup per bot per `canonicalChatIdentityFreshness`: the answer is the Bot Chat's name,
        // which does not change between two taps, and asking again is a whole round trip in front of a
        // conversation the person is waiting for.
        if let cached = canonicalChatIDCache[botID],
           let stamp = canonicalChatIDStamp[botID],
           Date().timeIntervalSince(stamp) < Self.canonicalChatIdentityFreshness {
            return cached
        }
        guard connection.isLive else { return canonicalChatIDCache[botID] }
        // The Bot Chat is the engine's own row; a bot the daemon serves has one conversation and no
        // name to look up.
        guard isEnginePath(.sessionsList, bot: botID) else { return canonicalChatIDCache[botID] }
        do {
            let sessions = try await client.listSessions(limit: 20, profile: botID, includeHidden: true)
            guard let id = sessions.first(where: { $0.title == CanonicalBotChat.title })?.id else {
                return nil
            }
            canonicalChatIDCache[botID] = id
            canonicalChatIDStamp[botID] = Date()
            return id
        } catch {
            ClientLog.note("could not look up \(botID)'s Bot Chat: \(error.localizedDescription)",
                           level: .info, category: "session")
            return nil
        }
    }

    /// The newest conversation this bot already has, or nil when it genuinely has none.
    ///
    /// A stored id that no longer resolves used to send the app straight to `.create`, which is how a
    /// conversation that still existed on the host appeared to be gone: the person opened the bot, got a
    /// blank chat, and their history was only reachable through All Sessions. The roster can answer this
    /// — one read, newest first — so the recovery adopts it instead of inventing a new one.
    func newestExistingConversation(for botID: String) async -> SessionID? {
        guard isEnginePath(.sessionsList, bot: botID) else { return nil }
        do {
            let sessions = try await client.listSessions(limit: 20, profile: botID, includeHidden: true)
            // The Bot Chat by name first — that is the host's own identity for the endless chat. Then
            // the newest conversation that actually holds messages: a bot's store is full of untitled
            // zero-message sessions, and adopting one of those opened a 545-message bot blank (crony,
            // atlas and anika, reported 2026-11-17).
            if let named = sessions.first(where: { $0.title == CanonicalBotChat.title })?.id {
                return named
            }
            return (sessions.first { $0.messageCount > 0 } ?? sessions.first)?.id
        } catch {
            Self.noteSessionSync("could not list “\(botID)”'s conversations: \(error.localizedDescription)")
            return nil
        }
    }

    /// What the host says this bot's canonical chat is, or `.unavailable` when it cannot be asked.
    ///
    /// Never throws and never surfaces an error: an identity read that failed must not put a message
    /// in front of a conversation that can still open from the cache.
    private func canonicalChatState(for botID: String) async -> CanonicalBotChat.HostState {
        // `profiles.list`'s canonical-chat answer is the engine's; a bot this host serves has one
        // conversation, so there is nothing to ask and nothing to share.
        guard case .engine = path(for: .botsList, bot: botID) else { return .unavailable }
        do {
            return try await client.canonicalBotChat(forProfile: botID)
        } catch {
            Self.noteSessionSync("could not read the host's Bot Chat for “\(botID)”: "
                                 + "\(error.localizedDescription); using this device's conversation")
            return .unavailable
        }
    }

    /// The bridge's pointer, when it answered with something resumable.
    private func bridgePointerID(for botID: String) async -> String? {
        if case .value(let id) = await sharedSessionPointer(for: botID) { return id }
        return nil
    }

    /// Name an existing conversation `Bot Chat`, making it the host's canonical chat.
    ///
    /// Best-effort by design: a failure here leaves the conversation open and working, just not
    /// shared with Desktop and the official app, which is strictly better than refusing to open it.
    private func adoptAsCanonicalChat(_ stored: SessionID, botID: String) async {
        guard isEnginePath(.sessionTitle, bot: botID) else { return }
        do {
            try await client.titleSession(stored, title: CanonicalBotChat.title, profile: botID)
            ClientLog.note("named \(stored) “\(CanonicalBotChat.title)” for \(botID): this bot's "
                           + "conversation is now the shared one",
                           level: .info, category: "session")
        } catch {
            if CanonicalBotChat.isTitleConflict(error) {
                // Another row holds the name — the other device, or Desktop, minted the Bot Chat
                // while this one was opening its legacy conversation. Do not fight it: the next open
                // resolves the host's row and lands there.
                Self.noteSessionSync("“\(botID)” already had a Bot Chat on the host; the conversation "
                                     + "opened here stays separate until the next open")
                return
            }
            Self.noteSessionSync("could not name \(stored) “\(CanonicalBotChat.title)” for “\(botID)”: "
                                 + "\(error.localizedDescription)")
        }
    }

    /// Mint this bot's canonical Bot Chat (`title` + `hidden`, exactly as Desktop does).
    ///
    /// The two recoverable failures both mean "a canonical chat exists already", and neither should
    /// ever be shown as "could not start a conversation":
    ///
    /// * the host refuses the name because a row holds it — if that row is the conversation this
    ///   device just reset, retire it and mint (bounded once, so two devices resetting at each other
    ///   cannot ping-pong); otherwise open the row that holds it, because minting a second
    ///   conversation next to a real Bot Chat is the failure Desktop documents as "retry, never
    ///   mint";
    /// * the gateway is too old to accept `title`/`hidden` at create — fall back to the
    ///   pre-canonical plain create rather than leaving the user with no conversation at all.
    private func mintCanonicalChat(for botID: String, retrying: Bool = false) async -> SessionID? {
        guard isEnginePath(.sessionCreate, bot: botID) else { return nil }
        do {
            let created = try await client.createCanonicalSession(profile: botID,
                                                                 idempotencyKey: "bot-chat:\(botID)")
            return await adoptCreated(created, botID: botID)
        } catch {
            if CanonicalBotChat.isTitleConflict(error), !retrying {
                var holder: SessionID?
                if case .canonical(let existing) = await canonicalChatState(for: botID) {
                    holder = existing
                }
                if let holder {
                    if Self.defaults.string(forKey: Self.resetKey(botID)) == holder {
                        await retireCanonicalChat(holder, botID: botID)
                        return await mintCanonicalChat(for: botID, retrying: true)
                    }
                    Self.noteSessionSync("“\(botID)” already has a Bot Chat on the host; opening it "
                                         + "instead of creating a second")
                    if case .opened(let opened) = await openStoredConversation(holder, botID: botID,
                                                                              publish: true) {
                        return opened
                    }
                    return nil
                }
            }
            if CanonicalBotChat.isUnsupported(error), !retrying {
                Self.noteSessionSync("this host does not accept a titled create for “\(botID)”; "
                                     + "opening a plain conversation")
                return await mintPlainConversation(for: botID)
            }
            lastSendError = "could not start a conversation: \(error.localizedDescription)"
            ClientLog.note("session.create for \(botID) failed: \(error.localizedDescription)",
                           level: .error, category: "session")
            return nil
        }
    }

    /// The pre-canonical create: no title, no hidden flag. Only reached on a host that refuses both.
    private func mintPlainConversation(for botID: String) async -> SessionID? {
        guard isEnginePath(.sessionCreate, bot: botID) else { return nil }
        do {
            let created = try await client.createSession(model: nil, provider: nil, profile: botID,
                                                         idempotencyKey: "bot-chat:\(botID)")
            return await adoptCreated(created, botID: botID)
        } catch {
            lastSendError = "could not start a conversation: \(error.localizedDescription)"
            ClientLog.note("session.create for \(botID) failed: \(error.localizedDescription)",
                           level: .error, category: "session")
            return nil
        }
    }

    /// Put a just-created conversation on screen and record it everywhere it is worth recording.
    ///
    /// The row does not exist until the first prompt, so this is a draft: marking it before `select`
    /// keeps that resume from answering `4007` and reporting an unreachable host. The publish always
    /// happens — a conversation this device just minted cannot already be the bridge's answer.
    private func adoptCreated(_ created: SessionID, botID: String) async -> SessionID {
        Self.defaults.set(created, forKey: Self.endlessKey(botID))
        draftSessionIDs.insert(created)
        await select(created)
        await publishSharedSession(created, for: botID)
        return created
    }

    /// Retire a Bot Chat the way Desktop does: archive it, so its history is kept and the next open
    /// mints a fresh canonical chat.
    ///
    /// The rename is the second half, and it exists only for a row this app *adopted*: the host
    /// frees the exact title of an **archived and hidden** row on the next create on its own (the
    /// canonical shape), but a visible row keeps its name, and an adopted row is visible. Refusal is
    /// expected — and logged quietly — for the hidden case, where the identity guard declines by
    /// design.
    private func retireCanonicalChat(_ stored: SessionID, botID: String) async {
        guard isEnginePath(.sessionArchive, bot: botID),
              isEnginePath(.sessionTitle, bot: botID) else { return }
        do {
            try await client.archiveSession(stored, profile: botID)
        } catch {
            Self.noteSessionSync("could not archive the Bot Chat for “\(botID)”: "
                                 + "\(error.localizedDescription)")
        }
        let retired = "\(CanonicalBotChat.title) · retired \(Self.retiredStamp())"
        do {
            try await client.titleSession(stored, title: retired, profile: botID)
        } catch {
            let reason = error.localizedDescription
            if !reason.lowercased().contains("canonical") {
                Self.noteSessionSync("could not rename the retired Bot Chat for “\(botID)”: \(reason)")
            }
        }
    }

    private static func retiredStamp() -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd HH:mm"
        return formatter.string(from: Date())
    }

    /// Forget this bot's conversation so the next open starts a new one.
    ///
    /// Only the stored id is cleared here: the session itself stays on the host, because deleting
    /// history is not what "reset" on this screen means (and the host refuses to delete a session
    /// it still holds live). `resetConversation` retires it properly — archives it, so the host stops
    /// calling it the bot's Bot Chat and the next open can mint a successor with that name. The clear
    /// is published to the bridge as well — otherwise the other device would keep reopening the
    /// conversation, and the next open here would adopt it back from the host.
    public func resetEndlessSession(for botID: String) {
        let key = Self.endlessKey(botID)
        let stored = Self.defaults.string(forKey: key)
        Self.defaults.removeObject(forKey: key)
        // Remember what was forgotten: the bridge route cannot clear its row, so without this the
        // next open would read the same id back and reopen the conversation the user just dropped.
        if let stored, !stored.isEmpty {
            Self.defaults.set(stored, forKey: Self.resetKey(botID))
        }
        // Fire-and-forget, after the local state is settled: this device is reset even if the
        // bridge never hears about it (a failure only means the other device has to reset too).
        Task { await publishSharedSession(nil, for: botID) }
        // A reset conversation must not come back from the disk cache either — that is exactly the
        // resurrection the in-memory cache already guards against.
        if let stored, !stored.isEmpty {
            Task { await diskCache.discard(stored) }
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
        reasoningText = ""
        liveTools = []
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
        guard let bot = selectedBotID else { return }
        // `session.create` has two answers now. On a host that serves this bot it is the daemon's
        // own route — archive this conversation, start an empty one, keep every row — and the app
        // takes it. On an engine-held bot it is still `session.archive` + `session.title` +
        // `session.create`, three engine verbs, which is what the rest of this method does.
        switch path(for: .sessionCreate, bot: bot) {
        case .unavailable(let why):
            announceNote(why)
            return
        case .host:
            await startHostConversation(bot, announced: "Reset — the conversation starts empty")
            return
        case .engine:
            break
        }
        let retired = Self.defaults.string(forKey: Self.endlessKey(bot))
        resetEndlessSession(for: bot)
        // Retire on the host *before* opening again: an archived Bot Chat stops being the canonical
        // row, so the open below mints the fresh conversation the user asked for instead of being
        // resolved straight back into the one they just reset. Best-effort — a failure only means the
        // open takes the "this bot already has a Bot Chat" path.
        if let retired, !retired.isEmpty {
            await retireCanonicalChat(retired, botID: bot)
        }
        // [B2 navigation] Reset chat is a user verb on the bot already on screen: `select: true` is
        // what re-opens it after the id was dropped, and there is no other bot for it to move to.
        var fresh = await endlessSession(for: bot, select: true)
        // A retire is best effort — the host may still point at the chat we just dropped, in which case the
        // open above walks straight back into it. That is what Mo saw: reset gives a working new conversation,
        // then returning from the bot list lands in the old Bot Chat and the new one is only reachable through
        // All Sessions. So refuse the retired id and mint instead.
        if let retired, !retired.isEmpty, fresh == retired {
            ClientLog.note("reset: the host still pointed at the retired chat for \(bot); minting a fresh one",
                           level: .info, category: "session")
            fresh = await mintCanonicalChat(for: bot)
        }
        // Persist whichever conversation we landed on: the reset cleared this key, and without writing it back
        // the next appearance resolves the bot from the host again rather than to the chat the owner is in.
        if let fresh {
            Self.defaults.set(fresh, forKey: Self.endlessKey(bot))
        }
        await loadBotPreviews(force: true)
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
    public func usesHostInstructions(_ bot: BotID? = nil) -> Bool {
        if case .host = path(for: .skillsManage, bot: bot ?? selectedBotID) { return true }
        return false
    }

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
        do {
            let answer = try await events.resetConversation(bot: bot)
            noteConversation(answer.conversation, for: bot)
            // The device's copy goes first: a row left in `transcript` would be kept by the next
            // read as "not on the host's page yet", which is how a reset would appear to do
            // nothing at all.
            resetEndlessSession(for: bot)
            _ = await openHarnessConversation(bot)
            // The sidebar preview and the unread badge follow the same rule the host applies: the
            // conversation it had is not the one it is having, so the bot has no last line.
            await loadBotPreviews(force: true)
            await loadArchivedConversations()
            if let kept = answer.archived, kept.messages > 0 {
                announceNote("\(announced) · \(kept.messages) messages archived")
            } else {
                announceNote(announced)
            }
            ClientLog.note("conversation reset for \(bot) → \(answer.conversation.sessionID)",
                           level: .info, category: "conversation")
        } catch {
            let why = Self.retireReason(error)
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
    public func renameConversation(_ title: String?) async {
        guard let bot = selectedBotID, let events = botEvents else { return }
        do {
            let record = try await events.setConversationTitle(bot: bot, title: title)
            noteConversation(record, for: bot)
            await loadBotPreviews(force: true)
            if let name = record.displayTitle {
                announceNote("Renamed to “\(name)”")
            } else {
                announceNote("Name cleared")
            }
        } catch {
            let why = Self.retireReason(error)
            lastSendError = why
            announceNote(why)
        }
    }

    /// Hide or show the conversation in the roster (`PATCH …/conversation` with `hidden`).
    public func setConversationHidden(_ hidden: Bool) async {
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
        guard let events = botEvents, case .host = path(for: .sessionSteer, bot: bot) else {
            return nil
        }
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
        guard let bot = selectedBotID, let events = botEvents else {
            draft = text
            announceNote(HostRouteRefusal(.sessionSteer).message)
            return
        }
        do {
            let ack = try await events.steer(bot: bot, turnID: turnID, text: text)
            // The host wrote the row before it answered, so the read is what puts it in the
            // transcript — at the point it was sent, above the rest of the answer.
            let read = await refreshHarnessTranscript(bot)
            if !read {
                // The conversation could not be re-read (a dropped stream, a host that stopped
                // answering): echo the words locally rather than pretend the correction vanished.
                transcript.append(TranscriptEntry(id: "steer-\(ack.turnID)-\(UUID().uuidString)",
                                                  role: .user, text: ack.text, at: ack.at ?? Date()))
            }
            if ack.queued {
                let place = ack.position.map { " (number \($0) in its queue)" } ?? ""
                announceNote("Queued\(place) — it runs the moment this turn ends")
            } else {
                announceNote("Correction sent into the turn that is running")
            }
            lastSendError = nil
        } catch {
            if Self.isSteerUnsupported(error) {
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
            announceNote(why)
            draft = text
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
        guard let bot = selectedBotID, let events = botEvents else {
            draft = offer.text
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
        draft = offer.text
    }

    // MARK: A bot's instructions, served by the host

    /// `GET /v1/bots/{bot}/instructions` — the persona and the documents behind it.
    ///
    /// Only for a bot this host serves; an engine-held bot's instructions are its profile, and
    /// `skills.manage` is that bot's route. The guard is the table's answer, so a caller cannot
    /// reach the wrong store by forgetting which kind of bot it is holding.
    public func instructions(for bot: BotID) async throws -> HostInstructions {
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
        guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
        return try await events.createMCPServer(bot: bot, draft: draft)
    }

    /// `DELETE /v1/bots/{bot}/mcp-servers/{name}` — remove one server from this bot's record.
    ///
    /// Not the switch: `setMCPServer` is "off", this is "gone". A name the host does not hold is a
    /// `404` with the route's sentence rather than a silent success, because a delete that removed
    /// nothing must not be reported as one.
    public func deleteMCPServer(_ name: String, for bot: BotID) async throws {
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
        guard case .host = path(for: .skillsManage, bot: bot) else {
            throw HostRouteRefusal(.skillsManage)
        }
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
                await loadModelLabel()
            }
            if selectedSessionID != row.id { await select(row.id) }
        }
        // The host's own total for the archived conversation, if the resume answered: the row's
        // number follows the transcript rather than the day it was archived. Its id and its place
        // in the list do not move.
        if selectedSessionID == row.id, historyTotal > 0, historyTotal != row.count {
            let rows = BotChatArchive.refreshing(previousConversations(for: botID), id: row.id,
                                                 count: historyTotal, lastActive: nil)
            Self.defaults.set(BotChatArchive.encode(rows), forKey: Self.previousKey(botID))
        }
    }

    /// The number the roll decides on: the host's own count for this bot's Bot Chat.
    ///
    /// `live_message_count` — the host's display count, the same row grouping a transcript read
    /// paints — so it cannot lag the rows an open would show, and it is not this app's own array
    /// (which is a *page* now that resumes are windowed). See
    /// `GatewayClientProtocol.botChatRow(profile:)` for the measured difference between it and the
    /// denormalised `message_count` (6,136 vs 675 on `cody`'s chat).
    ///
    /// Deliberately one call: the exact-title read is one row, and it is asked once per open — never
    /// per turn, and never while the owner is typing.
    func hostBotChatRow(for botID: String) async -> BotChatRow? {
        guard isEnginePath(.sessionsList, bot: botID) else { return nil }
        do {
            return try await client.botChatRow(profile: botID)
        } catch {
            ClientLog.note("could not measure \(botID)'s Bot Chat: \(error.localizedDescription); "
                           + "leaving the conversation as it is",
                           level: .info, category: "session")
            return nil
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

    /// Roll this bot's Bot Chat over if it is at the ceiling **and** nothing is in flight.
    ///
    /// Returns the id of the fresh conversation when a roll completed — the caller opens it instead
    /// of the archived one — and `nil` in every other case, including every failure. A `nil` here is
    /// the promise that nothing moved: the bot stays on the conversation it had.
    ///
    /// The order is the crash-safety argument, and it is not the obvious one:
    ///
    /// 1. **Archive the old row.** It cannot be avoided: the host keeps the title `Bot Chat` unique
    ///    (`dune_state_titles._resolve_title_conflict`) and frees it only for a conflict that is
    ///    *archived and hidden* — which the canonical chat is. Until this lands, the successor
    ///    cannot take the name. Reversible (`unarchiveSession`), and archived means the row stops
    ///    resolving as the bot's chat at once, so no tap can land on it in between.
    /// 2. **Mint the successor with the canonical name — the commit point.** The host stores a new
    ///    session as a *draft*: `title` and `hidden` wait in the record and no row is written until
    ///    the first prompt (`_ensure_session_db_row`). So this call does not rename anything yet,
    ///    but it is the moment the outcome stops being reversible in this device's favour: its
    ///    returned id is what every pointer below adopts, and on that first prompt the host hands
    ///    the name to it and clears the archived row's title in the same write. A different
    ///    idempotency key than the ordinary create is required — the gateway's 300 s dedupe would
    ///    otherwise hand back the live session that was just archived.
    /// 3. **Confirm the old chat is no longer the bot's chat.** One read. `nil` is the expected
    ///    answer (no canonical row exists while the successor is a draft); the archived id is the
    ///    one answer that means the archive did not take, and then the roll is undone.
    /// 4. **Only now** is the old id recorded in Previous conversations, the local key rewritten and
    ///    the bridge's own pointer published. Between steps 2 and 4 the app's own key carries the
    ///    bot's identity — `canonicalChatIdentity` answers nothing, and `CanonicalBotChat.plan`
    ///    adopts this id — which is why a crash here is repaired by the journal rather than left to
    ///    chance.
    @discardableResult
    func rollBotChatIfNeeded(for botID: String) async -> SessionID? {
        guard connection.isLive else { return nil }
        // A roll this device began and a crash interrupted is finished first — even if the owner
        // has since chosen Never, because the entry is what keeps the archived chat reachable.
        let hasJournal = Self.defaults.data(forKey: Self.journalKey(botID)) != nil
        guard botChatLimit != nil || hasJournal else { return nil }
        guard let row = await hostBotChatRow(for: botID) else { return nil }
        // The host has answered with the chat that IS the bot's now, so a journaled id that is not
        // it belongs in Previous conversations. Done before the ceiling is read, so the list is
        // right on the open that follows the crash.
        settleRollJournal(for: botID, canonical: row.id)
        guard let limit = botChatLimit else { return nil }
        let alreadyArchived = previousConversations(for: botID).contains { $0.id == row.id }
        let inFlight = turnInFlight(for: botID)
        guard BotChatArchive.shouldRoll(count: row.count, limit: limit, inFlight: inFlight,
                                        currentID: row.id, alreadyArchived: alreadyArchived) else {
            if inFlight, row.count >= limit {
                ClientLog.note("\(botID)'s Bot Chat is at \(row.count) messages, over the \(limit) "
                               + "ceiling, but a turn is in flight: the roll waits",
                               level: .info, category: "session")
            }
            return nil
        }
        return await rollBotChat(row, count: row.count, botID: botID)
    }

    /// The roll itself, once ``rollBotChatIfNeeded(for:)`` has decided it may happen.
    private func rollBotChat(_ row: BotChatRow, count: Int, botID: String) async -> SessionID? {
        // A roll is the engine's canonical-chat protocol: archive, hide, mint. A bot the daemon
        // serves has one conversation and its reset is `POST …/conversation/reset`.
        guard isEnginePath(.sessionArchive, bot: botID),
              isEnginePath(.sessionHidden, bot: botID),
              isEnginePath(.sessionCreate, bot: botID) else { return nil }
        let archived = row.id
        // 0. The journal, before anything moves: if this process dies between the host's commit
        //    and the list write below, the next open finishes the job (see `settleRollJournal`).
        let stamp = botPreviewTimes[botID] ?? transcript.last?.at ?? Date()
        beginRollJournal(BotChatArchive.Previous(id: archived, count: count,
                                                 lastActive: stamp, archivedAt: Date()),
                         for: botID)
        // 1. The old row leaves the identity behind. Failing here changes nothing at all.
        do {
            try await client.archiveSession(archived, profile: botID)
        } catch {
            clearRollJournal(for: botID)
            ClientLog.note("could not archive \(botID)'s Bot Chat (\(archived), \(count) messages); "
                           + "the conversation is unchanged: \(error.localizedDescription)",
                           level: .error, category: "session")
            Self.noteSessionSync("could not archive “\(botID)”'s Bot Chat: \(error.localizedDescription)")
            return nil
        }
        // 1b. And it must be *hidden* too, or the host will not let the successor take the name:
        // `_resolve_title_conflict` frees a conflicting title only for an archived **and hidden**
        // canonical row. A Bot Chat is born hidden, so this is a no-op in the ordinary case; a chat
        // this app *adopted* from a pre-canonical session can be visible, and then this is what
        // makes the transfer possible. Best effort — a host without the route is answered by the
        // confirmation below.
        do {
            try await client.setSessionHidden(true, session: archived, profile: botID)
        } catch {
            ClientLog.note("could not hide \(archived) for \(botID) "
                           + "(\(error.localizedDescription)); the successor may have to adopt the "
                           + "name on its first turn",
                           level: .warning, category: "session")
        }
        // 2. The successor, with the canonical name — the commit point.
        let created: SessionID
        do {
            created = try await client.createCanonicalSession(
                profile: botID,
                idempotencyKey: "bot-chat:\(botID):\(archived)")
        } catch {
            ClientLog.note("the successor Bot Chat for \(botID) was refused "
                           + "(\(error.localizedDescription)); putting \(archived) back",
                           level: .error, category: "session")
            // The undo is what decides whether the journal survives: if the row could not be put
            // back, it is archived and nameless, and the next open must list it rather than let it
            // disappear behind an id nothing shows.
            if await unarchive(archived, botID: botID) { clearRollJournal(for: botID) }
            return nil
        }
        // 3. The host's own answer, not this device's hope: the archived chat must no longer be
        //    this bot's chat. `nil` is the expected answer — the host writes no row for a fresh
        //    session until its first prompt, so between the archive and that prompt the bot has no
        //    canonical row at all. A *different* id is also fine (the host materialised the
        //    successor). The one answer that means the roll did not take is the archived id.
        let confirmed = await hostBotChatRow(for: botID)
        if confirmed?.id == archived {
            ClientLog.note("the roll for \(botID) did not take: the host still calls \(archived) "
                           + "its Bot Chat after archiving it; undoing it",
                           level: .error, category: "session")
            Self.noteSessionSync("the host did not accept the roll for “\(botID)”; "
                                 + "the old conversation is unchanged")
            if await unarchive(archived, botID: botID) { clearRollJournal(for: botID) }
            return nil
        }
        // 4. The archive is a fact from here on, so the list records it before anything else.
        recordPrevious(BotChatArchive.Previous(id: archived, count: count,
                                               lastActive: stamp, archivedAt: Date()),
                       for: botID)
        clearRollJournal(for: botID)
        // The archived chat's rows must not repaint under the fresh conversation: the snapshot is
        // keyed by bot, and it still holds the 6,000-row transcript.
        conversationCache.removeValue(forKey: botID)
        conversationCacheOrder.removeAll { $0 == botID }
        conversationCacheHostStamp.removeValue(forKey: botID)
        conversationCacheReadFromHost.removeValue(forKey: botID)
        forgetContextUsage(for: botID)
        // A third Bot Chat appeared while this was in flight (another device rolled, or a manual
        // mint). The archived conversation is listed either way; what must not happen is this
        // device pointing the bot at a chat the host does not call its own.
        if let confirmed, confirmed.id != created {
            canonicalChatIDCache.removeValue(forKey: botID)
            canonicalChatIDStamp.removeValue(forKey: botID)
            ClientLog.note("the roll for \(botID) left \(archived) archived, but the host's Bot Chat "
                           + "is now \(confirmed.id), not \(created); leaving it alone",
                           level: .warning, category: "session")
            return nil
        }
        canonicalChatIDCache[botID] = created
        canonicalChatIDStamp[botID] = Date()
        ClientLog.note("rolled \(botID)'s Bot Chat at \(count) messages: \(archived) moved to "
                       + "Previous conversations, \(created) is the bot's chat now",
                       level: .info, category: "session")
        // The pane moves to the fresh conversation, and the two pointers this device owns are
        // written with it: the local key and the bridge's row (`duned` delivers bot-to-bot
        // messages to `bot_sessions.stored_session_id`, so a stale row there would keep aiming
        // them at the archived conversation). `adoptCreated` does all three — store the key, mark
        // the draft, select it, publish — exactly as a brand-new Bot Chat is opened. Until the
        // host writes the successor's row (its first prompt), that key *is* the bot's identity:
        // `canonicalChatIdentity` answers nothing, and `CanonicalBotChat.plan` adopts this id.
        return await adoptCreated(created, botID: botID)
    }

    /// Put an archived row back, best effort. The roll's undo, and the reason a half-finished roll
    /// leaves the owner where he was.
    ///
    /// - Returns: whether the row is live again. The journal is cleared only on `true`: a row that
    ///   could not be put back is archived and nameless, and the next open must list it rather than
    ///   leave it unreachable.
    @discardableResult
    private func unarchive(_ stored: SessionID, botID: String) async -> Bool {
        guard isEnginePath(.sessionArchive, bot: botID) else { return false }
        do {
            try await client.unarchiveSession(stored, profile: botID)
            ClientLog.note("un-archived \(stored) for \(botID): the roll was undone",
                           level: .info, category: "session")
            return true
        } catch {
            ClientLog.note("could not un-archive \(stored) for \(botID): \(error.localizedDescription)",
                           level: .error, category: "session")
            return false
        }
    }

    /// The bot's Bot Chat was rolled by a turn that just settled.
    ///
    /// Runs off the turn's own completion, never inside it: the rows this turn wrote are already in
    /// the transcript (and on the host), and nothing is streaming. Gated on the local evidence
    /// first — `max(historyTotal, transcript.count)` is a **lower bound** on the conversation's size
    /// (a windowed resume holds only a page, so the host's total is the honest figure), and it is
    /// used for nothing but deciding whether asking the host is worth a round trip. The decision
    /// itself is always the host's number, in ``rollBotChatIfNeeded(for:)``.
    func rollBotChatAfterTurn(for botID: String) async {
        guard let limit = botChatLimit else { return }
        guard botID == selectedBotID else { return }
        let evidence = max(historyTotal, transcript.count)
        guard evidence >= limit else { return }
        if await rollBotChatIfNeeded(for: botID) != nil {
            // The next open must not re-read the ceiling from a cache of the archived chat.
            await loadBotPreviews(force: true)
        }
    }

    /// What the bridge says this bot's conversation is, normalised for `EndlessSessionPolicy`.
    ///
    /// Never throws: a read the client cannot make is `.unavailable`, which sends the open down the
    /// local-cache path. An unusable value (empty, whitespace, a path separator) is treated as
    /// `.absent` so it is repaired by a publish rather than passed to `session.resume`.
    private func sharedSessionPointer(for botID: String) async -> EndlessSessionPointerState {
        do {
            guard let raw = try await client.sharedSessionID(forBot: botID) else { return .absent }
            guard let stored = EndlessSessionPolicy.storedID(raw) else {
                Self.noteSessionSync("bridge returned an unusable stored session id for “\(botID)”; using the local cache")
                return .absent
            }
            // A conversation this device reset must not come straight back from the bridge. The id
            // is only ignored while it is exactly the one forgotten: a newer session created on the
            // other device is adopted normally.
            if Self.defaults.string(forKey: Self.resetKey(botID)) == stored {
                Self.noteSessionSync("ignoring the bridge's conversation for “\(botID)”: this device reset it")
                return .absent
            }
            return .value(stored)
        } catch {
            Self.noteSessionSync("could not read the shared conversation for “\(botID)”: \(error.localizedDescription); using the local cache")
            return .unavailable
        }
    }

    /// Best-effort write of the shared pointer. Failures are logged and swallowed: the local key is
    /// already correct, so this device stays consistent, and blocking here would trade a working
    /// conversation for a sync error.
    private func publishSharedSession(_ id: SessionID?, for botID: String) async {
        do {
            try await client.publishSharedSessionID(id, forBot: botID)
            // A published id is the new shared answer, so the reset tombstone has done its job.
            if let id, !id.isEmpty {
                Self.defaults.removeObject(forKey: Self.resetKey(botID))
            }
        } catch {
            Self.noteSessionSync("could not publish the shared conversation for “\(botID)”: \(error.localizedDescription)")
        }
    }

    /// Diagnostics for the shared-pointer leg only — deliberately not `lastSendError`, because a
    /// bridge that cannot be reached must not put an error in front of a conversation that opened
    /// fine.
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
        guard !isCompressing else { return }
        // A host serves compaction itself now (`POST …/conversation/compress`): the driver
        // summarises the unfolded transcript, the summary becomes the conversation's base context
        // and every original row stays. The engine's `session.compress` remains only for a bot the
        // engine holds, so the branch is the table's answer, not a guess about the host.
        if let bot = selectedBotID, case .host = path(for: .sessionCompress, bot: bot) {
            await compressHostConversation(bot)
            return
        }
        if case .unavailable(let why) = path(for: .sessionCompress) {
            announceNote(why)
            return
        }
        // Set the guard before the first await. The old order left a window where a second tap —
        // a double-click, or a retry while the first was still opening the session — saw
        // `isCompressing == false` again and started a second compaction on the same conversation.
        isCompressing = true
        // A bot whose conversation has not been opened in this process has no session id yet.
        // Compacting is a verb on that conversation, so it opens it rather than staying greyed out.
        if selectedSessionID == nil, let bot = selectedBotID {
            // [B2 navigation] Compress acts on the conversation *on screen*, so opening it is the
            // same navigation the pane does; `select: true` keeps the bot that is already selected.
            _ = await endlessSession(for: bot, select: true)
        }
        guard let sid = selectedSessionID else { return finishCompaction() }
        compactionWait = CompactionWait(session: sid, entriesBefore: transcript.count,
                                        totalBefore: historyTotal, startedAt: Date())
        do {
            do {
                try await client.compress(session: sid)
            } catch let error as GatewayError where Self.isUnknownSession(error) {
                // The button was dead for a reason worth writing down: `session.compress` addresses a
                // session by the **runtime** id, and this process only learns that id from a resume.
                // A session restored from the last launch has no mapping, so the host answered 4001
                // "session not found" for a conversation sitting right there on screen. Opening it
                // first records the mapping; the retry is the same call the user asked for.
                ClientLog.note("session.compress: opening the session first (\(error.localizedDescription))",
                               level: .info, category: "compaction")
                await refreshTranscript(sid)
                guard selectedSessionID == sid else { return finishCompaction() }
                try await client.compress(session: sid)
            }
            // Refresh first, then report: the notice is set last so nothing inside the refresh can
            // overwrite it, and the context gauge is cleared because it showed the *pre*-compaction
            // size — including the stored copy, so a relaunch cannot resurrect it. The next turn's
            // `usage` is the first honest number after a compaction.
            await refreshTranscript(sid)
            clearContextUsage()
            forgetContextUsage(for: selectedBotID)
            compactionNotice = "conversation compacted"
            finishCompaction()
        } catch {
            if Self.isLostAnswer(error) {
                // The socket went away; the host did not. Keep saying so, and let the next reconnect
                // settle it: a transcript that differs means it landed, and patience bounds the wait.
                compactionAnswerLost = true
                compactionNotice = "compacting… the host keeps working while the app is away"
                ClientLog.note("session.compress: no answer in this socket (\(error.localizedDescription))"
                               + " — the host may still be working",
                               level: .warning, category: "compaction")
                // Nothing may promise "still working" forever: if no reconnect ever settles it, the
                // app says it no longer knows rather than spinning for an afternoon.
                compactionWatchdog?.cancel()
                compactionWatchdog = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(Self.compactionPatience))
                    guard !Task.isCancelled, let self, self.compactionWait != nil else { return }
                    self.compactionNotice =
                        "compacting did not report back — open the chat again to see where it stands"
                    self.finishCompaction()
                }
                return
            }
            // Say it in the place the header already draws. A silent failure is why this looked like
            // a dead button: the error only ever reached `lastSendError`, which nothing renders.
            let reason = Self.compactionReason(error)
            lastSendError = "could not compact: \(reason)"
            compactionNotice = "could not compact — \(reason)"
            ClientLog.note("session.compress failed: \(reason)", level: .error, category: "compaction")
            finishCompaction()
        }
    }

    /// Clear the compaction state — both the spinner and the wait for a lost answer.
    private func finishCompaction() {
        compactionWatchdog?.cancel()
        compactionWatchdog = nil
        compactionWait = nil
        compactionAnswerLost = false
        isCompressing = false
    }

    /// Was this a request that simply never got its answer, rather than a refusal?
    ///
    /// A compaction is minutes of host work; iOS tears the socket down when the app is backgrounded,
    /// so `transportClosed("… Software caused connection abort")`, `notConnected`, a URLError and a
    /// POSIX 53/54/60 are all "the answer had nowhere to land". None of them mean the host said no.
    private static func isLostAnswer(_ error: Error) -> Bool {
        if let gateway = error as? GatewayError {
            switch gateway {
            case .notConnected, .transportClosed:
                return true
            case .timeout(let method, _):
                return method == "session.compress"
            default:
                return false
            }
        }
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain {
            return [-1001, -1003, -1004, -1005, -1009].contains(ns.code)
        }
        if ns.domain == NSPOSIXErrorDomain {
            return [53, 54, 57, 60].contains(ns.code)  // ECONNABORTED, ECONNRESET, ENOTCONN, ETIMEDOUT
        }
        return false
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
    private var contextUsageKey: String { "dunebot.contextUsage.\(hostName)" }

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

    private static func isForgottenSession(_ error: GatewayError) -> Bool {
        guard let rpc = error.rpcError else { return false }
        return rpc.code == 4001 || rpc.code == 4007
    }

    /// The same two codes, from an untyped catch: a session id the host has never seen.
    ///
    /// The prefetch leans on this to tell "this bot's conversation was re-minted, so the id this
    /// device remembered is stale" from "this bot's transcript cannot be read". Only the first is
    /// worth re-resolving; only the second is worth a line in the log.
    private static func isStaleSessionError(_ error: Error) -> Bool {
        guard let gateway = error as? GatewayError else { return false }
        return isForgottenSession(gateway)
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
        modelLabelEpoch &+= 1
        let epoch = modelLabelEpoch
        // The bot this read is for, captured before the first `await`: `selectedBotID` can move
        // while a catalogue call is in flight.
        let botID = selectedBotID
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
        if let boundModel {
            // Printed exactly as the binding stores it: a name that already carries its own
            // provider (`opencode-go/deepseek-v4.1-flash`) is left whole by `SessionLine.model`.
            answer = (boundModel, nil)
        } else if botID == nil || isEnginePath(.botEdit) {
            // The engine's answer names the running model at the top level (`model` + `provider`),
            // scoped to the bot so an unscoped catalogue cannot answer for the gateway's default
            // profile instead. Silent on failure: no chip is honest, a wrong name is the bug this
            // replaced.
            do {
                let current = try await client.modelCatalog(profile: botID).current
                // The provider travels with the model: the composer's chrome prints
                // `provider/model`, and a label on its own cannot say which provider answers.
                answer = (current?.label, current?.provider)
            } catch {
                answer = (nil, nil)
            }
        } else {
            // 1. The binding was asked above, before the route table: `boundModel` is that answer.
            // 2. The roster's mirror of the same pin, kept current by `configureModel`.
            let pinned = (selectedBot?.model ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !pinned.isEmpty {
                answer = (selectedBot?.model, nil)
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
        // Remember it for the bot it is about even when it is too late to show: a stale answer is
        // still a true answer about *that* bot, and it is exactly what the pill will need the next
        // time the owner switches back.
        if let botID {
            cachedModelNames[botID] = answer
        }
        // A newer read owns the pill now, or the owner has moved on to another bot: either way this
        // answer is about a selection that is no longer on screen.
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
        guard epoch == modelLabelEpoch, botID == selectedBotID else { return }
        modelLabel = answer.label
        modelProvider = answer.provider
        modelLabelNote = bindingNote
    }

    // MARK: Unread

    /// Consecutive tokens become one frame: at most one publish per 40 ms, which is a little over two
    /// frames at 60 Hz and well under the rate a model writes.
    private func appendStreamed(_ text: String) {
        streamedText += text
        guard streamFlush == nil else { return }
        streamFlush = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 40_000_000)
            guard let self else { return }
            self.streamFlush = nil
            if self.streamingText != self.streamedText { self.streamingText = self.streamedText }
        }
    }

    /// Set both copies at once — every place that starts, resumes or ends a live turn — so the drawn
    /// value can never trail the true one through a state change.
    private func setStreamed(_ value: String) {
        streamFlush?.cancel()
        streamFlush = nil
        streamedText = value
        if streamingText != value { streamingText = value }
    }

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

    /// Call when a conversation appears or disappears: whatever arrived while it was open counts as
    /// read, and a reply that lands while the list is showing marks its bot unread.
    public func setVisibleBot(_ botID: String?) {
        visibleBotID = botID
        if let botID {
            unreadBots.remove(botID)
            unreadCounts[botID] = nil
            // Marked at the newest message the *host* has reported, not at this device's clock. The
            // comparison that lights a row is against host timestamps, so a phone whose clock runs
            // even a minute fast would write a mark in the host's future and then never light that
            // bot again — the silence this is here to prevent.
            markRead(botID, at: hostActivityStamp(botID) ?? Date())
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
        // The same clock rule as `setVisibleBot`: the host's newest message is the mark, so a fast
        // device clock cannot place every future reply behind it.
        for id in ids { markRead(id, at: hostActivityStamp(id) ?? date) }

        unreadBots.removeAll()
        unreadCounts.removeAll()

        // A room is read up to its own latest seq, not to a number this side invents: a mark past
        // the host's counter would hide the room's next message for good.
        for room in rooms where roomUnreadCounts[room.id] != nil {
            markRoomRead(room.id, seq: room.latestSeq ?? 0)
        }
        roomUnreadCounts.removeAll()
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
        let newest = botPreviewTimes[botID] ?? Date()
        lastRead[botID] = newest.addingTimeInterval(-1)
        Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
        unreadBots.insert(botID)
        if (unreadCounts[botID] ?? 0) == 0 { unreadCounts[botID] = 1 }
    }

    /// Whether there is anything to mark: the menu item greys out rather than promising a no-op.
    public var hasAnyUnread: Bool { !unreadCounts.isEmpty || !roomUnreadCounts.isEmpty }

    public func markRead(_ botID: String, at date: Date = Date()) {
        guard !botID.isEmpty else { return }
        if let existing = lastRead[botID], existing >= date { return }
        lastRead[botID] = date
        Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
    }

    private var lastReadKey: String { "dunebot.lastRead.\(hostName)" }

    private func loadLastRead() {
        guard let raw = Self.defaults.dictionary(forKey: lastReadKey) as? [String: Double] else { return }
        lastRead = raw.mapValues(Date.init(timeIntervalSince1970:))
    }

    /// Raise the dot from the host's own clock: a message newer than the last time this bot was
    /// looked at, on a bot that is not the one on screen.
    fileprivate func noteRemoteActivity(for botID: String, at date: Date) {
        guard botID != visibleBotID else { markRead(botID, at: date); return }
        let seen = lastRead[botID]
        if let seen {
            if date > seen {
                unreadBots.insert(botID)
                // A floor under the number, at the same instant the banner goes up. The count
                // normally travels in the same answer as the timestamp, but it is a *snapshot*
                // that a slower answer can regress and a failed one can empty, so the badge used
                // to lag the banner by a sweep ("showed up a little late", 2026-11-14). One is not
                // a guess: the host has just been seen to write after our mark. The next read
                // replaces it with the exact number.
                if (unreadCounts[botID] ?? 0) == 0 { unreadCounts[botID] = 1 }
                raiseReplyNotification(for: botID, at: date)
            }
        } else {
            // First sight of a bot on this device: its history is not "unread", so seed the mark
            // with the newest message instead of lighting every row on first launch.
            lastRead[botID] = date
            Self.defaults.set(lastRead.mapValues(\.timeIntervalSince1970), forKey: lastReadKey)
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
    }

    /// Hand a newly arrived reply to whatever posts banners on this platform.
    ///
    /// Called from `noteRemoteActivity`, which is the one place the model learns "the host wrote
    /// something newer than this device has seen" for a bot that is not on screen — so the
    /// banner question is answered from the same evidence the unread badge uses.
    private func raiseReplyNotification(for botID: String, at date: Date) {
        guard ReplyNotificationPolicy.shouldDeliver(botID: botID,
                                                    visibleBotID: visibleBotID,
                                                    enabled: replyNotificationsEnabled,
                                                    muted: mutedNotificationBots) else { return }
        let displayName = bots.first { $0.id == botID }?.displayName
        let note = ReplyNotification(
            botID: botID,
            botName: ReplyNotificationPolicy.title(botName: displayName, botID: botID),
            body: ReplyNotificationPolicy.body(botPreviews[botID]),
            badge: badgeCount,
            at: date)
        guard !notifiedIdentities.contains(note.identity) else { return }
        notifiedIdentities.append(note.identity)
        if notifiedIdentities.count > 200 { notifiedIdentities.removeFirst(notifiedIdentities.count - 200) }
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

    private var hiddenKey: String { "dunebot.hiddenBots.\(hostName)" }

    private func loadHiddenBots() {
        hiddenBots = Set(Self.defaults.stringArray(forKey: hiddenKey) ?? [])
    }

    public func recordActivity(for botID: String, at date: Date = Date()) {
        guard !botID.isEmpty else { return }
        if let existing = botActivity[botID], existing >= date { return }
        botActivity[botID] = date
        persistBotActivity()
    }

    private var botActivityKey: String { "dunebot.botActivity.\(hostName)" }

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

    /// Who answered the last read: `duned`'s own file, or the engine's socket.
    ///
    /// It decides **one** thing, and only in one place (`drawnCategoryState`): a host-owned grouping
    /// keeps each bot's group on the bot (`GET /v1/bots` → `category`), while an engine host keeps
    /// it in the document's `assignments`. Picking the wrong field would show every bot as
    /// Uncategorized on the host that just started owning them.
    @Published public private(set) var botCategorySource: BotCategoryRoutes.Source = .engine

    /// The precedence, built from the injected clients: host first, engine only when the host says
    /// the engine owns them. See `BotCategoryRoutes` — this is the only construction of it.
    private var categoryRoutes: BotCategoryRoutes {
        BotCategoryRoutes(host: hostCategories)
    }

    public var botCategories: [BotCategory] { botCategoryState.categories }

    /// The state the list draws: on a host-owned grouping, a bot's group comes from the bot.
    private var drawnCategoryState: BotCategoryState {
        guard botCategorySource == .host else { return botCategoryState }
        var assignments: [String: String] = [:]
        for bot in bots {
            if let category = bot.category, !category.isEmpty { assignments[bot.id] = category }
        }
        return BotCategoryState(categories: botCategoryState.categories,
                                assignments: assignments,
                                order: botCategoryState.order)
    }

    public func categoryID(for botID: String) -> String? { drawnCategoryState.categoryID(for: botID) }

    private var botCategoriesKey: String { "dunebot.botCategories.\(hostName)" }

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
    }

    /// Read the host's groups.
    ///
    /// A failure is logged and leaves the last answer standing: an empty document would read as
    /// "every category was deleted". Called on connect and reconnect (`start()`), on a pull to
    /// refresh, and after every write — that last one is what makes a change made on the phone
    /// appear here without the person going looking for a refresh.
    public func loadBotCategories() async {
        // With no host client injected and no engine, there is nothing to ask: one quiet skip, and
        // the cached groups stay. (A host client, by contrast, is always asked — that is the fix:
        // a host with no engine used to return here before reading the host's own file.)
        if hostCategories == nil, enginePresence == .absent { return }
        // A read that started before a newer write must not publish over it: two category taps in
        // a row would otherwise land in the order their answers happened to arrive.
        categoryToken += 1
        let token = categoryToken
        do {
            // The host first, the engine only when the host says the engine owns them — the rule
            // is `BotCategoryRoutes.answer`. A host with no engine answers from its own file, which
            // is what makes the phone show the groups the Mac wrote.
            let answer = try await categoryRoutes.answer(
                host: { try await $0.categories() },
                engine: { [client] in try await client.botCategories() })
            guard token == categoryToken else { return }
            botCategorySource = answer.source
            if let state = answer.state { applyBotCategories(state) }
        } catch {
            if Self.meansNoEngine(error.localizedDescription) {
                await noteEngineUnavailable(error.localizedDescription)
                return
            }
            ClientLog.note("categories read failed: \(error.localizedDescription)",
                           level: .warning, category: "bots")
        }
    }

    /// Every write returns the whole document, so one call redraws the list — no local merge to
    /// get wrong while the other device writes too. The document is then re-read from the host:
    /// the write's answer is what *this* write did, and the re-read is what the two devices agree
    /// on (the host is the only writer, last write wins).
    /// One write, wherever the categories live.
    ///
    /// `host` is what `duned` does (`categories.json`); `engine` is the old `bots.categories` verb,
    /// used only when the host answers `engine_only`/404. The precedence is not repeated here — it
    /// is `BotCategoryRoutes.answer`, and this function only applies its answer.
    private func writeBotCategories(
        host: @escaping BotCategoryRoutes.HostCall,
        engine: @escaping BotCategoryRoutes.EngineCall
    ) async throws {
        let answer = try await categoryRoutes.answer(host: host, engine: engine)
        categoryToken += 1
        botCategorySource = answer.source
        if let written = answer.state { applyBotCategories(written) }
        // The re-read is what the two devices agree on: the write's answer is what *this* write did.
        await loadBotCategories()
        // A host assignment answers with the bot, not the grouping, so the roster (where a bot's
        // group lives) is re-read too — that is what redraws the list here, from the same field the
        // other device reads.
        if answer.source == .host {
            let roster = await readHarnessRoster()
            if !roster.isEmpty {
                applyHarnessRoster(roster)
                bots = Self.mergeBots(engine: bots, harness: roster)
            }
        }
    }

    public func addBotCategory(name: String) async throws {
        try await writeBotCategories(
            host: { try await $0.create(name: name) },
            engine: { [client] in try await client.createBotCategory(name: name) })
    }

    /// `id` is the category's id — on a host-owned grouping the name *is* the id, which is why the
    /// same call means the same thing on both kind of host.
    public func renameBotCategory(id: String, to name: String) async throws {
        try await writeBotCategories(
            host: { try await $0.rename(from: id, to: name) },
            engine: { [client] in try await client.renameBotCategory(id: id, name: name) })
    }

    public func deleteBotCategory(id: String) async throws {
        try await writeBotCategories(
            host: { try await $0.delete(name: id) },
            engine: { [client] in try await client.deleteBotCategory(id: id) })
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
        try await writeBotCategories(
            host: { try await $0.reorder(names: ids) },
            engine: { [client] in try await client.reorderBotCategories(ids: ids) })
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
        try await client.deleteVaultItem(name: name)
    }

    /// Rename a saved secret and, when `value` is given, replace what is stored under it
    /// (`PATCH /v1/vault/{name}`).
    ///
    /// `value` is the only value this side ever handles on the vault's behalf, and it travels one way:
    /// into the request. Nothing comes back to keep — the host answers with the item's new name — so a
    /// sheet that calls this has nothing left to clear but the field it was typed into.
    public func editVaultItem(name: String, rename: String, value: String?) async throws {
        try await client.editVaultItem(name: name, rename: rename, value: value)
    }

    /// Ask the host for a `store` card so the owner can type one value into the sheet that already
    /// exists. The value never passes through this call — only the name and the labels do.
    public func createVaultEntryCard(name: String, site: String?, note: String?) async throws -> CredentialCard {
        try await client.createCredentialCard(site: site ?? "this host",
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
        guard !harnessBoardLoading else { return }
        harnessBoardLoading = true
        defer { harnessBoardLoading = false }
        guard let botEvents else {
            harnessBoard = []
            harnessBoardError = "Not signed in to a host, so there are no harness versions to read."
            return
        }
        do {
            guard let board = try await botEvents.harnessBoard() else {
                harnessBoard = []
                harnessBoardError = BotEventsError.harnessesUnavailable.message
                return
            }
            harnessBoard = board
            harnessBoardError = nil
        } catch {
            harnessBoard = []
            harnessBoardError = error.localizedDescription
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
    public var reactionsAreHostBacked: Bool { client.bridgeAvailable }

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
        guard client.bridgeAvailable else {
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
        guard client.bridgeAvailable else { return }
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
        try await client.setIntegrationKey(name, key: key)
    }

    /// `DELETE /v1/integrations/{name}` — remove the stored key. An environment key is a different
    /// layer and stays, which the answer's `source` still states.
    @discardableResult
    public func removeIntegrationKey(_ name: String) async throws -> IntegrationKeyState {
        try await client.deleteIntegrationKey(name)
    }

    /// What a key-based service asks for, as Composio declares it.
    public func integrationKeyFields(slug: String) async throws -> [IntegrationKeyField] {
        try await client.integrationKeyFields(slug: slug)
    }

    /// Hand the owner's key to the host, which passes it to Composio. Nothing comes back but an acknowledgement.
    public func connectIntegrationWithKey(slug: String, values: [String: String]) async throws {
        try await client.connectIntegrationWithKey(slug: slug, values: values)
    }

    /// The hosted Composio page for one service, ready to open in a browser.
    public func connectIntegration(slug: String, alias: String? = nil) async throws -> String {
        try await client.connectIntegration(slug: slug, alias: alias)
    }

    /// Name a connected account: "personal", "work" — what the owner will call it later.
    public func renameIntegration(slug: String, accountID: String, alias: String) async throws {
        try await client.renameIntegration(slug: slug, accountID: accountID, alias: alias)
    }

    public func disconnectIntegration(slug: String, accountID: String? = nil) async throws {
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
    /// answers with the bot rather than the grouping, so the roster is re-read (`writeBotCategories`
    /// does that for a host answer). The engine's `bots.categories` verb remains the fallback.
    public func setBotCategory(_ botID: String, to categoryID: String?) async throws {
        try await writeBotCategories(
            host: { client in
                try await client.assign(bot: botID, category: categoryID)
                // The host answers with the bot, not the grouping: the re-read supplies it.
                return nil
            },
            engine: { [client] in
                try await client.setBotCategory(profile: botID, categoryID: categoryID)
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

    private var pinnedBotsKey: String { "dunebot.pinnedBots.\(hostName)" }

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
        // `model.options` is the engine's catalogue; a bot the daemon serves states its model in
        // its binding, and `PATCH /v1/bots/{bot}` is how it is changed (`HostRoute.botEdit`). The
        // same capability has two answers, and `path(for:)` picks: the daemon's own route reads the
        // driver's cache/config (`GET /v1/models?bot=`), the engine's reads `model.options`.
        switch path(for: .botEdit, bot: botID) {
        case .host:
            let catalogue = try await client.hostModelCatalogue(bot: botID)
            // The window is the model's, not the conversation's: the host reads it from the driver's
            // own registry, so it is known before a single turn has run. That is what makes a fresh
            // chat read `0/1M` rather than an empty row — the numerator is the measured zero, the
            // denominator is a fact about the model.
            if botID == selectedBotID { applyCatalogueWindow(catalogue) }
            return catalogue
        case .engine:
            return try await client.modelCatalog(profile: botID)
        case .unavailable:
            throw HostRouteRefusal(.botEdit)
        }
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
        guard case .host = path(for: .botEdit, bot: botID) else { return nil }
        do {
            let usage = try await client.botUsage(bot: botID)
            guard botID == selectedBotID else { return usage }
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
        // A bot the daemon owns has no profile: its model is the `model` key in its binding, and
        // `PATCH /v1/bots/{bot}` is the route that writes it (`HostRoute.botEdit`).
        if case .host = path(for: .botEdit, bot: botID) {
            try await client.editBot(botID, persona: nil, model: model, driver: nil)
            // The roster is the authority the apps read for a host bot's model, so the row is
            // mirrored here: the pill and the list show the new pin immediately, instead of the old
            // one until the next roster read. `provider` is the sheet's own field; the binding keeps
            // the `provider/model` id, which is what the next turn hands the driver.
            if let index = bots.firstIndex(where: { $0.id == botID }) {
                bots[index] = bots[index].withModel(model)
            }
            if botID == selectedBotID {
                modelLabel = model
                modelProvider = provider.isEmpty ? nil : provider
            }
            // The daemon has no expensive-model confirmation: it stores the pin and the next turn
            // either runs or the driver's own login says no.
            return .applied(model: model, provider: provider)
        }
        let change = try await client.configureModel(profile: botID, model: model,
                                                      provider: provider, confirm: confirm)
        if case .applied = change, botID == selectedBotID {
            await loadModelLabel()
        }
        return change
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
        let text = description.trimmingCharacters(in: .whitespacesAndNewlines)
        // The daemon calls it a persona and stores it in the bot's binding; the engine calls it a
        // description on the profile. One capability, two routes — and the table picks.
        if case .host = path(for: .botEdit, bot: botID) {
            try await client.editBot(botID, persona: text, model: nil, driver: nil)
        } else {
            try await client.configureDescription(profile: botID, description: text)
        }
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
        // There is no bot yet, so this is a host-level question rather than a per-bot one: the
        // table's `botCreate` sends it to `POST /v1/bots` on a host with no engine (the only way
        // such a host can gain a bot) and to `profiles.create` where an engine still mints profiles.
        switch hostPath(for: .botCreate) {
        case .host:
            return try await createBotOnHost(slug, persona: trimmedDescription,
                                             harness: harness, model: model)
        case .engine:
            do {
                let created = try await client.createProfile(
                    name: slug,
                    description: trimmedDescription.isEmpty ? nil : trimmedDescription,
                    soul: soul.isEmpty ? nil : soul
                )
                await loadBots()
                await refreshDisabledBots()
                return created
            } catch {
                // The socket is the channel, not the gate. A host whose relay is down (or which
                // never had one) still answers `POST /v1/bots`, and refusing here is what made
                // Create look broken on a perfectly healthy host.
                guard Self.meansNoEngine(error.localizedDescription)
                        || Self.meansNotConnected(error) else { throw error }
                return try await createBotOnHost(slug, persona: trimmedDescription,
                                                 harness: harness, model: model)
            }
        case .unavailable:
            // `botCreate` is `.host`, so a host that cannot serve it has said why in the table's
            // own sentence; the sheet prints it rather than a socket error.
            throw HostRouteRefusal(.botCreate)
        }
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
        turnRoutes[id] = .harness
        await botEvents?.rememberRoute(.harness, for: id)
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
        try await client.askBot(profile: profile, question: question, from: from, timeout: timeout)
    }

    /// One bot's SOUL.md and description, straight from the host.
    ///
    /// A harness bot's persona and model are its binding's, and there is no engine profile to
    /// describe: the answer is composed from the roster, so the settings surface shows what the bot
    /// actually runs instead of failing with the engine's absence.
    public func describeBot(_ profile: String) async throws -> ProfileDescription {
        switch path(for: .botEdit, bot: profile) {
        case .host:
            // The roster row **is** the description here: `GET /v1/bots` carries the binding's name,
            // persona and model, and the settings sheet has already read it. A second route for the
            // same three fields would be a copy that can disagree with the list.
            guard let row = harnessRoster.first(where: { $0.id == profile }) else {
                throw BotEventsError.notHarnessBacked
            }
            return ProfileDescription(name: row.name,
                                      description: row.problem ?? "",
                                      soul: row.persona ?? "",
                                      model: row.model,
                                      provider: nil)
        case .engine:
            return try await client.describeProfile(profile)
        case .unavailable:
            throw HostRouteRefusal(.botEdit)
        }
    }

    /// Every skill this host offers this bot, flattened — what the Skills panel lists.
    ///
    /// `skills.manage` is the engine's: a skill is a file in a profile the engine reads. A host with
    /// no engine has none, so the panel says so (`HostRoute.skillsManage` is `.engineOnly`, and its
    /// presentation there is a disabled control with this sentence) rather than the list coming back
    /// as "no skills" over a bot that has dozens.
    public func availableSkills(_ profile: String) async throws -> [String] {
        try requireRoute(.skillsManage, bot: profile)
        return try await client.availableSkills(profile: profile)
    }

    /// Turn one skill on or off for a bot.
    ///
    /// `profiles.configure` **replaces** `skills.disabled`, so the list sent is every skill that is off
    /// after this tap — computed from the host's own snapshot, never a one-item delta, which would
    /// silently re-enable everything else.
    public func setSkill(_ name: String, enabled: Bool, for profile: String,
                         using description: ProfileDescription) async throws {
        try requireEngineRoute(.botEdit, bot: profile)
        var disabled = Set(description.skills.filter { !$0.enabled }.map(\.name))
        if enabled { disabled.remove(name) } else { disabled.insert(name) }
        try await client.configureFeatures(profile: profile,
                                           disabledSkills: Array(disabled).sorted(),
                                           enabledMCPServers: nil)
    }

    /// Turn one MCP server on or off for a bot. Same replace rule, on `enabled_mcp_servers`.
    public func setMCPServer(_ name: String, enabled: Bool, for profile: String,
                             using description: ProfileDescription) async throws {
        try requireEngineRoute(.botEdit, bot: profile)
        var servers = Set(description.mcpServers.filter(\.enabled).map(\.name))
        if enabled { servers.insert(name) } else { servers.remove(name) }
        try await client.configureFeatures(profile: profile,
                                           disabledSkills: nil,
                                           enabledMCPServers: Array(servers).sorted())
    }

    /// A bot's soul — the text it is told to be — read from the store that serves this bot.
    ///
    /// On a Dunebot host the soul **is** the persona: `binding.json`'s own field, which
    /// `harness::run_turn_with` reads on every turn (`duned/src/instructions.rs`). The app used to
    /// answer this from the roster row, which is the same field but a copy taken at the last
    /// `GET /v1/bots`; reading the instructions route means the editor opens with the host's text,
    /// not with what the list happened to hold. An engine-held bot still asks its profile.
    public func soul(for profile: BotID) async throws -> String {
        switch path(for: .botSoul, bot: profile) {
        case .host:
            guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
            return try await events.getInstructions(bot: profile).persona.text
        case .engine:
            // The engine's soul is its profile's, and `describeBot` is the one read for it.
            return try await describeBot(profile).soul
        case .unavailable:
            // The table decided this host cannot serve it; the refusal is its sentence, not a
            // socket error dressed up as one.
            throw HostRouteRefusal(.botSoul)
        }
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
        switch path(for: .botSoul, bot: profile) {
        case .host:
            guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
            let document = try await events.putInstructions(bot: profile, name: nil, text: text)
            // The roster row carries the persona and three surfaces draw it — the list, the
            // settings header and `describeBot`. One roster read in the same turn the sheet closes
            // is what makes them show the saved text instead of the one they opened with.
            await loadBots()
            return document.text
        case .engine:
            try await client.configureSoul(profile: profile, soul: text)
            return text
        case .unavailable:
            throw HostRouteRefusal(.botSoul)
        }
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
        guard case .host = path(for: .botSoul, bot: bot) else {
            return [SoulField(
                id: "soul",
                title: "Soul",
                caption: "",
                empty: "Not written yet.",
                load: { try await self.soul(for: bot) },
                save: { try await self.saveSoul($0, for: bot) })]
        }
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
        if harnessOwns(profile), let events = botEvents {
            try await events.deleteHostBot(profile)
            harnessRoster.removeAll { $0.id == profile }
            turnRoutes[profile] = nil
            bots.removeAll { $0.id == profile }
        } else {
            try await client.deleteBot(profile)
        }
        hiddenBots.remove(profile)
        disabledBots.remove(profile)
        if selectedBotID == profile {
            // The pane cannot outlive the bot it was drawing: the row is gone, so the list's own
            // choice takes over rather than a conversation with no bot behind it.
            // [B2 navigation] the delete removed the conversation on screen: the replacement is
            // chosen for the reader, like a row tap whose row no longer exists.
            selectedBotID = Self.defaultBot(in: bots, hostName: hostName)?.id
            transcript = []
            transcriptOwner = nil
            selectedSessionID = nil
            // The pill named the bot that was just deleted; re-read it for the replacement.
            modelLabel = nil
            modelProvider = nil
            await loadModelLabel()
        }
        await loadBots()
    }

    /// Turn a bot off (its schedules paused) or back on.
    public func setBotEnabled(_ profile: String, _ enabled: Bool) async throws {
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
        try await client.setApprovalMode(mode)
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

    // MARK: Routines — the table decides where each bot's schedules live

    /// Whether `bot`'s schedules are the **host's own** (`/v1/routines`, `duned/src/routines_host.rs`)
    /// rather than the engine's `cron.manage`. A Dunebot host answers for the bots it runs itself;
    /// an engine profile keeps the engine, so that bot's behaviour is unchanged.
    public func usesHostRoutines(_ bot: BotID? = nil) -> Bool {
        if case .host = path(for: .routines, bot: bot ?? selectedBotID) { return true }
        return false
    }

    /// This bot's routines. Host first (`routinesOnHost`, which itself falls back to the per-bot
    /// route only on `engine_only`/404); an engine bot reads the engine's cron exactly as before.
    public func routines(for profile: String) async throws -> [BotRoutine] {
        if usesHostRoutines(profile) {
            return try await client.routinesOnHost(profile)
        }
        return try await client.routines(profile)
    }

    /// Create a routine from the New Routine form. Returns the row the host made, so the list can
    /// show it without a re-read. A refusal carries the host's own sentence.
    public func createRoutine(_ draft: RoutineDraft, for profile: String) async throws -> BotRoutine {
        if usesHostRoutines(profile) {
            return try await client.createRoutineOnHost(profile, draft: draft)
        }
        return try await client.createRoutine(profile, draft: draft)
    }

    /// Pause one routine, or put it back on its schedule.
    public func setRoutinePaused(_ jobID: String, paused: Bool, for profile: String) async throws {
        if usesHostRoutines(profile) {
            return try await client.setRoutinePausedOnHost(profile, jobID: jobID, paused: paused)
        }
        return try await client.setRoutinePaused(profile, jobID: jobID, paused: paused)
    }

    /// Delete a routine — the one verb that serves both kinds of bot: the host store answers 404
    /// for an engine cron id, and the per-bot fallback (`DELETE /v1/bots/{bot}/routines/{id}`)
    /// takes it from the engine.
    public func deleteRoutine(_ id: String, for profile: String) async throws {
        try await client.deleteRoutine(profile, id: id)
    }

    /// Fire a routine now. The host's own scheduler answers `202` and the result lands in the
    /// row's `last_result`; `409` arrives with its own sentence (the bot or the routine is
    /// already firing). Engine cron has no run-now, so the sheet only draws it for a bot whose
    /// schedules the host serves.
    public func runRoutineNow(_ id: String, for profile: String) async throws {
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
        switch path(for: .botMemory, bot: profile) {
        case .host:
            let instructions = try await hostInstructions(for: profile)
            return BotMemory(memory: Self.memoryDocument(named: Self.memoryName,
                                                        in: instructions),
                             user: Self.memoryDocument(named: Self.userMemoryName,
                                                       in: instructions))
        case .engine:
            return try await client.memory(profile)
        case .unavailable:
            throw HostRouteRefusal(.botMemory)
        }
    }

    /// One memory document, read fresh as the editor opens.
    public func memoryDocument(named name: String, for profile: BotID) async throws -> BotMemoryDocument {
        switch path(for: .botMemory, bot: profile) {
        case .host:
            guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
            do {
                let document = try await events.getInstructions(bot: profile, name: name)
                return Self.memoryDocument(document, named: name)
            } catch let refusal as BotEventsError {
                // A document nobody has written yet is a `404`, which is the ordinary state of a new
                // bot: the editor opens empty and the first save creates it. Anything else is the
                // host's refusal and travels unchanged.
                guard case .hostRefused(let status, _) = refusal, status == 404 else { throw refusal }
                return Self.emptyMemoryDocument(named: name)
            }
        case .engine:
            return try await client.memoryDocument(profile, name: name)
        case .unavailable:
            throw HostRouteRefusal(.botMemory)
        }
    }

    /// Write one memory document back. The host answers with the document it now holds, so the pane's
    /// count, size and edited time come from the file rather than from what was sent.
    public func saveMemoryDocument(_ text: String, named name: String,
                                   for profile: BotID) async throws -> BotMemoryDocument {
        switch path(for: .botMemory, bot: profile) {
        case .host:
            guard let events = botEvents else { throw BotEventsError.notHarnessBacked }
            let saved = try await events.putInstructions(bot: profile, name: name, text: text)
            return Self.memoryDocument(saved, named: name)
        case .engine:
            return try await client.saveMemoryDocument(text, name: name, for: profile)
        case .unavailable:
            throw HostRouteRefusal(.botMemory)
        }
    }

    // MARK: A bot's memory, as the host's instruction documents

    /// The document a Dunebot host keeps a bot's memory in, and the one beside it for what the bot
    /// knows about its owner. Slugs, because that is what the route stores and what its editor
    /// sends back — the `.md` the pane prints is the file's name, not a second name for the route.
    public static let memoryName = "memory"
    public static let userMemoryName = "user"

    /// The instructions resource for a bot the host serves, or the table's refusal.
    private func hostInstructions(for bot: BotID) async throws -> HostInstructions {
        guard case .host = path(for: .botMemory, bot: bot) else {
            throw HostRouteRefusal(.botMemory)
        }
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

    /// How many bot messages each room has that this device has not read yet.
    ///
    /// Rooms get the same promise a bot's row makes: a count of what is waiting, computed from the
    /// host's own log rather than from a socket the app is not holding.
    @Published public private(set) var roomUnreadCounts: [String: Int] = [:]

    /// The high-water `seq` each room was read to, by this device, persisted per host.
    private var roomReadSeq: [String: Int] = [:]

    private var roomReadKey: String { "dunebot.roomRead.\(hostName)" }

    private func loadRoomReadSeq() {
        guard let raw = Self.defaults.dictionary(forKey: roomReadKey) as? [String: Int] else { return }
        roomReadSeq = raw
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

    /// Mark a room read up to `seq`. Called when it opens and by its own view as new lines arrive,
    /// so reading a room can never leave a badge behind on the list.
    public func markRoomRead(_ roomID: String, seq: Int) {
        guard !roomID.isEmpty else { return }
        let mark = max(seq, 0)
        if mark > (roomReadSeq[roomID] ?? 0) {
            roomReadSeq[roomID] = mark
            saveRoomReadSeq()
        }
        if roomUnreadCounts[roomID] != nil { roomUnreadCounts[roomID] = nil }
    }

    public func markRoomRead(_ room: RoomSummary) {
        markRoomRead(room.id, seq: room.latestSeq ?? 0)
    }

    /// Count what the bots said in each room after this device's mark.
    ///
    /// `groups.list` reports each room's `latest_seq` but not how much of it is news, so the count
    /// comes from the room's own log — and only for rooms that moved since the mark, which makes an
    /// idle list cost zero extra requests. A room this device has never opened is seeded rather
    /// than badged, exactly like a bot on first launch: its history is not unread.
    public func refreshRoomUnread(in list: [RoomSummary]) async {
        let known = Set(list.map(\.id))
        roomUnreadCounts = roomUnreadCounts.filter { known.contains($0.key) }

        for room in list {
            let latest = room.latestSeq ?? 0
            guard let mark = roomReadSeq[room.id] else {
                markRoomRead(room.id, seq: latest)
                continue
            }
            guard latest > mark else {
                if roomUnreadCounts[room.id] != nil { roomUnreadCounts[room.id] = nil }
                continue
            }
            do {
                let page = try await client.roomPage(room.id, since: mark)
                let fresh = page.messages.filter { !$0.isOwner && $0.seq > mark }
                if fresh.isEmpty {
                    // Only the owner spoke (or only bookkeeping moved the seq): nothing to badge.
                    markRoomRead(room.id, seq: max(latest, page.latestSeq))
                } else {
                    roomUnreadCounts[room.id] = fresh.count
                }
            } catch {
                ClientLog.note("room \(room.id): unread read failed: \(error.localizedDescription)",
                               level: .warning, category: "rooms")
            }
        }
    }

    /// The room on screen, if any. A room and a bot share the one conversation pane — opening a
    /// room is not a window, it is the same place a bot's chat appears, so Escape/back and the pane
    /// behave identically for both.
    @Published public var activeRoom: RoomSummary?

    /// Bumped by ⌘R. The pane that is on screen watches this instead of owning a timer.
    @Published public private(set) var refreshTick = 0

    /// Ask whatever chat is on screen to re-read itself from the host.
    public func requestRefresh() { refreshTick += 1 }

    /// Show a room in the conversation pane, and remember it so the pane can be re-created.
    ///
    /// Opening is reading: the room's mark moves to its newest line the moment it is on screen, so
    /// the list cannot keep badging a chat the user is looking at.
    public func openRoom(_ room: RoomSummary) {
        activeRoom = room
        markRoomRead(room)
    }

    /// Leave the room; the pane falls back to the selected bot.
    public func closeRoom() {
        activeRoom = nil
    }

    /// Re-read the host's room list. Cheap (one call, a handful of rooms) and safe to spam.
    ///
    /// The unread sweep rides along: a room list is only worth showing if it says what is waiting
    /// in each room, and both halves come from the same host read.
    public func refreshRooms() async {
        // This guard used to skip every host with no engine, from when rooms were the engine's
        // (`rooms.list` over the relay). A direct host now owns its rooms and answers them over HTTP,
        // so the guard meant the Mac never asked while the phone listed the owner's own group chat.
        // The "no engine" case is still handled where it belongs — in the error path below.
        do {
            let list = try await client.rooms()
            rooms = list
            await refreshRoomUnread(in: list)
        } catch {
            if Self.meansNoEngine(error.localizedDescription) {
                await noteEngineUnavailable(error.localizedDescription)
                return
            }
            // A stale list beats an empty one — but the log remembers why it is stale.
            ClientLog.note("rooms.list failed: \(error.localizedDescription)",
                           level: .warning, category: "rooms")
        }
    }

    /// Open a room and put it at the top of the list immediately, without waiting for a re-read.
    @discardableResult
    public func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        let room = try await client.createRoom(name: name, members: members)
        rooms.removeAll { $0.id == room.id }
        rooms.insert(room, at: 0)
        await refreshRooms()
        return room
    }

    /// The room a list's long-press menu asked to rename, by id.
    ///
    /// Rename has exactly one entry point — the row's context menu on both platforms — so neither
    /// the room's toolbar nor its header carries a Rename button. The list names a room here and
    /// opens it; the room's own view opens its field and clears this value.
    @Published public var renameRequest: String?

    /// Ask a room to show its rename field (the row's context menu, not a button in the room).
    public func requestRename(_ roomID: String) { renameRequest = roomID }

    /// Rename a room on the host, then here.
    public func renameRoom(_ roomID: String, to name: String) async throws {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        try await client.renameRoom(roomID, name: trimmed)
        if let index = rooms.firstIndex(where: { $0.id == roomID }) {
            let old = rooms[index]
            rooms[index] = RoomSummary(id: old.id, name: trimmed, members: old.members,
                                       updatedAt: old.updatedAt, latestSeq: old.latestSeq,
                                       lastSpeaker: old.lastSpeaker, lastFromOwner: old.lastFromOwner,
                                       lastText: old.lastText, lastAt: old.lastAt)
        }
        if activeRoom?.id == roomID { activeRoom = rooms.first { $0.id == roomID } }
        await refreshRooms()
    }

    /// Remove a room from the host, then from the list.
    public func disbandRoom(_ roomID: String) async throws {
        try await client.disbandRoom(roomID)
        rooms.removeAll { $0.id == roomID }
    }

    /// Rooms this host hosts, newest first.
    public func groupChats() async throws -> [RoomSummary] { try await client.rooms() }

    /// Open a room with the bots the owner picked.
    @discardableResult
    public func startGroupChat(name: String, members: [String]) async throws -> RoomSummary {
        try await createRoom(name: name, members: members)
    }

    /// One page of a room's conversation.
    public func roomPage(_ roomID: String, since: Int?) async throws -> RoomPage {
        try await client.roomPage(roomID, since: since)
    }

    /// Say something in a room; `@bot` names who should answer.
    public func sendRoomMessage(_ roomID: String, text: String) async throws {
        try await client.sendRoomMessage(roomID, text: text)
    }

    /// The same, with files: the host stores them and the message carries their paths.
    public func sendRoomMessage(_ roomID: String, text: String,
                                attachments: [RoomAttachment]) async throws {
        try await client.sendRoomMessage(roomID, text: text, attachments: attachments)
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
        // `ping` is the handshake's own wire name: a host with no engine has no socket to time.
        guard isEnginePath(.capabilities) else {
            latencyMS = nil
            return
        }
        guard connection.isLive else {
            latencyMS = nil
            return
        }
        let client = self.client
        let started = Date()
        let answered = await withTaskGroup(of: Bool.self) { group -> Bool in
            group.addTask {
                do { try await client.ping(); return true } catch { return false }
            }
            group.addTask {
                try? await Task.sleep(nanoseconds: UInt64(max(0.5, budget) * 1_000_000_000))
                return false
            }
            let first = await group.next() ?? false
            group.cancelAll()
            return first
        }
        guard answered else { return }
        latencyMS = max(0, Int(Date().timeIntervalSince(started) * 1000))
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
        guard let bot = botFor(request), harnessOwns(bot) else {
            do {
                try await client.decline(request.id, with: .methodNotFound)
                pendingRequests.removeAll { $0.id == request.id }
            } catch {
                lastSendError = "could not withdraw the request: \(error.localizedDescription)"
            }
            return
        }
        pendingRequests.removeAll { $0.id == request.id }
        harnessPending[bot]?.removeAll { $0.id == request.id }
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
        // The route of the bot that *asked*, not necessarily the one on screen: a card can outlive
        // a bot switch, and its answer belongs to the turn that opened it.
        guard let bot = botFor(request), harnessOwns(bot), let events = botEvents else {
            do {
                try await client.answer(request.id, with: result)
                pendingRequests.removeAll { $0.id == request.id }
            } catch {
                lastSendError = "\(failure): \(error.localizedDescription)"
            }
            return
        }
        do {
            try await events.answer(bot: bot, request: request.id, result: result)
            pendingRequests.removeAll { $0.id == request.id }
            harnessPending[bot]?.removeAll { $0.id == request.id }
        } catch BotEventsError.notWaiting {
            // Answered on the other device, or withdrawn after its timeout, or never this turn's.
            // That is a stale card, not a failure to fix: say so and drop it, no error banner.
            ClientLog.note("\(request.id) is no longer waiting; the card was stale",
                           level: .info, category: "approvals")
            pendingRequests.removeAll { $0.id == request.id }
            harnessPending[bot]?.removeAll { $0.id == request.id }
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
        if let streaming = harnessStreamBot, turnRoute(for: streaming) == .harness { return streaming }
        return selectedBotID
    }

    /// Whether `bot`'s turns — and therefore its frames — come from the daemon's HTTP path.
    ///
    /// Defined with the route map (see `harnessOwns` above), where the roster and the host's engine
    /// answer live: a bot the roster lists is the daemon's whether or not this launch has asked
    /// `GET /v1/bots/{bot}/turn` yet.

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

    private func observeEvents() async {
        eventTask?.cancel()
        let events = client.events
        eventTask = Task { [weak self] in
            for await event in events {
                guard let self else { return }
                await self.apply(event, from: .relay)
            }
        }
    }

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
                await self.apply(event, from: .harness)
            }
        }
    }

    /// Apply one frame, but only if it came from the path this bot's turns take.
    ///
    /// The coexistence rule, in one line of code: **a bot is served by exactly one path, so a frame
    /// from the other path is dropped whole** — before the transcript, the pending-request store or
    /// the activity tracker see it. Without this a harness bot's reply could be drawn twice (once
    /// by each transport) and a `message.complete` from the path that did not run could close a turn
    /// the other one is still writing.
    private func apply(_ event: ClientEvent, from source: BotTurnRoute) async {
        guard admits(event, from: source) else { return }
        noteWireEvent(event)
        // Before any of the branches below: an event for a bot the user is not looking at is still
        // *that bot's* activity, and those branches return early for exactly that reason.
        trackActivity(event)
        // And after every one of them, including the early returns: the model's own run flags are
        // the authority for the open bot, whatever the event said.
        defer { syncActivityWithRunState() }
        // The window shows one conversation; the socket may be naming another. Before a single
        // branch can drop the event, decide whether the naming is a *move* of the conversation on
        // screen (adopt it, once, and let the event through) or somebody else's traffic (count it as
        // unseen and return as before).
        if let named = Self.session(of: event), Self.carriesContent(event) {
            let open = selectedSessionID
            let known = sessionAliases[named] ?? named
            if known != open, await adoptMovedConversation(named, insteadOf: open) {
                // Adopted: `selectedSessionID` is now the named session, so the branch below is the
                // right one and applies this event to the conversation it belongs to.
            } else if known != open {
                noteUnseen(named)
                // A content event naming a session this app cannot place: after the host-service move
                // a reconnect or a prefetch release mints a runtime id the pane never learned, and the
                // event was dropped outright. That is the report of a reply appearing only after
                // leaving the chat and coming back, while the bot list already showed it. Re-read what
                // is on screen — applying another conversation's session here would be worse than the
                // delay.
                scheduleOpenRefresh()
                return
            }
        } else if let moving = Self.session(of: event), moving != selectedSessionID {
            // Not content (a context gauge, a bare `session.updated`): worth recording that the
            // session moved, not worth a resume.
            noteUnseen(moving)
        }
        switch event {
        case .ready:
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
        case .state(let state):
            // One funnel, and it is not the transport's to decide: `applyRelayState` lets the host's
            // own `/v1/health` answer outvote every socket transition.
            applyRelayState(state)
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
            // Its own row, appended *now*: the cards that follow this commentary belong under it,
            // and waiting for `message.complete` would put the line after the answer it preceded.
            // The row that a tool call already sealed is this same commentary; the gate inside keeps
            // it from being written a second time a minute later (which is what was on screen).
            appendAssistantRow(id: "interim-\(key)", text: text, at: Date())
            // When the host says the words already went out as deltas, they are sitting in the
            // live bubble; the row above replaces it, so the bubble must let go of them.
            if alreadyStreamed { setStreamed("") }

        case .messageDelta(let session, let text):
            guard session == selectedSessionID else { return }
            beginLiveTurn()
            isStreaming = true
            runningSessions.insert(session)
            appendStreamed(text)
        case .thinkingDelta(let session, let text):
            // Same stream discipline as the reply, a different destination: reasoning belongs
            // beside the answer, never inside it. An empty `text` never reaches here (the decoder
            // drops the heartbeat), so accumulated reasoning is only ever *added* to.
            guard session == selectedSessionID else { return }
            beginLiveTurn()
            isStreaming = true
            runningSessions.insert(session)
            reasoningText += text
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
            // Reasoning is a separate stream and used to be wiped here, so a turn's thinking was
            // visible while it ran and gone the moment the answer landed.
            if !reasoningText.isEmpty {
                transcript.append(TranscriptEntry(id: "reasoning-\(UUID().uuidString)",
                                                  role: .reasoning,
                                                  text: reasoningText))
            }
            // The turn's tool cards become transcript rows *before* the answer: appending the
            // assistant message first would push every card underneath the reply it produced,
            // and leaving them in `liveTools` meant the next resume — which answers with the
            // host's messages only — wiped them from the thread.
            flushLiveTools()
            appendAssistantRow(id: UUID().uuidString, text: finalText, at: Date())
            // The list's third line follows the conversation without waiting for a re-list.
            if let bot = selectedBotID, let line = Self.previewLine(finalText) {
                botPreviews[bot] = line
                botPreviewTimes[bot] = Date()
            }
            setStreamed("")
            isStreaming = false
            // One value, published after the row exists: the voice loop reads it to know the turn it
            // sent is the turn it may now speak. `finalText` (not `text`) so a completion that
            // carries no body still speaks what the streamed deltas built.
            lastCompletion = TurnCompletion(session: session, text: finalText)
            reasoningText = ""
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
            // the conversation's running total in the number the row has room for, and this turn's
            // own tokens beside it. Nothing is derived — both came off the frame.
            guard session == selectedSessionID, sessionTotal > 0 else { return }
            sessionTokens = sessionTotal
            turnTokens = total > 0 ? total : nil
            // The same number feeds the context pair the header and the row already print: a harness
            // host has no window to report, so the running total is the honest fill it can give.
            claimContextUsage(used: sessionTotal, max: 0, session: session, botID: selectedBotID)
        case .toolStart(let session, let name, let callID, let input):
            guard session == selectedSessionID else { return }
            beginLiveTurn()
            isStreaming = true
            runningSessions.insert(session)
            // The card's label is the wire's `name`; the old projection rendered the literal word
            // "tool" for every call. An unnamed call is said to be unknown rather than mislabelled.
            let resolved = name.isEmpty ? "unknown tool" : name
            // Server-side commentary is a courtesy, not a guarantee: `message.interim` only fires
            // when the agent runtime offers the callback, and this host's provider does not. The
            // words the model streamed *before* reaching for a tool are the same commentary, and
            // they are about to be overwritten by the answer — so they are sealed here.
            sealCommentary()
            if let index = liveTools.firstIndex(where: { $0.id == callID }) {
                // ACP omits the title on follow-up updates. The host now fills it in, but an older
                // host sends it empty: an update must not rename a call this client already knows
                // (`unknown tool` over a known `bash` is the row the owner asked about).
                if !name.isEmpty { liveTools[index].name = name }
                liveTools[index].input = input
                liveTools[index].isRunning = true
            } else {
                liveTools.append(LiveTool(id: callID, name: resolved, input: input))
            }
        case .toolProgress(let session, let callID, let text):
            guard session == selectedSessionID else { return }
            if let index = liveTools.firstIndex(where: { $0.id == callID }) {
                liveTools[index].output = text
            }
        case .toolComplete(let session, let name, let callID, let output, _, let durationMS):
            guard session == selectedSessionID else { return }
            if let index = liveTools.firstIndex(where: { $0.id == callID }) {
                if let name, !name.isEmpty { liveTools[index].name = name }
                liveTools[index].output = output
                liveTools[index].isRunning = false
                liveTools[index].durationMS = durationMS
            } else {
                // A completion whose start this client never saw — a replayed event, or a tool
                // that began before the socket reattached — still deserves a row with its name.
                let resolved = (name?.isEmpty == false ? name : nil) ?? "unknown tool"
                liveTools.append(LiveTool(id: callID,
                                          name: resolved,
                                          output: output,
                                          isRunning: false,
                                          durationMS: durationMS))
            }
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
            pendingRequests.append(request)
            if source == .harness, let bot = botFor(request) {
                harnessPending[bot, default: []].removeAll { $0.id == request.id }
                harnessPending[bot, default: []].append(request)
            }
        case .requestCancelled(let id, _):
            // A withdrawal is a dismissal on every surface at once — the card, and the copy kept
            // for a bot switch. It is never turned into a deny.
            pendingRequests.removeAll { $0.id == id }
            for bot in Array(harnessPending.keys) {
                guard let kept = harnessPending[bot] else { continue }
                let remaining = kept.filter { $0.id != id }
                harnessPending[bot] = remaining.isEmpty ? nil : remaining
            }
        case .sessionUpdated:
            // The event carries no detail the pane can use: the transcript it would refresh is
            // reloaded by `resumeSession`, and re-listing every session here turned one host
            // notification into a `session.list` storm.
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
            isStreaming = false
            runningSessions.remove(named)
            reasoningText = ""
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

    /// Whether a frame may be applied, given where it came from.
    ///
    /// Transport-wide signals (`ready`, `state`) and frames that only decorate a row
    /// (`sessionUpdated`, `reactionUpdated`) belong to no turn, so they pass either way. Everything
    /// that shapes the conversation — deltas, completions, tool cards, context, requests and their
    /// withdrawals — belongs to whoever runs the bot's turns, and the host already said who that is.
    private func admits(_ event: ClientEvent, from source: BotTurnRoute) -> Bool {
        guard Self.shapesTurn(event) else { return true }
        // The bot the frame is *about*: the conversation it names when this launch knows whose it
        // is, otherwise the one on screen — a harness stream is per bot, so its frames are the
        // open bot's even when they name no session.
        let named: SessionID?
        if case .request(let request) = event {
            named = Self.sessionID(of: request)
        } else {
            named = Self.session(of: event)
        }
        guard let bot = named.flatMap({ sessionBots[$0] }) ?? selectedBotID else { return true }
        return turnRoute(for: bot) == source
    }

    /// The events that write to a transcript, a card or a run flag — the ones the routing rule owns.
    private static func shapesTurn(_ event: ClientEvent) -> Bool {
        switch event {
        case .messageDelta, .messageComplete, .thinkingDelta, .interimMessage,
             .toolStart, .toolProgress, .toolComplete, .contextUsage, .turnUsage,
             .request, .requestCancelled, .error:
            return true
        case .botMessage:
            // A bot-to-bot exchange writes a row to this transcript, so it belongs to whoever runs
            // the bot's turns, exactly like a delta — not to whatever stream happens to be open.
            return true
        case .ready, .state, .sessionUpdated, .reactionUpdated, .unknown:
            return false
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
            botActivityTracker.apply(event, bot: bot)
            holdDone(for: bot)
        case .request(let request):
            // Waiting is a run paused on the user. A request that names no session still blocks the
            // run the app is showing, so it is the open bot's.
            let session = Self.sessionID(of: request)
            guard let bot = session.flatMap({ sessionBots[$0] }) ?? selectedBotID else { return }
            botActivityTracker.apply(event, bot: bot)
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
        botActivityTracker.setStreaming(
            isStreaming || isCompressing || runningSessions.contains(selectedSessionID ?? ""),
            for: bot)
        botActivityTracker.setWaitingOnUser(!pendingRequests.isEmpty, for: bot)
        holdDone(for: bot)
    }

    /// Keep the `done` hold honest on screen: schedule the redraw that ends it, or cancel one a new
    /// turn made obsolete.
    ///
    /// The tracker's answer is the only authority here — this reads it rather than duplicating the
    /// four-second rule, so the timer cannot disagree with the face.
    private func holdDone(for botID: BotID) {
        if botActivityTracker.activity(for: botID) == BotAvatarActivity.done {
            guard doneExpiry[botID] == nil else { return }
            doneExpiry[botID] = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .seconds(BotActivityTracker.doneHold))
                // A cancelled task wakes here too: `try?` swallows the cancellation, and without
                // this guard the task a *new* turn scheduled would be cleared by the old one.
                guard !Task.isCancelled, let self else { return }
                self.doneExpiry[botID] = nil
                self.botActivityTracker.expireDone(for: botID)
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

    /// Turn whatever the live bubble is holding into its own assistant row.
    ///
    /// Called when the model reaches for a tool: the text so far is commentary *about* the work,
    /// and the bubble it sits in is the answer's, which the next delta starts filling in. Without
    /// this the commentary is silently replaced instead of staying where it was read.
    private func sealCommentary() {
        let text = streamedText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        sealedCommentary.append(text)
        appendAssistantRow(id: "commentary-\(UUID().uuidString)", text: text, at: Date())
        setStreamed("")
    }

    private func beginLiveTurn() {
        guard !isStreaming else { return }
        flushLiveTools()
        turnRowStart = transcript.count
        // The previous turn's `+N` describes a turn that is over; it goes when a new one starts so
        // the row never shows two turns' numbers at once.
        turnTokens = nil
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
    private func appendAssistantRow(id: String, text: String, at date: Date?) -> Bool {
        // What this turn has not already written. The completion repeats the whole message of the
        // turn, whose sealed commentaries are rows already — appending it verbatim printed them a
        // second time under themselves. Only the unsaid paragraphs are worth a row.
        let fresh = TranscriptVisibility.unsaid(text, by: turnAssistantRows)
        guard !fresh.isEmpty else { return false }
        transcript.append(TranscriptEntry(id: id, role: .assistant, text: fresh, at: date))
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
        liveTools = []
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
        if let bot = selectedBotID, case .host = path(for: .transcript, bot: bot),
           let events = botEvents {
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

        // Two attempts at most: a page that brings nothing new but *does* move the cursor is a
        // cursor that was one page stale (the transcript was replaced under it), and asking again
        // from where the host says to continue is the whole fix. A page that brings nothing new and
        // does not move the cursor means there is nothing older, so the row stops offering it.
        for attempt in 1...2 {
            guard let cursor = earlierCursor, cursor > 0 else { return }
            guard case .engine = path(for: .transcript, bot: selectedBotID) else { return }
            do {
                let page = try await client.historyPage(sid, profile: selectedBotID,
                                                        cursor: cursor, limit: limit)
                guard selectedSessionID == sid else { return }
                // De-duplicated against the ids the model already holds, which `transcriptDidChange`
                // maintains: `Set(transcript.map(\.id))` here was 6,400 string hashes on the main
                // actor for every page that landed.
                let fresh = page.entries.filter { !transcriptIDs.contains($0.id) }
                ClientLog.note("earlier page: asked at \(cursor), got \(page.entries.count) rows, "
                               + "\(fresh.count) new, cursor now \(page.cursor.map(String.init) ?? "nil")",
                               level: .info, category: "paging")
                earlierCursor = page.cursor
                if page.total > 0 { historyTotal = page.total }
                guard !fresh.isEmpty else {
                    if page.cursor == nil {
                        // Nothing older exists; say so by taking the row away rather than leaving a
                        // button that answers with nothing.
                        earlierCursor = nil
                    } else if attempt == 2 {
                        ClientLog.note("earlier page kept returning rows already on screen",
                                       level: .warning, category: "paging")
                    }
                    continue
                }
                let decorated = await SentAttachmentVault.decorated(fresh, sessionID: sid)
                // The vault join is a suspension: the conversation can have moved under it.
                guard selectedSessionID == sid else { return }
                transcript.insert(contentsOf: decorated, at: 0)
                turnRowStart += fresh.count
                // A page the *reader* asked for is re-anchored to the row they were reading; a page
                // the background fill fetched is not, because nobody was looking at the fold — the
                // reader is at the newest rows and a re-anchor would yank them into history.
                if !silent {
                    earlierAnchor = fold
                    earlierLoads += 1
                }
                cacheTranscriptSoon(sid)
                return
            } catch {
                guard selectedSessionID == sid else { return }
                lastSendError = "could not load earlier messages: \(error.localizedDescription)"
                ClientLog.note("session.history failed: \(error.localizedDescription)",
                               level: .warning, category: "paging")
                return
            }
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
    public var visibleLiveToolEntries: [TranscriptEntry] {
        TranscriptVisibility.showsLiveCards(showToolCalls: showToolCalls, hasLiveTools: !liveTools.isEmpty)
            ? liveToolEntries : []
    }

    /// The agent's task board for the conversation on screen.
    ///
    /// Recomputed from the rows themselves — the running turn's cards first, then the loaded
    /// transcript — so a resume, a paging adopt or a bot switch all end at the board the host
    /// actually has. Never accumulated: a closed loop of appends is exactly what goes stale when
    /// history is reloaded under the reader. Nil means the session has no board, and the strip
    /// above the composer is not drawn at all.
    public var taskBoard: TodoBoard? {
        TodoBoard.board(from: transcript, live: liveToolEntries)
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
public final class PreviewGatewayClient: GatewayClientProtocol, @unchecked Sendable {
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

    public var state: TransportState { get async { .open } }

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

    public func connect() async throws {
        continuation.yield(.ready(replayEpoch: nil))

        // Anything that must land *after* the shell has opened a session is deferred: a
        // delta for a session that is not selected yet is dropped by `AppModel`, which is
        // the correct behaviour and would make these previews look inert.
        let continuation = self.continuation
        switch scenario {
        case .offline:
            continuation.yield(.state(.reconnecting(attempt: 2)))
        case .streaming:
            Task {
                // Everything is deferred past the shell's first selection: a delta for a session
                // that is not selected yet is dropped by `AppModel`, which is the correct
                // behaviour and would make this preview look inert.
                let act: (ClientEvent) -> Void = { continuation.yield($0) }
                try? await Task.sleep(nanoseconds: 300_000_000)
                act(.thinkingDelta(session: "preview-1",
                                   text: "The vault is 1.2 GB, so the first snapshot is the expensive one."))
                try? await Task.sleep(nanoseconds: 300_000_000)
                act(.toolStart(session: "preview-1", name: "bash", callID: "preview-tool-1",
                               input: "rsync -a --delete ~/vault/ ~/backup/vault/"))
                try? await Task.sleep(nanoseconds: 400_000_000)
                act(.toolComplete(session: "preview-1", name: "bash", callID: "preview-tool-1",
                                  output: "sent 1,204 files · 1.2G · exit 0", ok: true, durationMS: 800))
                for chunk in ["Snapshotting the vault first, ",
                              "then I'll diff the docs tree.\n\n",
                              "```sh\nrsync -a --delete ~/vault/ ~/backup/vault/\n```"] {
                    try? await Task.sleep(nanoseconds: 450_000_000)
                    act(.messageDelta(session: "preview-1", text: chunk))
                }
            }
        case .approval:
            Task {
                try? await Task.sleep(nanoseconds: 400_000_000)
                continuation.yield(.request(ServerRequest(
                    id: .string("srq-7"),
                    method: "approval",
                    params: .object([
                        "kind": .string("shell"),
                        "prompt": .string("rm -rf ~/jobs/dunebot/.build"),
                        "reason": .string("Clears the stale build cache before a clean build. The source tree is untouched."),
                        "session": .string("preview-1"),
                    ])
                )))
            }
        case .sessions, .empty:
            break
        }
    }

    public func disconnect() async {}

    public func ping() async throws {}

    /// Four plausible bots, deliberately different lengths and initials, so a preview of the
    /// switcher shows the real thing: several assistants, one host, one row selected.
    public func listBots() async throws -> [Bot] {
        PreviewGatewayClient.bots
    }

    static let bots: [Bot] = [
        Bot(id: "assistant", displayName: "Assistant"),
        Bot(id: "ops", displayName: "Ops"),
        Bot(id: "charlie", displayName: "Scribe"),
        Bot(id: "night-ops", displayName: "Night shift"),
    ]

    public func listSessions(limit: Int) async throws -> [SessionSummary] {
        try await listSessions(limit: limit, profile: nil, includeHidden: true)
    }

    /// Deterministic per-bot slices: the first bot keeps the full list (previews elsewhere hard
    /// code `preview-1`, which must exist), while the others get shorter, disjoint sets so a row
    /// leaking between bots would be visible on screen rather than plausible.
    public func listSessions(limit: Int, profile: String?, includeHidden: Bool) async throws -> [SessionSummary] {
        guard scenario != .empty else { return [] }
        let rows = PreviewGatewayClient.sessions
        switch profile {
        case "ops": return Array(rows.prefix(2))
        case "charlie": return Array(rows.suffix(1))
        case "night-ops": return []
        default: return rows
        }
    }

    /// Deterministic, so two preview renderings of the same scenario are the same picture.
    static let sessions: [SessionSummary] = {
        let now = Date()
        return [
            SessionSummary(id: "preview-1",
                           title: "Vault backup + docs sync",
                           updatedAt: now.addingTimeInterval(-42),
                           preview: "Snapshotting the vault first",
                           running: true),
            SessionSummary(id: "preview-2",
                           title: "Tailscale ACL audit",
                           updatedAt: now.addingTimeInterval(-3 * 3_600),
                           preview: "Reviewed 3 tags · no drift"),
            SessionSummary(id: "preview-3",
                           title: "Gateway handshake retry",
                           updatedAt: now.addingTimeInterval(-30 * 3_600),
                           preview: "The ticket is only valid once"),
            SessionSummary(id: "preview-4",
                           title: "Sparse routing notes",
                           updatedAt: now.addingTimeInterval(-5 * 86_400),
                           preview: "Draft is in Obsidian under research/"),
        ]
    }()

    public func resumeSession(_ id: SessionID) async throws -> SessionResume {
        SessionResume(id: id,
                      entries: [
                        TranscriptEntry(id: "1", role: .user,
                                        text: "Back up the vault and re-sync docs."),
                        TranscriptEntry(id: "2", role: .assistant,
                                        text: "Snapshotting the vault first, then I'll diff the docs tree.\n\n**Plan**\n\n1. `rsync` the vault to `~/backup/vault`\n2. Diff `docs/` against the backup\n3. Report only files that changed\n\n> Nothing is deleted until the diff is reviewed."),
                        TranscriptEntry(id: "3", role: .tool,
                                        text: "bash · rsync -a ~/vault/ ~/backup/vault/ · 0.8s · exit 0"),
                        TranscriptEntry(id: "4", role: .assistant,
                                        text: "Backup is in place — 1,204 files, no errors. Diffing next."),
                      ],
                      inflight: nil,
                      openRequests: [])
    }

    public func createSession(model: String?, provider: String?) async throws -> SessionID { "preview-new" }
    public func history(_ id: SessionID, limit: Int) async throws -> [TranscriptEntry] { [] }
    public func submit(session: SessionID, text: String) async throws -> TurnDelivery { .streaming }
    public func steer(session: SessionID, text: String) async throws {}
    public func interrupt(session: SessionID) async throws {}
    public func rewind(session: SessionID, toRowID: Int64, then text: String) async throws {}
    /// No catalogue here, and no invented one: a hardcoded model list in this fixture is what put
    /// a single `deepseek` on the sheet as if the host had named it — the one place a catalogue
    /// could come from without a host behind it. The sheet's designed states are "reading…", the
    /// host's own list, and the unreachable sentence; previews render the last like everything
    /// else, so a preview can no longer sell a catalogue the host never sent.
    public func modelOptions() async throws -> [ModelOption] {
        throw GatewayError.notConnected
    }

    public func modelCatalog() async throws -> ModelCatalog {
        throw GatewayError.notConnected
    }

    /// Previews have no host to compact; answering is enough for the header's notice to render.
    public func compress(session: SessionID) async throws {}

    public func answer(_ request: ServerRequestID, with result: JSONValue) async throws {}
    public func decline(_ request: ServerRequestID, with error: RPCError) async throws {}
}
#endif
