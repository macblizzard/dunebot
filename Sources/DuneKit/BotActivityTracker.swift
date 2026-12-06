import Foundation

/// One bot, as the wire names it: the gateway's `profile` string.
///
/// Aliased rather than wrapped because that is what every layer already passes around — `Bot.id`,
/// `endlessSession(for:)`, `botFaces` — and a wrapper would only be unwrapped again at each call.
public typealias BotID = String

/// What each bot is doing, reduced from the events the client already receives.
///
/// The reference derives a bot's face from the *run*, not from a provider's free-text status
/// (`logo-avatar-activity.ts`), and this is that derivation with the run held as per-bot state. It
/// is deliberately not a view: nothing here imports SwiftUI, nothing here reads the clock, and every
/// method is a pure function of the state it is handed, so a test can drive one bot through a turn
/// and assert the face at each step without a socket, a host or a screen.
///
/// The precedence itself lives in `BotAvatarActivity.from(status:toolNames:composing:thinking:background:)`
/// and is *not* repeated here: this type only keeps the inputs that call needs, and `activity(for:)`
/// hands them over. That matters — a second copy of the ordering is how the roster and the reference
/// drift apart.
///
/// What it tracks, per bot:
///
/// | input | source event | what it decides |
/// | --- | --- | --- |
/// | `status` | turn lifecycle (`setStreaming`, `setStatus`) | idle / waiting / in flight |
/// | `finishedAt` | `messageComplete`, the stream stopping | done, held for a few seconds |
/// | `blocked` | a host `error` event for this bot | blocked, until the next turn starts |
/// | `openCalls` | `toolStart` … `toolComplete` | reading, writing, running, searching, computer, working |
/// | `composing` | `messageDelta`, `interimMessage` | writing, when no tool is out |
/// | `thinking` | `thinkingDelta` | thinking, when nothing else is |
/// | `background` | `setBackground` | idle, over everything |
///
/// With nothing in flight and no tool named, a working run is `analysing`: it has the result and is
/// working out what to do with it. That is the one word the tracker gets without a signal, so it is
/// the vaguest one that is still true.
///
/// A tool leaves `openCalls` when it completes, which is what makes a finished tool fall back to
/// thinking (the model went back to deliberating) or working (it did not) instead of leaving the
/// face stuck on the pose of the tool it already finished.
///
/// **`done` is a hold, not a state the wire sends.** When a turn ends the tracker records *when* it
/// ended, and `activity(for:)` answers `done` for `doneHold` seconds after that, then `idle`. The
/// clock is injected (`init(now:)`) so a test can step over the window without sleeping, and the
/// struct still reads no clock of its own.
///
/// **`blocked` is a flag, not a status.** A host error names a session, not a run, and a failed run
/// is not the only way to reach it; so the event sets a flag that outranks every other input and is
/// cleared by the first event of the next turn.
public struct BotActivityTracker: Sendable {

    /// Everything one bot's next face is derived from. Exposed for tests; callers go through
    /// `activity(for:)`.
    public struct State: Sendable, Equatable {
        /// The run's lifecycle: `running`, `completed`, `failed`, `waiting_input`, or `nil`.
        public var status: String?
        /// Helper work that must not show up in the chat as activity.
        public var background: Bool
        /// Paused on the user (an approval or a clarify). Outranks everything but a failure.
        public var waitingOnUser: Bool
        /// A host error ended this bot's turn. Outranks everything until the next turn starts.
        public var blocked: Bool
        /// When the last turn ended, while `done` is still worth drawing. `nil` before one has, and
        /// cleared when the next turn starts or the hold expires.
        public var finishedAt: Date?
        /// When the turn now on the face began. Set by the first work of a run and kept across every
        /// state it passes through, so the clock beside the state word measures the *turn*, not the
        /// word: `working`, then `writing`, then `running` all print one growing duration.
        public var runStartedAt: Date?
        /// When that turn ended — `nil` while it is still running. A finished or failed turn keeps
        /// it so its length stays readable; the next turn's first work starts a new clock.
        public var runEndedAt: Date?
        /// Tools with a `toolStart` and no `toolComplete` yet, in the order they started.
        public var openCalls: [OpenCall]
        /// The model is writing a message.
        public var composing: Bool
        /// The model is reasoning.
        public var thinking: Bool

        public init(status: String? = nil,
                    background: Bool = false,
                    waitingOnUser: Bool = false,
                    blocked: Bool = false,
                    finishedAt: Date? = nil,
                    runStartedAt: Date? = nil,
                    runEndedAt: Date? = nil,
                    openCalls: [OpenCall] = [],
                    composing: Bool = false,
                    thinking: Bool = false) {
            self.status = status
            self.background = background
            self.waitingOnUser = waitingOnUser
            self.blocked = blocked
            self.finishedAt = finishedAt
            self.runStartedAt = runStartedAt
            self.runEndedAt = runEndedAt
            self.openCalls = openCalls
            self.composing = composing
            self.thinking = thinking
        }
    }

    /// One tool call in flight: the id `toolComplete` matches on, and the wire name the face reads.
    public struct OpenCall: Sendable, Equatable, Hashable {
        public var callID: String
        public var name: String

        public init(callID: String, name: String) {
            self.callID = callID
            self.name = name
        }
    }

    private var states: [BotID: State] = [:]

    /// How long a finished turn keeps reading `done` before the face goes back to `idle`.
    public static let doneHold: TimeInterval = 4

    /// Where `done`'s hold is measured from. Injected rather than read: the tracker stays a value a
    /// test can step through, and no call site has to know the wall clock exists.
    private let clock: @Sendable () -> Date

    public init(now: @escaping @Sendable () -> Date = { Date.now }) {
        self.clock = now
    }

    // MARK: - Reading

    /// The face this bot should wear. An unknown bot is `idle`: nothing has happened yet, which is
    /// exactly what a bot you have never opened looks like.
    ///
    /// The two states the wire never sends are decided here, in this order: `blocked` (a host error
    /// outranks everything, including a tool still listed as running), then `done` while the hold
    /// lasts — but never for helper work, which is idle over everything.
    public func activity(for botID: BotID) -> BotAvatarActivity {
        let state = state(for: botID)
        if state.blocked { return .blocked }
        if !state.background,
           let finished = state.finishedAt,
           clock().timeIntervalSince(finished) < Self.doneHold {
            return .done
        }
        return BotAvatarActivity.from(status: status(of: state),
                                      toolNames: state.openCalls.map(\.name),
                                      composing: state.composing,
                                      thinking: state.thinking,
                                      background: state.background)
    }

    /// The inputs behind that face. For tests and for a caller that wants to log *why* a bot looks
    /// busy; a view must use `activity(for:)`.
    public func state(for botID: BotID) -> State {
        states[botID] ?? State()
    }

    /// True while this bot has anything worth drawing — a cheap "should the list redraw" test.
    public func isActive(_ botID: BotID) -> Bool {
        activity(for: botID) != .idle
    }

    /// The clock for the turn this bot is on, or `nil` when there is no run to time.
    ///
    /// It is the run's clock and not the state's: the same start instant is returned while the face
    /// moves through `working`, `writing` and every tool, and `endedAt` freezes the length once the
    /// turn is over. A finished turn's clock is dropped with its `done` hold, and a failure's stays
    /// as long as the face says `blocked`.
    public func turnClock(for botID: BotID) -> TurnClock? {
        let state = state(for: botID)
        guard let started = state.runStartedAt else { return nil }
        return TurnClock(startedAt: started, endedAt: state.runEndedAt)
    }

    // MARK: - Writing

    /// Set the run's lifecycle directly. `failed` is the one status no event carries, so a caller
    /// that learns a turn failed (an RPC error attributed to the run) says so here.
    ///
    /// A working status is a turn starting, which is what clears `blocked` and the finished hold.
    public mutating func setStatus(_ status: String?, for botID: BotID) {
        var state = states[botID] ?? State()
        state.status = status
        if BotAvatarActivity.isWorking(status: status) {
            state.blocked = false
            state.finishedAt = nil
            beginRunIfNeeded(&state)
        }
        states[botID] = state
    }

    /// The client's own `isStreaming`, which is the run lifecycle it actually has.
    ///
    /// A turn that stops streaming is `completed`, and a turn that starts is `running` — unless it
    /// is paused on the user, which outranks both (a request answered does not make the run working
    /// again, and clearing that flag is `setWaitingOnUser(false)`'s job).
    public mutating func setStreaming(_ streaming: Bool, for botID: BotID) {
        var state = states[botID] ?? State()
        if streaming {
            if !BotAvatarActivity.isWorking(status: state.status) { state.status = "running" }
            // `blocked` is *not* cleared here: the model re-asserts `isStreaming` on every event,
            // including the one that just failed, so a clear here would wash a failure away in the
            // same breath. The next turn's own work (`setComposing`, `toolStarted`) clears it.
            state.finishedAt = nil
            beginRunIfNeeded(&state)
        } else if BotAvatarActivity.isWorking(status: state.status) {
            state.status = "completed"
            state.openCalls = []
            state.composing = false
            state.thinking = false
            // The reply landed. `done` is drawn from this instant for `doneHold` seconds.
            state.finishedAt = clock()
            endRunIfOpen(&state)
        }
        states[botID] = state
    }

    /// A run paused on the user: an approval, a clarify, a takeover.
    public mutating func setWaitingOnUser(_ waiting: Bool, for botID: BotID) {
        var state = states[botID] ?? State()
        state.waitingOnUser = waiting
        if waiting, !BotAvatarActivity.isWorking(status: state.status), state.status != "failed" {
            // A question cannot be asked by a run that is not happening; a host that reports the
            // request without a status still has a run in flight behind it.
            state.status = "running"
        }
        if waiting {
            // Asking the user is the bot being alive, so the previous turn's held `done` or a stale
            // error cannot outrank the question.
            state.blocked = false
            state.finishedAt = nil
            beginRunIfNeeded(&state)
        }
        states[botID] = state
    }

    /// Helper work — a background run must never leak into the chat as a busy face.
    public mutating func setBackground(_ background: Bool, for botID: BotID) {
        var state = states[botID] ?? State()
        state.background = background
        states[botID] = state
    }

    /// The model started telling the user what it is doing (`message.delta`, `message.interim`).
    public mutating func setComposing(_ composing: Bool, for botID: BotID) {
        var state = states[botID] ?? State()
        state.composing = composing
        if composing {
            state.thinking = false
            state.blocked = false
            state.finishedAt = nil
            start(botID: botID, state: &state)
        }
        states[botID] = state
    }

    /// A tool call began. While one is out the bot is no longer typing, but it may still be
    /// thinking: `thinking` is left alone so the face can fall back to it when the tool returns.
    ///
    /// It is also the next turn's first work, so it clears a previous failure from the face.
    public mutating func toolStarted(botID: BotID, name: String, callID: String) {
        var state = states[botID] ?? State()
        state.composing = false
        // A tool call is a turn happening; a previous failure or finished hold is over.
        state.blocked = false
        state.finishedAt = nil
        if !callID.isEmpty, let index = state.openCalls.firstIndex(where: { $0.callID == callID }) {
            // A replayed `tool.start` for a call already running: keep the first entry, refresh the
            // name (the host may have resolved one it did not have at the first event).
            if !name.isEmpty { state.openCalls[index].name = name }
        } else {
            state.openCalls.append(OpenCall(callID: callID, name: name))
        }
        start(botID: botID, state: &state)
        states[botID] = state
    }

    /// A tool reported progress. It carries no state change of its own — the call is still out —
    /// but it is proof the run is alive, so an unknown bot is marked running.
    public mutating func toolProgressed(botID: BotID, callID: String) {
        _ = callID   // the call is still the one that is out; progress carries no new state
        var state = states[botID] ?? State()
        start(botID: botID, state: &state)
        states[botID] = state
    }

    /// A tool finished. It leaves the in-flight set, so the face falls back to thinking or working
    /// rather than staying on the tool that is already done.
    ///
    /// `ok == false` is deliberately *not* `error`: the reference's error is a failed **run**, and a
    /// tool that failed is a tool the model is about to work around. The face turns back to
    /// thinking, which is the truth.
    public mutating func toolCompleted(botID: BotID, name: String?, callID: String, ok: Bool) {
        var state = states[botID] ?? State()
        if let index = state.openCalls.firstIndex(where: { $0.callID == callID }) {
            state.openCalls.remove(at: index)
        } else if let name, !name.isEmpty,
                  let index = state.openCalls.lastIndex(where: { $0.name == name }) {
            // A completion whose start this client never saw (a replay, or a tool that began before
            // the socket reattached) still closes a call of the same name.
            state.openCalls.remove(at: index)
        }
        start(botID: botID, state: &state)
        states[botID] = state
    }

    /// Reasoning arrived (`thinking.delta`). The decoder drops the empty heartbeat, so reaching here
    /// at all means the model deliberated.
    public mutating func thinking(botID: BotID) {
        var state = states[botID] ?? State()
        state.thinking = true
        start(botID: botID, state: &state)
        states[botID] = state
    }

    /// The turn settled (`message.complete`): no tools, no composing, no reasoning, no requests.
    public mutating func settled(botID: BotID) {
        var state = states[botID] ?? State()
        state.status = "completed"
        state.openCalls = []
        state.composing = false
        state.thinking = false
        state.waitingOnUser = false
        state.finishedAt = clock()
        endRunIfOpen(&state)
        states[botID] = state
    }

    /// A host error for this bot. The turn is over and the face is `blocked` until the next one
    /// starts: this outranks a request, a tool still listed as running and a held `done`.
    ///
    /// `status` is left alone deliberately. The error names a session, not a run, so there is no
    /// honest lifecycle to write into it — the flag is what the face reads, and `setStreaming(true)`
    /// or the next turn's first event clears it.
    public mutating func hostFailed(botID: BotID) {
        var state = states[botID] ?? State()
        state.blocked = true
        state.finishedAt = nil
        // The work stopped, so no pose of it may stay on the face.
        state.openCalls = []
        state.composing = false
        state.thinking = false
        endRunIfOpen(&state)
        states[botID] = state
    }

    /// The turn never reached the host: take it back off the face without a `done` hold.
    ///
    /// A send that failed locally set the face busy before the request left. Calling
    /// `setStreaming(false)` there would print `Done (00:00:00)` for four seconds over a message
    /// that was never sent; the run did not happen, so nothing about it may be drawn.
    public mutating func abandonRun(for botID: BotID) {
        guard var state = states[botID] else { return }
        state.status = nil
        state.finishedAt = nil
        state.runStartedAt = nil
        state.runEndedAt = nil
        states[botID] = state
    }

    /// The hold is over: stop drawing `done` and let the face fall back to `idle`.
    ///
    /// Called by the app after `doneHold`, so the face actually changes without another host event.
    /// A turn that began in the meantime cleared `finishedAt` already, and this is a no-op for it.
    /// The run's clock goes with the word: nothing draws a duration over an idle face.
    public mutating func expireDone(for botID: BotID) {
        guard var state = states[botID], state.finishedAt != nil else { return }
        state.finishedAt = nil
        state.runStartedAt = nil
        state.runEndedAt = nil
        states[botID] = state
    }

    /// Take the host's own start instant for the running turn.
    ///
    /// A reconnect, a foreground return or a resume mid-turn means the client never saw the turn
    /// begin; the host's `GET /v1/bots/{bot}/turn` says when it did (`started_at`), so the clock
    /// beside the state word measures the whole turn rather than the time since the app reattached.
    /// Only a live turn may be anchored, and only forward: an answer that predates what this client
    /// has already timed is ignored.
    public mutating func anchorRun(botID: BotID, startedAt: Date) {
        var state = states[botID] ?? State()
        guard state.runEndedAt == nil else { return }
        if let known = state.runStartedAt, known <= startedAt { return }
        state.runStartedAt = startedAt
        states[botID] = state
    }

    /// Forget one bot (deleted, or its conversation was reset).
    public mutating func reset(_ botID: BotID) {
        states.removeValue(forKey: botID)
    }

    /// Forget everything — a host change, or a disconnect that makes every face's state a guess.
    public mutating func resetAll() {
        states.removeAll()
    }

    // MARK: - Events

    /// Reduce one gateway event, for this bot.
    ///
    /// The four event families the face is derived from, in one place, so the two shells do not each
    /// keep their own `switch`. A caller with no bot for the event (a session it has never mapped)
    /// passes `nil` and nothing changes, which is the honest answer: an event attributed to the
    /// wrong bot is a wrong face.
    public mutating func apply(_ event: ClientEvent, bot botID: BotID?) {
        guard let botID else { return }
        switch event {
        case .toolStart(_, let name, let callID, _):
            toolStarted(botID: botID, name: name, callID: callID)
        case .toolProgress(_, let callID, _):
            toolProgressed(botID: botID, callID: callID)
        case .toolComplete(_, let name, let callID, _, let ok, _):
            toolCompleted(botID: botID, name: name, callID: callID, ok: ok)
        case .thinkingDelta(_, let text):
            // The empty heartbeat never reaches the app (the decoder drops it), but a caller that
            // synthesises one must not make the face think.
            if !text.isEmpty { thinking(botID: botID) }
        case .messageDelta, .interimMessage:
            setComposing(true, for: botID)
        case .messageComplete:
            settled(botID: botID)
        case .request:
            setWaitingOnUser(true, for: botID)
        case .requestCancelled:
            // Only the *last* request matters: a cancelled one does not mean the rest are answered,
            // so the caller clears the flag when its own request list empties.
            break
        case .error:
            // The host said this bot's session failed: the turn is over and the face is `blocked`
            // until the next one starts. This is the run's failure, not the transport's — the
            // caller only hands it here when the error names this bot's own session.
            hostFailed(botID: botID)
        case .ready, .state, .contextUsage, .turnUsage, .sessionUpdated, .reactionUpdated,
             .botMessage, .unknown:
            // A transport state is not a bot's state, and a reaction is somebody's emoji rather
            // than work in flight. A usage frame arrives with the completion it belongs to.
            break
        }
    }

    // MARK: - Plumb

    /// The status `BotAvatarActivity.from` should see: a failure outranks a request, which outranks
    /// the lifecycle, exactly as the reference orders them.
    private func status(of state: State) -> String? {
        if state.status == "failed" { return "failed" }
        if state.waitingOnUser { return "waiting_input" }
        return state.status
    }

    /// A bot receiving any event is a bot with a run in flight, even if this client never saw the
    /// turn begin (a resumed session, a replay after a reconnect).
    private func start(botID: BotID, state: inout State) {
        if !BotAvatarActivity.isWorking(status: state.status), state.status != "failed" {
            state.status = "running"
        }
        beginRunIfNeeded(&state)
    }

    // MARK: - The run's clock

    /// Open the clock at the first work of a turn, and leave it alone for every state of that turn.
    ///
    /// The state the face shows changes several times in one turn (`working` → `writing` → a tool),
    /// and the duration must not restart at each of them. A previous run's clock is closed
    /// (`runEndedAt`) when its turn ends, so finding one closed — or none at all — is exactly "this
    /// event is the next turn's first work".
    private func beginRunIfNeeded(_ state: inout State) {
        guard state.runStartedAt == nil || state.runEndedAt != nil else { return }
        state.runStartedAt = clock()
        state.runEndedAt = nil
    }

    /// Close the clock — first close wins, so a settled turn's length cannot be overwritten by a
    /// later duplicate frame.
    private func endRunIfOpen(_ state: inout State) {
        guard state.runStartedAt != nil, state.runEndedAt == nil else { return }
        state.runEndedAt = clock()
    }
}

/// One turn's clock: when it began, and when it ended (`nil` while it is still going).
///
/// A value, not a timer: the start and the end are facts the tracker already keeps, and each surface
/// samples `elapsed(at:)` with the instant its own one-second view publishes. That is what lets a
/// roster row, the chat's status row and the host's own `started_at` agree without any of them
/// running a clock of its own.
public struct TurnClock: Equatable, Sendable {
    public let startedAt: Date
    /// `nil` while the turn is running; frozen at the end so the length stops changing.
    public let endedAt: Date?

    public init(startedAt: Date, endedAt: Date? = nil) {
        self.startedAt = startedAt
        self.endedAt = endedAt
    }

    /// Seconds since the turn began — frozen once it is over, and never negative, so a device clock
    /// that steps backwards cannot print a duration pointing the wrong way.
    public func elapsed(at now: Date) -> TimeInterval {
        max(0, (endedAt ?? now).timeIntervalSince(startedAt))
    }

    /// `HH:MM:SS`, hours always present.
    ///
    /// Hours are not dropped under the hour: a turn can run for one, and a format that grew a field
    /// at 60 minutes would make two rows impossible to compare at a glance.
    public static func stamp(_ seconds: TimeInterval) -> String {
        let whole = Int(seconds.rounded(.down))
        // Padded by hand rather than through `String(format:)`: a `%d` and a Swift `Int` are two
        // widths on a 64-bit platform, and this number is too cheap to be worth that argument.
        func two(_ value: Int) -> String { value < 10 ? "0\(value)" : "\(value)" }
        return "\(two(whole / 3600)):\(two((whole / 60) % 60)):\(two(whole % 60))"
    }

    /// The form a surface draws at `now`.
    public func stamp(at now: Date) -> String { Self.stamp(elapsed(at: now)) }
}
