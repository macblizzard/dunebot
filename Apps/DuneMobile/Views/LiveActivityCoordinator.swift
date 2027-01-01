import Foundation
import Combine
import DuneKit
import DuneAppKit
import DuneUI

#if os(iOS) && canImport(ActivityKit)
import ActivityKit

/// Keeps the Live Activity honest across asynchronous ActivityKit calls and process restarts.
///
/// A turn gets its own card and that card is **ended with its terminal result** using
/// `.default` dismissal: iOS keeps the completed Lock Screen card for its own bounded period
/// (subject to the owner/system removing it). A completed card is never repurposed for a newer
/// turn and never swept away at launch. While a turn is running, progress snapshots are coalesced
/// to the latest state; terminal/approval transitions bypass the debounce and are fenced so a late
/// progress write can never overwrite a terminal result.
@MainActor
final class LiveActivityCoordinator: ObservableObject {

    /// Mirrors whether a working card is currently on screen (retained completed cards are not
    /// represented by this handle).
    @Published private(set) var isShowing = false

    /// How long an active card may go without an update before the system marks it stale. A lost
    /// connection must not look like a live turn for hours; the widget says updates are unavailable
    /// instead of claiming the bot is still working.
    static let staleAfter: TimeInterval = 2 * 60

    /// Progress coalescing interval. Token/tool publishers are frequent; only the latest snapshot
    /// within this window is sent, while terminal state is sent immediately.
    private static let progressCoalesceNanoseconds: UInt64 = 650_000_000

    private weak var model: AppModel?
    private var cancellables: Set<AnyCancellable> = []

    private var startedAt: Date?
    private var replyTail: String = ""
    private static let replyTailLimit = 1200

    private var lastStep: String = ""
    private var lastPhase: DuneTurnAttributes.ContentState.Phase = .working
    private var lastState: String = ""
    private var lastRequest: String = ""
    private var lastTaskStep: Int?
    private var lastTaskTotal: Int?
    private var trail = DuneStepTrail()
    private var lastRecent: [String] = []
    private var lastSteps: Int = 0
    private var lastDesiredState: DuneTurnAttributes.ContentState?
    private var lastSentState: DuneTurnAttributes.ContentState?

    private var logged: Set<String> = []

    /// The working card this process is driving. A terminal card is ended and this is cleared.
    private var activity: Activity<DuneTurnAttributes>?
    /// Immutable identity of the turn this card represents; late updates from an older turn are refused.
    private var representedTurnID: UUID?
    private var representedBotID: BotID?
    /// Set as soon as a terminal event is accepted for a turn; rejects any later progress write.
    private var terminalTurnID: UUID?
    /// Terminal content held when completion races ahead of `Activity.request` returning.
    private var pendingTerminal: ActivityContent<DuneTurnAttributes.ContentState>?
    private var pendingTerminalTurnID: UUID?
    private var requestInFlight = false
    private var progressTask: Task<Void, Never>?
    private var stateTasks: [Task<Void, Never>] = []

    /// Serialises start/update/end/retire so an old progress write cannot overwrite a terminal end.
    private var mutationChain: Task<Void, Never>?
    private var faces: (BotID) -> (avatar: BotAvatarDocument?, classic: BotFaceChoice?) = { _ in (nil, nil) }
    private var retirement: Task<Void, Never>?

    init() {}

    // MARK: Lifecycle

    func attach(to model: AppModel,
                faces: @escaping (BotID) -> (avatar: BotAvatarDocument?, classic: BotFaceChoice?)) {
        guard self.model !== model else { return }
        detach()
        self.model = model
        self.faces = faces

        // Reconcile cards left by a previous process: active leftovers become honest interrupted
        // results; completed cards stay exactly where the owner can still read them.
        retireLeftovers()

        model.$liveActivityTurn
            .removeDuplicates()
            .sink { [weak self] turn in
                guard let self, let turn else { return }
                self.begin(turn: turn)
            }
            .store(in: &cancellables)

        model.$completedLiveActivityTurn
            .compactMap { $0 }
            .sink { [weak self] done in
                guard let self else { return }
                self.finish(done)
            }
            .store(in: &cancellables)

        // The reply snippet must be copied while it streams: completion may arrive after the
        // model clears its live buffer. Final persisted text (when present on CompletedLiveTurn)
        // wins over this tail.
        model.liveTurn.$streamingText
            .removeDuplicates()
            .sink { [weak self] text in
                guard let self else { return }
                let tail = String(text.suffix(Self.replyTailLimit))
                if !tail.isEmpty { self.replyTail = tail }
            }
            .store(in: &cancellables)

        Publishers.CombineLatest4(model.liveToolStore.settledChanges,
                                  model.liveTurn.$streamingText,
                                  model.liveTurn.$reasoningText,
                                  model.botActivityStore.trackerChanges)
            .sink { [weak self] _, _, _, _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)

        model.$pendingRequests
            .map(\.count)
            .removeDuplicates()
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)

        model.$transcript
            .sink { [weak self] _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)

        model.$showToolCalls
            .removeDuplicates()
            .sink { [weak self] _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)
    }

    /// Stop observing without taking down any card the owner may still be reading.
    func detach() {
        cancellables.removeAll()
        progressTask?.cancel()
        progressTask = nil
        for task in stateTasks { task.cancel() }
        stateTasks.removeAll()
        model = nil
        faces = { _ in (nil, nil) }
        retireLeftovers()
    }

    /// Reconcile cards left by an earlier process. Completed (`done`) cards are preserved; an
    /// active card whose turn cannot be followed is ended honestly as `interrupted` with default
    /// dismissal so the owner sees what happened instead of a forever-working card.
    func retireLeftovers() {
        startedAt = nil
        replyTail = ""
        lastStep = ""
        lastRequest = ""
        lastTaskStep = nil
        lastTaskTotal = nil
        trail = DuneStepTrail()
        lastRecent = []
        lastSteps = 0
        lastDesiredState = nil
        lastSentState = nil
        activity = nil
        representedTurnID = nil
        representedBotID = nil
        terminalTurnID = nil
        pendingTerminal = nil
        pendingTerminalTurnID = nil
        requestInFlight = false
        isShowing = false
        let leftovers = Activity<DuneTurnAttributes>.activities.filter { leftover in
            let phase = leftover.content.state.phase
            return phase != .done && (leftover.activityState == .active || leftover.activityState == .stale)
        }
        guard !leftovers.isEmpty else {
            retirement = nil
            return
        }
        let now = Date()
        let content = ActivityContent(state: DuneTurnAttributes.ContentState(
            phase: .done,
            startedAt: now,
            finishedAt: now,
            step: Self.doneWords,
            botState: BotAvatarActivity.done.rawValue,
            terminalOutcome: LiveTurnOutcome.interrupted.rawValue), staleDate: nil)
        retirement = Task {
            for leftover in leftovers {
                await leftover.end(content, dismissalPolicy: .default)
            }
        }
    }

    /// Serialise every ActivityKit mutation (retire, request, update, end) on one chain.
    private func enqueue(_ operation: @escaping @MainActor () async -> Void) {
        let previous = mutationChain
        mutationChain = Task { @MainActor in
            await previous?.value
            await operation()
        }
    }

    /// Hand a progress state to a card, once any pending work has landed. The turn identity fence
    /// plus the terminal fence ensure queued stale work cannot overwrite a newer/terminal state.
    private func push(_ content: ActivityContent<DuneTurnAttributes.ContentState>,
                      to card: Activity<DuneTurnAttributes>) {
        guard let turn = representedTurnID else { return }
        let id = card.id
        enqueue { [weak self] in
            guard let self else { return }
            guard self.representedTurnID == turn, self.activity?.id == id else { return }
            guard self.terminalTurnID != turn else { return }
            guard self.lastSentState != content.state else { return }
            guard card.activityState == .active || card.activityState == .stale else { return }
            self.lastSentState = content.state
            await card.update(content)
        }
    }

    // MARK: Turn transitions

    private func begin(turn: LiveTurnActivity) {
        if representedTurnID == turn.id, activity != nil || requestInFlight { return }
        // A previous *working* card is superseded: end it honestly as interrupted, never as a
        // successful completion. Completed cards already ended are untouched and retained by iOS.
        if let old = activity, representedTurnID != turn.id {
            let oldState = DuneTurnAttributes.ContentState(phase: .done,
                                                           startedAt: startedAt ?? turn.startedAt,
                                                           finishedAt: Date(),
                                                           step: Self.doneWords,
                                                           botState: BotAvatarActivity.done.rawValue,
                                                           terminalOutcome: LiveTurnOutcome.interrupted.rawValue)
            let oldContent = ActivityContent(state: oldState, staleDate: nil)
            let oldID = old.id
            activity = nil
            enqueue { [weak self] in
                guard let self, self.activity?.id != oldID else { return }
                await old.end(oldContent, dismissalPolicy: .default)
            }
        }
        progressTask?.cancel()
        progressTask = nil
        representedTurnID = turn.id
        representedBotID = turn.botID
        terminalTurnID = nil
        pendingTerminal = nil
        pendingTerminalTurnID = nil
        lastDesiredState = nil
        lastSentState = nil
        let now = turn.startedAt
        let name = model?.bots.first(where: { $0.id == turn.botID })?.displayName
            ?? model?.selectedBot?.displayName ?? DuneTurnAttributes.fallbackName
        let startPhase = currentPhase()
        trail = DuneStepTrail()
        if startPhase == .working { trail.follow(runningStepWords()) }
        let startStep = normalisedStep(for: startPhase)
        let request = requestPreview()
        let progress = taskProgress()

        guard #available(iOS 16.2, *) else {
            note("no card: Live Activities need iOS 16.2 or later")
            return
        }
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            note("no card: Live Activities are turned off for Dunebot in Settings")
            return
        }

        let state = DuneTurnAttributes.ContentState(phase: startPhase,
                                                      startedAt: now,
                                                      requestSnippet: request,
                                                      taskStep: progress?.step,
                                                      taskTotal: progress?.total,
                                                      step: startStep,
                                                      recent: trail.recent,
                                                      steps: trail.steps,
                                                      botState: botStateLine(for: turn.botID),
                                                      face: face(for: turn.botID))
        let content = ActivityContent(state: state,
                                      staleDate: Date().addingTimeInterval(Self.staleAfter))

        startedAt = now
        replyTail = ""
        lastStep = startStep
        lastPhase = startPhase
        lastState = state.botState
        lastRequest = state.requestSnippet
        lastTaskStep = progress?.step
        lastTaskTotal = progress?.total
        lastRecent = trail.recent
        lastSteps = trail.steps
        lastDesiredState = state

        activity = nil
        let pending = retirement
        let attributes = DuneTurnAttributes(botName: name,
                                            face: face(for: turn.botID),
                                            hostID: model?.hostName,
                                            botID: turn.botID,
                                            sessionID: turn.sessionID,
                                            turnID: turn.id.uuidString)
        requestInFlight = true
        enqueue { [weak self] in
            await pending?.value
            guard let self else { return }
            guard self.representedTurnID == turn.id || self.pendingTerminalTurnID == turn.id else {
                self.requestInFlight = false
                return
            }
            do {
                let requested = try Activity.request(attributes: attributes, content: content, pushType: nil)
                self.requestInFlight = false
                if let terminal = self.pendingTerminal, self.pendingTerminalTurnID == turn.id {
                    self.pendingTerminal = nil
                    self.pendingTerminalTurnID = nil
                    await requested.end(terminal, dismissalPolicy: .default)
                    if self.representedTurnID == turn.id {
                        self.representedTurnID = nil
                        self.representedBotID = nil
                        self.startedAt = nil
                        self.isShowing = false
                    }
                    return
                }
                guard self.representedTurnID == turn.id else {
                    let interrupted = ActivityContent(state: DuneTurnAttributes.ContentState(
                        phase: .done, startedAt: turn.startedAt, finishedAt: Date(),
                        step: Self.doneWords, botState: BotAvatarActivity.done.rawValue,
                        terminalOutcome: LiveTurnOutcome.interrupted.rawValue), staleDate: nil)
                    await requested.end(interrupted, dismissalPolicy: .default)
                    return
                }
                self.activity = requested
                self.isShowing = true
                self.observe(requested, turnID: turn.id)
                if let desired = self.lastDesiredState, desired != state {
                    self.lastSentState = state
                    await requested.update(ActivityContent(state: desired,
                                                           staleDate: Date().addingTimeInterval(Self.staleAfter)))
                }
            } catch {
                self.requestInFlight = false
                self.note("no card: the system refused the request (\\(error.localizedDescription))")
                if self.representedTurnID == turn.id {
                    self.representedTurnID = nil
                    self.representedBotID = nil
                    self.isShowing = false
                }
            }
        }
    }

    /// Observe system/owner dismissal so a swiped-away card is not treated as still showing.
    private func observe(_ card: Activity<DuneTurnAttributes>, turnID: UUID) {
        let task = Task { [weak self] in
            for await state in card.activityStateUpdates {
                if state == .dismissed || state == .ended {
                    await MainActor.run {
                        guard let self else { return }
                        if self.activity?.id == card.id, self.representedTurnID == turnID {
                            self.activity = nil
                            self.isShowing = false
                            self.requestInFlight = false
                        }
                    }
                    break
                }
            }
        }
        stateTasks.append(task)
    }

    /// The turn reached an authoritative terminal state. End the card with its final content and
    /// `.default` dismissal (Lock Screen retention); if the asynchronous `Activity.request` has not
    /// returned yet, retain the terminal content and end the requested card the moment it does.
    private func finish(_ done: CompletedLiveTurn) {
        guard done.id == representedTurnID else { return }
        let started = startedAt ?? done.endedAt
        let progress = taskProgress()
        trail.follow(nil)
        let settled = trail.settled()
        let finalSnippet = replySnippet(for: done)
        let state = DuneTurnAttributes.ContentState(
            phase: .done,
            startedAt: started,
            finishedAt: done.endedAt,
            replySnippet: finalSnippet,
            requestSnippet: lastRequest,
            taskStep: progress?.step,
            taskTotal: progress?.total,
            step: Self.doneWords,
            recent: settled.recent,
            steps: settled.steps,
            botState: BotAvatarActivity.done.rawValue,
            face: face(for: done.botID),
            terminalOutcome: done.outcome.rawValue
        )
        let content = ActivityContent(state: state, staleDate: nil)
        terminalTurnID = done.id
        progressTask?.cancel()
        progressTask = nil
        lastDesiredState = nil
        self.lastState = state.botState
        guard let card = activity else {
            pendingTerminal = content
            pendingTerminalTurnID = done.id
            if !requestInFlight {
                // No request is pending (Live Activities disabled/unavailable): clear local state.
                pendingTerminal = nil
                pendingTerminalTurnID = nil
                representedTurnID = nil
                representedBotID = nil
                startedAt = nil
                isShowing = false
            }
            return
        }
        let id = card.id
        self.activity = nil
        representedTurnID = nil
        representedBotID = nil
        self.startedAt = nil
        replyTail = ""
        lastStep = ""
        lastRequest = ""
        lastTaskStep = nil
        lastTaskTotal = nil
        trail = DuneStepTrail()
        lastRecent = []
        lastSteps = 0
        lastSentState = nil
        isShowing = false
        enqueue { [weak self] in
            // Never end a newer card: only the activity id captured for this terminal turn.
            guard let self, self.activity?.id != id else { return }
            await card.end(content, dismissalPolicy: .default)
        }
    }

    static var doneWords: String { DuneTurnAttributes.ContentState.word(.done) }

    // MARK: What the bot is doing

    private func stepLine() -> String {
        guard let model else { return "" }
        let activity = model.selectedBotID.map { model.activity(forBot: $0) } ?? .working
        if activity == .blocked { return activity.label }
        if model.hasPendingRequests { return BotAvatarActivity.waiting.label }
        if let tool = model.liveTools.last(where: { $0.isRunning }) {
            return DuneStepTrail.running(tool.phrase)
        }
        switch activity {
        case .thinking, .reading, .writing, .running, .searching, .analysing,
             .computer, .waiting, .blocked, .done:
            return activity.label
        case .idle, .working:
            break
        }
        if !model.streamingText.isEmpty { return "Streaming the reply" }
        return BotAvatarActivity.working.label
    }

    private func runningStepWords() -> String? {
        guard let model, currentPhase() == .working else { return nil }
        guard let tool = model.liveTools.last(where: { $0.isRunning }) else { return nil }
        return tool.phrase
    }

    private func normalisedStep(for phase: DuneTurnAttributes.ContentState.Phase) -> String {
        DuneTurnAttributes.ContentState.stepLine(stepLine(), phase: phase)
    }

    private func requestPreview() -> String {
        ""
    }

    private func taskProgress() -> (step: Int, total: Int)? {
        guard let board = model?.taskBoard, board.counts.total > 0 else { return nil }
        let total = board.counts.total
        let live = board.items.filter { $0.status != .cancelled }
        if let index = live.firstIndex(where: { $0.status == .inProgress }) {
            return (min(index + 1, total), total)
        }
        if let index = live.firstIndex(where: { $0.status == .pending }) {
            return (min(index + 1, total), total)
        }
        guard board.counts.done > 0 else { return nil }
        return (min(board.counts.done, total), total)
    }

    private func currentPhase() -> DuneTurnAttributes.ContentState.Phase {
        guard let model else { return .working }
        return model.hasPendingRequests ? .needsYou : .working
    }

    private func botStateLine(for botID: String? = nil) -> String {
        guard let model, let id = botID ?? model.selectedBotID else { return "" }
        return model.activity(forBot: id).rawValue
    }

    private func face(for botID: String? = nil) -> DuneTurnAttributes.Face? {
        guard let id = botID ?? model?.selectedBotID else { return nil }
        let stored = faces(id)
        let classic = stored.classic.map { BotAvatarIdentity.resolve(identity: id, explicitColor: $0.raw) }
        let classicColor = classic?.isImage == false ? classic?.color.hex : nil
        let classicShape = classic?.isImage == false ? classic?.shapeIndex : nil
        guard stored.avatar != nil || classicColor != nil else { return nil }
        return DuneTurnAttributes.Face(definition: stored.avatar?.definitionJSON(),
                                       color: stored.avatar?.color,
                                       material: stored.avatar?.material.rawValue,
                                       classicColor: classicColor,
                                       classicShape: classicShape)
    }

    /// Coalesced progress: compute the latest snapshot, skip unchanged states, debounce rapid
    /// publishers, and hand only the latest snapshot to the serialised mutation chain.
    private func progress() {
        guard let startedAt, let turn = representedTurnID,
              terminalTurnID != turn,
              model?.liveActivityTurn?.id == turn else { return }
        let phase = currentPhase()
        if phase == .working {
            trail.follow(runningStepWords())
        } else {
            trail.follow(nil)
        }
        let step = normalisedStep(for: phase)
        let state = botStateLine(for: representedBotID)
        let request = requestPreview()
        let progress = taskProgress()
        let newState = DuneTurnAttributes.ContentState(phase: phase,
                                                        startedAt: startedAt,
                                                        requestSnippet: request,
                                                        taskStep: progress?.step,
                                                        taskTotal: progress?.total,
                                                        step: step,
                                                        recent: trail.recent,
                                                        steps: trail.steps,
                                                        botState: state,
                                                        face: face(for: representedBotID))
        guard newState != lastDesiredState else { return }
        lastDesiredState = newState
        lastStep = step
        lastPhase = phase
        lastState = state
        lastRequest = request
        lastTaskStep = progress?.step
        lastTaskTotal = progress?.total
        lastRecent = trail.recent
        lastSteps = trail.steps
        guard let activity, terminalTurnID != turn else { return }
        let content = ActivityContent(state: newState,
                                      staleDate: Date().addingTimeInterval(Self.staleAfter))
        progressTask?.cancel()
        progressTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: Self.progressCoalesceNanoseconds)
            guard !Task.isCancelled else { return }
            guard let self, self.activity?.id == activity.id,
                  self.representedTurnID == turn, self.terminalTurnID != turn else { return }
            self.push(content, to: activity)
        }
    }

    // MARK: The snippet

    /// The actual assistant reply for this turn, never a placeholder when real text exists:
    /// terminal event text -> streamed tail -> transcript's last assistant row.
    private func replySnippet(for done: CompletedLiveTurn? = nil) -> String {
        if let text = done?.text?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty {
            return text
        }
        if !replyTail.isEmpty { return replyTail }
        guard let model else { return "" }
        return model.transcript.last(where: { $0.role == .assistant })?.text ?? ""
    }

    private func note(_ reason: String) {
        guard logged.insert(reason).inserted else { return }
        ClientLog.shared.record("Live Activity: \\(reason)", level: .info, category: "live-activity")
    }
}

#else

@MainActor
final class LiveActivityCoordinator: ObservableObject {
    private var logged = false
    init() {}
    func attach(to model: AppModel,
                faces: @escaping (BotID) -> (avatar: BotAvatarDocument?, classic: BotFaceChoice?)
                    = { _ in (nil, nil) }) { noteOnce() }
    func detach() {}
    func retireLeftovers() {}
    var isShowing: Bool { false }
    private func noteOnce() {
        guard !logged else { return }
        logged = true
        ClientLog.shared.record("Live Activity: not available on this platform",
                                level: .info, category: "live-activity")
    }
}

#endif
