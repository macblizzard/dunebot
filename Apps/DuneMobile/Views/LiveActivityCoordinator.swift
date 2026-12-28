import Foundation
import Combine
import DuneKit
import DuneAppKit
// For `BotAvatarDocument`, `BotFaceChoice` and `BotAvatarIdentity`: the card draws the bot's own
// face, and this is where the app's model of a face is flattened into the primitives the activity
// carries. The extension never imports this module — it compiles the drawing in instead (see
// `project.yml`).
import DuneUI

#if os(iOS) && canImport(ActivityKit)
import ActivityKit

/// Keeps the Live Activity honest: one card per turn, from `isStreaming == true` to `isStreaming ==
/// false`, and it stays on screen until the owner takes it away.
///
/// It is an observer, not a participant. `AppModel.isStreaming` is already the app's single answer to
/// "is a turn running" — the same property the transcript spinner and the bot list's pose read — so
/// the card is driven from it rather than from a second set of hooks inside the model. That is why
/// this file needs no edit to `AppModel.swift`: `@Published` is a publisher, and a coordinator the
/// shell owns can subscribe to it. The model does not know the feature exists, which is also why the
/// Mac, a phone with Live Activities switched off, and a build against an SDK without ActivityKit all
/// keep compiling and running.
///
/// **Four behaviours are deliberate and easy to get wrong:**
///
/// * **One activity, reused.** A second turn *updates* the card that is already up — including a
///   card left showing `Done` by the previous turn, which is still on screen (and still updatable)
///   because nothing ended it. `Activity.request` is the last resort: only when the process holds no
///   handle and nothing of this type is on screen.
/// * **Nothing ends it but the owner.** The owner's rule is "it should stay unless I remove them",
///   and `Activity.end(_:dismissalPolicy:)` is the only call that can take a card away — `.immediate`
///   removes it outright, and even `.default` clears the Dynamic Island immediately and keeps only
///   the Lock Screen copy. So there is **no `end` call in this file at all**: a finished turn is an
///   `update` to `.done`, and the card lives until he swipes it away or the system's own ceiling
///   (eight hours) closes in. That is also why `staleAfter` is that ceiling and not thirty minutes:
///   a card that greyed out mid-turn would be the same complaint wearing a hat.
/// * **A leftover is told the truth, not yanked.** Activities outlive the process: quit mid-turn (or
///   crash) and the card is still on the lock screen at the next launch, describing a turn that no
///   longer exists. `attach` *updates* whatever is left of this type to `Done` before adopting the
///   new run — it never ends it, so nothing blinks off his Lock Screen during a launch.
/// * **Silence is explained once.** Every path that cannot show a card records *why* in the client
///   log, once per reason — a phone with the feature turned off must not write 400 identical lines
///   into the log the owner opens to diagnose something else.
@MainActor
final class LiveActivityCoordinator: ObservableObject {

    /// Mirrors whether a card is on screen, for a settings row or a debug overlay. It stays true
    /// after a turn ends, because the finished card is still there.
    @Published private(set) var isShowing = false

    /// How long a card may go without an update before the system greys it out.
    ///
    /// Effectively "never": eight hours is the ceiling the system itself enforces on a Live
    /// Activity, so a card cannot grey out before it is removed anyway. A shorter value would make a
    /// long turn look abandoned — the card greys, the sentence steps back to "Still waiting on" —
    /// which is exactly the behaviour the owner asked to stop.
    static let staleAfter: TimeInterval = 8 * 60 * 60

    /// Weak: `AppEnvironment` owns the model and the shell owns this coordinator, so a strong link
    /// back would only make the teardown order matter.
    private weak var model: AppModel?

    private var cancellables: Set<AnyCancellable> = []

    /// When the current turn started, kept so the `.done` update can still say how long it ran.
    private var startedAt: Date?

    /// The tail of what the bot is saying, kept while it streams.
    ///
    /// `finish` runs when `isStreaming` flips back, and by then the model has already emptied
    /// `streamingText` — the live bubble is what clears it. So the words are read as they arrive and
    /// the tail is held here; the card's own cap is 120 characters, and this keeps the few hundred
    /// before it, so the snippet is cut from real text and not from a sentence that starts mid-word
    /// because the stream was joined late.
    private var replyTail: String = ""

    /// How much of the stream is kept for the snippet. Generous next to the card's 120 characters,
    /// small enough that a long answer is not held a second time in an observer.
    private static let replyTailLimit = 400

    /// The step line the card is currently showing, already normalised the way the state normalises
    /// it. The model publishes tools and tokens as they arrive; this is what stops a token arriving
    /// every 40 ms from becoming an activity update every 40 ms.
    private var lastStep: String = ""
    /// The phase the card is showing, so a turn that stops to ask something is an update even when
    /// the step line is unchanged.
    private var lastPhase: DuneTurnAttributes.ContentState.Phase = .working

    /// The state the card's face is wearing, so a pose that changed under an unchanged step line —
    /// `thinking` to `working` while a tool is out, where the line is still "Running read_file" — is
    /// still an update. Without it the face kept the pose it had when the line last moved.
    private var lastState: String = ""

    /// The owner's request the card is showing, already flattened and capped the way the state
    /// stores it. Kept across `finish` so a completed card still names the message it answered.
    private var lastRequest: String = ""

    /// The board position the card is showing. Nil means no progress line, which is a real answer
    /// for a turn with no `TodoBoard`.
    private var lastTaskStep: Int?
    private var lastTaskTotal: Int?

    /// The live tool-call trail: the call running now, the two before it and how many have run.
    /// Followed on every progress beat; the card stores recent and count on every update.
    private var trail = DuneStepTrail()
    private var lastRecent: [String] = []
    private var lastSteps: Int = 0

    /// Reasons already written to the log, so a per-turn path cannot flood a 400-line ring.
    private var logged: Set<String> = []

    /// The card this process is driving. Cleared as soon as its turn ends; the next turn requests a
    /// fresh card rather than re-pointing a lingering Done card.
    private var activity: Activity<DuneTurnAttributes>?
    /// Immutable identity of the turn this card represents; late updates from an older turn are refused.
    private var representedTurnID: UUID?
    private var representedBotID: BotID?
    /// Serialises start/update/end/retire so an old progress write cannot overwrite a terminal end.
    private var mutationChain: Task<Void, Never>?

    /// Where a bot's stored faces come from, handed over by the shell at `attach`.
    ///
    /// Both families, because a bot wears one of two: a drawn avatar (`BotAvatarDocument`) or the
    /// classic `#RRGGBB::shape_N` face (`BotFaceChoice`). The host's `bot_icons` document may hold no
    /// drawn avatars at all — every bot then wears the classic face — and a card that only knew the
    /// drawn one drew the phase's symbol for every bot on the host.
    ///
    /// The faces live in `AppEnvironment`, which publishes them; the coordinator is a `@StateObject`
    /// in the shell and cannot reach it. A closure rather than the map itself, because a face saved
    /// while a card is up must be the face the *next* card wears without this having to observe
    /// anything — it reads the live map at request time, once per turn.
    private var faces: (BotID) -> (avatar: BotAvatarDocument?, classic: BotFaceChoice?) = { _ in (nil, nil) }

    /// The sweep of anything left on screen by an earlier launch, while it is still in flight.
    private var retirement: Task<Void, Never>?

    init() {}

    // MARK: Lifecycle

    /// Adopt a model's turn state. Idempotent for the same model, and safe to call from `.task` on
    /// the root view: attaching twice must not subscribe twice or start a second card.
    ///
    /// `faces` is the shell's stored avatars, asked per bot at request time — see the property. It is
    /// required rather than defaulted so the one call site has to say where a face comes from.
    func attach(to model: AppModel,
                faces: @escaping (BotID) -> (avatar: BotAvatarDocument?, classic: BotFaceChoice?)) {
        guard self.model !== model else { return }
        detach()
        self.model = model
        self.faces = faces

        // Before subscribing: a card left by a previous launch is retired here, because the
        // subscription's first value is the *current* run and would otherwise be applied on top of
        // a stale card.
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

        // One-card policy: a card represents the turn of the bot it was started for. Switching the
        // selected bot ends that card honestly (removed, not marked Done) — no stale card for A can
        // be kept alive or updated while B is on screen.
        model.$selectedBotID
            .removeDuplicates()
            .sink { [weak self] selected in
                guard let self else { return }
                if let represented = self.representedBotID, selected != represented {
                    self.abandonForSelectionChange()
                }
            }
            .store(in: &cancellables)

        // Second, and after the turn subscription on purpose: the card's snippet is the reply, and
        // the reply only exists in the model while it streams. This is a passive copy — it starts
        // no work, and the sink is one string assignment per publish (the model already coalesces
        // tokens to a 40 ms beat).
        model.liveTurn.$streamingText
            .removeDuplicates()
            .sink { [weak self] text in
                guard let self else { return }
                let tail = String(text.suffix(Self.replyTailLimit))
                if !tail.isEmpty { self.replyTail = tail }
            }
            .store(in: &cancellables)

        // Third: what the bot is *doing*, not only that it is running. A card that says "working"
        // for the whole turn is a card with nothing to say about this one — and one whose input the
        // system never refreshes is how the lock screen came to show a tint and no words. The four
        // sources are mapped to a single line before they are compared, so the step is pushed when
        // it changes (a tool starts, the thinking stream opens, the reply starts streaming) and not
        // once per token.
        Publishers.CombineLatest4(model.liveToolStore.settledChanges,
                                  model.liveTurn.$streamingText,
                                  model.liveTurn.$reasoningText,
                                  model.botActivityStore.trackerChanges)
            .sink { [weak self] _, _, _, _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)

        // Fourth, and separately: a pending request is the one thing that changes the *phase* rather
        // than the step, and Combine's widest arity is already spent above. Count only, so a changed
        // request body is not a card write.
        model.$pendingRequests
            .map(\.count)
            .removeDuplicates()
            // @Published emits before storage changes. Let progress() read the new request list.
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)

        // Fifth: the request line and the task board. Both are read from the transcript, which the
        // four sources above do not publish — a resumed turn's user row, a `todo_list` result and a
        // board that moves while a tool runs all arrive here. `taskBoard` is derived, so the board
        // is never copied into a second mutable state that a reload could leave stale.
        model.$transcript
            .sink { [weak self] _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)

        // A board's live rows are filtered by the tool-call preference, so toggling it can change
        // what the card is allowed to show without any transcript write.
        model.$showToolCalls
            .removeDuplicates()
            .sink { [weak self] _ in
                guard let self else { return }
                self.progress()
            }
            .store(in: &cancellables)
    }

    /// Stop observing. The card is **not** taken down: it is still the owner's to dismiss.
    ///
    /// Called by `attach` when a different model arrives (a re-pair keeps the shell and swaps the
    /// model), where the card on screen describes a turn this process can no longer follow — so it
    /// is retired to `Done` rather than left claiming to work.
    func detach() {
        cancellables.removeAll()
        model = nil
        faces = { _ in (nil, nil) }
        retireLeftovers()
    }

    /// Hand every card of this type on screen a true sentence, and forget our handle on it.
    ///
    /// This replaced the old `endAll()`, which ended each card with `.immediate`. That was the
    /// second half of "it disappears seconds after it appears": a launch, a re-pair or a termination
    /// callback could take a card the owner was still looking at. Nothing here ends anything —
    /// the leftovers are *updated* to a finished state, which is both honest (the turn behind them
    /// is gone) and quiet (the card behaves like any other finished one: it waits for him).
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
        activity = nil
        representedTurnID = nil
        representedBotID = nil
        isShowing = false
        let leftovers = Activity<DuneTurnAttributes>.activities
        let now = Date()
        let state = DuneTurnAttributes.ContentState(phase: .done,
                                                      startedAt: now,
                                                      finishedAt: now,
                                                      step: Self.doneWords,
                                                      botState: BotAvatarActivity.done.rawValue)
        let content = ActivityContent(state: state, staleDate: nil)
        guard !leftovers.isEmpty else {
            retirement = nil
            return
        }
        // Orphaned cards from a previous process/account cannot be followed; end them immediately.
        retirement = Task {
            for leftover in leftovers {
                await leftover.end(content, dismissalPolicy: .immediate)
            }
        }
    }

    /// End the represented card because the owner moved to another bot. This is a removal, not a
    /// claimed completion: final content stays in the working vocabulary and dismissal is immediate.
    private func abandonForSelectionChange() {
        guard let card = activity else {
            representedTurnID = nil
            representedBotID = nil
            isShowing = false
            return
        }
        let started = startedAt ?? Date()
        let state = DuneTurnAttributes.ContentState(phase: .working,
                                                      startedAt: started,
                                                      step: "No longer tracking this turn",
                                                      botState: BotAvatarActivity.idle.rawValue)
        let content = ActivityContent(state: state, staleDate: nil)
        activity = nil
        representedTurnID = nil
        representedBotID = nil
        startedAt = nil
        replyTail = ""
        lastStep = ""
        lastRequest = ""
        lastTaskStep = nil
        lastTaskTotal = nil
        trail = DuneStepTrail()
        lastRecent = []
        lastSteps = 0
        isShowing = false
        enqueue { await card.end(content, dismissalPolicy: .immediate) }
    }

    /// Serialise every ActivityKit mutation (retire, update, end) on one chain.
    private func enqueue(_ operation: @escaping @MainActor () async -> Void) {
        let previous = mutationChain
        mutationChain = Task { @MainActor in
            await previous?.value
            await operation()
        }
    }

    /// Hand a state to a card, once any sweep from this launch has landed.
    ///
    /// Every transition goes through here rather than calling `update` at the call site: the sweep
    /// at `attach` is asynchronous, and two updates racing on the same activity is how a card shows
    /// the wrong phase.
    private func push(_ content: ActivityContent<DuneTurnAttributes.ContentState>,
                      to card: Activity<DuneTurnAttributes>) {
        guard let turn = representedTurnID else { return }
        let id = card.id
        enqueue { [weak self] in
            guard let self else { return }
            // A newer turn or a terminal end owns the card now; a stale progress write is dropped.
            guard self.representedTurnID == turn, self.activity?.id == id else { return }
            guard card.activityState == .active || card.activityState == .stale else { return }
            await card.update(content)
        }
    }

    // MARK: Turn transitions

    /// A turn just began (or a second one began on top of a showing card).
    ///
    /// A run that is already in flight when the coordinator attaches starts its timer now rather
    /// than at the moment the owner actually sent the message: `AppModel` publishes that a turn is
    /// running, not when it started, and a card counting from a second ago is better than a card
    /// counting from zero.
    private func begin(turn: LiveTurnActivity) {
        // Idempotent for duplicate attach/start notifications of the same turn.
        guard representedTurnID != turn.id || activity == nil else { return }
        if let old = activity, representedTurnID != turn.id {
            let now = Date()
            let oldState = DuneTurnAttributes.ContentState(phase: .done, startedAt: now,
                                                           finishedAt: now, step: Self.doneWords,
                                                           botState: BotAvatarActivity.done.rawValue)
            let oldContent = ActivityContent(state: oldState, staleDate: nil)
            activity = nil
            enqueue { await old.end(oldContent, dismissalPolicy: .immediate) }
        }
        representedTurnID = turn.id
        representedBotID = turn.botID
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

        // A card the owner swiped away is not a card to update; request a fresh card for this turn.
        // The request itself waits behind any retire sweep so an old card cannot land after it.
        activity = nil
        let pending = retirement
        let attributes = DuneTurnAttributes(botName: name, face: face(for: turn.botID))
        enqueue { [weak self] in
            await pending?.value
            guard let self, self.representedTurnID == turn.id, self.activity == nil else { return }
            do {
                let requested = try Activity.request(attributes: attributes, content: content, pushType: nil)
                self.activity = requested
                self.isShowing = true
            } catch {
                self.note("no card: the system refused the request (\(error.localizedDescription))")
                self.representedTurnID = nil
                self.representedBotID = nil
                self.isShowing = false
            }
        }
    }

    /// The reply landed — or the run was cancelled. Either way the turn is over; the card is not.
    ///
    /// The finished card says `Done` and then, when there is one, the reply's first line: the step
    /// field is the turn's last word, so the end state cannot fall back to a tint with no text even
    /// when the turn produced nothing the coordinator caught.
    ///
    /// **It is updated, not ended.** See the type's doc: `end` is what removes a card from the
    /// island, and the owner wants the island to keep saying `Done` until he takes it away. The
    /// handle is kept so the *next* turn re-points this same card back to `.working`.
    private func finish(_ done: CompletedLiveTurn) {
        guard done.id == representedTurnID else { return }
        guard let activity, let startedAt else {
            representedTurnID = nil
            representedBotID = nil
            isShowing = false
            return
        }
        let progress = taskProgress()
        trail.follow(nil)
        let settled = trail.settled()
        let state = DuneTurnAttributes.ContentState(
            phase: .done,
            startedAt: startedAt,
            finishedAt: done.endedAt,
            replySnippet: replySnippet(),
            requestSnippet: lastRequest,
            taskStep: progress?.step,
            taskTotal: progress?.total,
            step: Self.doneWords,
            recent: settled.recent,
            steps: settled.steps,
            botState: BotAvatarActivity.done.rawValue,
            face: face(for: done.botID)
        )
        let content = ActivityContent(state: state, staleDate: nil)
        let card = activity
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
        lastState = state.botState
        isShowing = false
        enqueue { [weak self] in
            // Never end a newer card: only the activity id captured for this terminal turn.
            guard let self, self.activity?.id != id else { return }
            await card.end(content, dismissalPolicy: .immediate)
        }
    }

    /// The word a finished turn ends on. One word, because the reply's first line is the sentence
    /// underneath it — and because "Replied" claimed a reply that a cancelled turn never had.
    static var doneWords: String { DuneTurnAttributes.ContentState.word(.done) }

    // MARK: What the bot is doing

    /// The card's one-line status, in the app's own vocabulary.
    ///
    /// The words come from the same place every other surface reads them: `BotAvatarActivity.label`
    /// (which delegates to `BotStateWord`), plus the tool that is actually out. `WorkingStatus`
    /// draws kaomoji for the chat, which is right in a bubble and wrong on a lock screen, so this
    /// asks the state for its word instead of inventing a second notion of what a bot is doing —
    /// there is no second vocabulary here any more, only the state's own word.
    ///
    /// A running tool wins over the pose: "Running read_file" is more useful than "Reading", and the
    /// tool's own name is what the transcript will show afterwards.
    private func stepLine() -> String {
        guard let model else { return "" }
        let activity = model.selectedBotID.map { model.activity(forBot: $0) } ?? .working
        // A failed turn outranks everything, including a tool the transcript still lists as running.
        if activity == .blocked { return activity.label }
        // The stop outranks the pose *and* the tool: a bot blocked on an approval is not
        // "Running read_file", it is waiting for him.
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

    /// The running call's own phrase ("running npm test"), the same words the in-chat status
    /// line shows, or nil when no call is running or the bot is waiting on the owner.
    private func runningStepWords() -> String? {
        guard let model, currentPhase() == .working else { return nil }
        guard let tool = model.liveTools.last(where: { $0.isRunning }) else { return nil }
        return tool.phrase
    }

    /// The step as the card will store it, so a line that clips to the same 48 characters is not
    /// counted as progress and does not become an update.
    private func normalisedStep(for phase: DuneTurnAttributes.ContentState.Phase) -> String {
        DuneTurnAttributes.ContentState.stepLine(stepLine(), phase: phase)
    }

    /// The owner's message is deliberately not shown on the card: seeing your own text on the lock
    /// screen reads as a new message arriving. The card shows the bot's status and its reply only.
    /// The field stays in the content state for compatibility with an older card.
    private func requestPreview() -> String {
        ""
    }

    /// The real board's position, or nil when the turn has no board (or nothing to count yet).
    ///
    /// The current step is the ordinal of the task being worked on — or of the next pending one —
    /// among the board's live items, not a made-up "done + 1": a board that starts with two items
    /// already checked is already at step 3. A board whose work is all completed ends at the total;
    /// a board of cancelled items alone has no position and draws no line.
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

    /// Which phase this turn is in.
    ///
    /// `needsYou` is not a guess at a trailing question mark: it is the model's own pending requests —
    /// an approval or a question the bot is blocked on. A turn that is merely slow keeps saying it is
    /// working.
    private func currentPhase() -> DuneTurnAttributes.ContentState.Phase {
        guard let model else { return .working }
        return model.hasPendingRequests ? .needsYou : .working
    }

    /// The bot's state as the card's face wears it: one of the eight words, from the tracker.
    ///
    /// `stepLine()` already prints this vocabulary, but the *pose* needs the value itself:
    /// `BotAvatarActivity`'s raw value is what `ContentState.botState` carries and what
    /// `OpenBotAvatarState(turn:)` looks up in the extension, so the card's avatar leans, looks up or
    /// stares back exactly as the app's avatar for the same bot does at the same moment.
    ///
    /// Empty when there is no selected bot, which `ContentState` normalises to the phase's own state
    /// — there is no path where the face is left with nothing to wear.
    private func botStateLine(for botID: String? = nil) -> String {
        guard let model, let id = botID ?? model.selectedBotID else { return "" }
        return model.activity(forBot: id).rawValue
    }

    /// The primitives the extension draws the bot from — one family, or both.
    ///
    /// The coordinator cannot reach `AppEnvironment`'s stored faces, so the shell hands it a lookup
    /// (`attach(to:faces:)`) and this flattens the answer: `definitionJSON()` is exactly the text the
    /// host stores, so the card and the app cannot disagree about a bot's body, and the colour and
    /// material travel with it for the reason `BotAvatarDocument` keeps them together. The classic
    /// face travels resolved (colour and body index) for the bots that wear one — the host's
    /// `bot_icons` document may hold no drawn avatars at all. Nil — neither family, or no selected
    /// bot — is a bot that keeps the phase's symbol.
    private func face(for botID: String? = nil) -> DuneTurnAttributes.Face? {
        guard let id = botID ?? model?.selectedBotID else { return nil }
        let stored = faces(id)
        // The classic face's identity hash is the app's: resolving it here means the card draws the
        // same body and colour this bot wears in the roster, and the extension never runs a second
        // copy of the hash.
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

    /// Push the current step, if it changed.
    ///
    /// This is the path the card was missing: `begin` set the state once and nothing refreshed it,
    /// so the lock screen held the frame from the moment the activity was requested — the bot's
    /// name and a literal, and nothing about what the turn was actually doing. Skipping the update
    /// when the line is unchanged is what keeps a streaming reply from costing one activity write
    /// per token: `streamingText` publishes about every 40 ms and the step changes twice.
    private func progress() {
        guard let activity, let startedAt,
              let turn = representedTurnID,
              model?.liveActivityTurn?.id == turn,
              model?.selectedBotID == representedBotID else { return }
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
        guard step != lastStep || phase != lastPhase || state != lastState
                || request != lastRequest
                || progress?.step != lastTaskStep
                || progress?.total != lastTaskTotal
                || trail.recent != lastRecent
                || trail.steps != lastSteps else { return }
        lastStep = step
        lastPhase = phase
        lastState = state
        lastRequest = request
        lastTaskStep = progress?.step
        lastTaskTotal = progress?.total
        lastRecent = trail.recent
        lastSteps = trail.steps
        let now = Date()
        let content = ActivityContent(state: DuneTurnAttributes.ContentState(phase: phase,
                                                                              startedAt: startedAt,
                                                                              requestSnippet: request,
                                                                              taskStep: progress?.step,
                                                                              taskTotal: progress?.total,
                                                                              step: step,
                                                                              recent: trail.recent,
                                                                              steps: trail.steps,
                                                                              botState: state,
                                                                              face: face(for: representedBotID)),
                                      staleDate: now.addingTimeInterval(Self.staleAfter))
        push(content, to: activity)
    }

    // MARK: The snippet

    /// What the bot said, or nothing.
    ///
    /// Two sources, in order: the tail kept while the reply streamed, then the transcript's last
    /// assistant row — the fallback matters for a turn that was already running when the
    /// coordinator attached, and for one whose answer arrived entirely as sealed rows rather than
    /// as streamed tokens. Neither source is ever synthesised: if both are empty the card gets an
    /// empty string and draws no snippet, which is the truth ("a turn ended and there was no text").
    ///
    /// No trimming happens here. `ContentState` flattens and caps what it is given, so the rule for
    /// what a card may show lives in one place, next to the field.
    private func replySnippet() -> String {
        if !replyTail.isEmpty { return replyTail }
        guard let model else { return "" }
        return model.transcript.last(where: { $0.role == .assistant })?.text ?? ""
    }

    // MARK: Logging

    /// One line per distinct reason, in the log the app's Settings → View log already shows.
    ///
    /// `ClientLog.record` also mirrors to `os.Logger` (subsystem `dev.dunebot.app`, category
    /// `live-activity`), so `log stream` explains a missing card without the owner opening the app.
    private func note(_ reason: String) {
        guard logged.insert(reason).inserted else { return }
        ClientLog.shared.record("Live Activity: \(reason)", level: .info, category: "live-activity")
    }
}

#else

/// The same type on every other platform, so nothing that mentions `LiveActivityCoordinator` has to
/// be wrapped in `#if` itself: the Mac and any build without ActivityKit in its SDK get a coordinator
/// that does nothing and says why once.
@MainActor
final class LiveActivityCoordinator: ObservableObject {
    private var logged = false

    init() {}

    func attach(to model: AppModel,
                faces: @escaping (BotID) -> (avatar: BotAvatarDocument?, classic: BotFaceChoice?)
                    = { _ in (nil, nil) }) {
        noteOnce()
    }

    func detach() {}

    func retireLeftovers() {}

    var isShowing: Bool { false }

    private func noteOnce() {
        guard !logged else { return }
        logged = true
        ClientLog.shared.record("Live Activity: not available on this platform",
                                level: .info,
                                category: "live-activity")
    }
}

#endif
