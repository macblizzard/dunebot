import Foundation

#if os(iOS) && canImport(ActivityKit)
import ActivityKit

// The eight words a bot state prints live in `BotStateWord`, which is compiled into this target (see
// `project.yml`) as well as into `DuneKit`. The extension must not **link** `DuneKit` — that is
// the whole networking stack — so this is a conditional import: the extension gets the type from
// this module, and the app, which compiles this same file, gets it from the package it already
// links.
#if canImport(DuneKit)
import DuneKit
#endif

/// The step trail a turn's card shows: the running call and the two before it, plus the count.
///
/// A card is drawn in a second process with no model, so the app carries this trail in the
/// activity state. The strings are the app's own tool phrases (lower-case "running npm test");
/// the views capitalise and ellipsise them so the card owns the sentence, not the coordinator.
public struct DuneStepTrail: Equatable, Sendable {
    public static let recentLimit = 2
    public static let wordsLimit = 60

    public private(set) var step: String?
    public private(set) var recent: [String]
    public private(set) var steps: Int

    public init(step: String? = nil, recent: [String] = [], steps: Int = 0) {
        self.step = step.flatMap(Self.clean)
        self.recent = Array(recent.compactMap(Self.clean).prefix(Self.recentLimit))
        self.steps = max(0, steps)
    }

    /// The bot's step is now `words` (nil: between steps or writing). The call it was on moves
    /// into `recent`, and a new non-nil step counts once.
    public mutating func follow(_ words: String?) {
        let next = words.flatMap(Self.clean)
        guard next != step else { return }
        if let old = step {
            recent.insert(old, at: 0)
            if recent.count > Self.recentLimit {
                recent.removeLast(recent.count - Self.recentLimit)
            }
        }
        step = next
        if next != nil { steps += 1 }
    }

    /// The turn is over: the call it was on is a finished one too, and no call is running.
    public func settled() -> DuneStepTrail {
        var out = self
        if let old = out.step {
            out.recent = Array(([old] + out.recent).prefix(Self.recentLimit))
            out.step = nil
        }
        return out
    }

    /// One safe line for a card: newlines folded, trimmed, capped.
    public static func clean(_ words: String) -> String? {
        let line = words.split(whereSeparator: \.isNewline).joined(separator: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !line.isEmpty else { return nil }
        return line.count > wordsLimit ? String(line.prefix(wordsLimit - 1)) + "\u{2026}" : line
    }

    /// "Running npm test…": the running call as the card's line.
    public static func running(_ words: String) -> String { capitalized(words) + "\u{2026}" }

    /// "Reading package.json": a finished call.
    public static func finished(_ words: String) -> String { capitalized(words) }

    private static func capitalized(_ words: String) -> String {
        words.prefix(1).uppercased() + words.dropFirst()
    }

    /// "1 step", "7 steps".
    public static func count(_ steps: Int) -> String { steps == 1 ? "1 step" : "\(steps) steps" }
}

/// One turn of the owner's message: a bot picks it up, works on it, and lands a reply.
///
/// This is the *only* file shared by the app and the extension, and it is deliberately the only
/// thing they share. A Live Activity is two processes — the app asks for one, the widget extension
/// draws it — so the attributes type has to exist in both. It is compiled into both targets from
/// this one file rather than copied: a second declaration would drift, and `Activity.request`
/// would hand the extension a type it has never heard of (which fails at runtime, silently, with
/// an activity that never appears).
///
/// Nothing here imports the app module. The extension must not link `DuneAppKit` (or `DuneKit`),
/// because a widget extension is loaded by the system into *its* process and pulling the app's
/// networking/state stack in with it is both a size problem and a launch-time problem. That is why
/// there is no `Bot` here, only the one string the card actually prints.
///
/// `ContentState` is the half that may change while the activity lives, which is exactly what the
/// three states need: the turn starts as `.working`, becomes `.needsYou` while the host is blocked
/// on an approval or a question, and is updated to `.done` when the reply lands. The bot's name sits
/// in the *attributes*, not the state: a turn belongs to one bot from start to finish, and switching
/// bots ends the turn (the shell cancels the run) rather than re-pointing it.
///
/// **Every word the card prints travels in this type.** The extension cannot read the app's model —
/// it is a second process with no bot list, no transcript and no stream — so a card whose text is a
/// literal, or is captured once when the activity is requested, can only ever say the same sentence
/// for every turn, and says nothing at all once that one captured string is empty. `step` is the
/// line the coordinator fills from the model as the turn moves (thinking, a tool, streaming), and
/// `ContentState` guarantees it is never blank: the neutral word for the phase is the floor.
public struct DuneTurnAttributes: ActivityAttributes {
    /// Everything the card says that is allowed to change mid-turn.
    public struct ContentState: Codable, Hashable, Sendable {
        /// The three states the owner asked to see: working, blocked on him, then done. No queue and
        /// no error state — an error is a finished turn, and the transcript is where its reason
        /// lives.
        ///
        /// `needsYou` is not "the reply ends in a question mark". It is a run the app knows is
        /// paused on the owner — an approval or a question sitting in `AppModel.pendingRequests`,
        /// which is the same array the approval sheet is drawn from — so the card can only say it
        /// when the host is actually waiting for an answer.
        public enum Phase: String, Codable, Hashable, Sendable {
            case working
            case needsYou
            case done
        }

        /// How much of the reply a card may show, in characters.
        ///
        /// The lock screen gives a card two lines and the island gives it less; a message pasted
        /// whole into a snapshot is both unreadable and wasteful, because the whole state is copied
        /// into the system's activity store on every update. One hundred and twenty characters is
        /// roughly the two lines the card draws.
        public static let snippetLimit = 120

        /// How long the "what it is doing" line may be, in characters.
        ///
        /// It is drawn on *one* line under the bot's name, at caption size, so it is a phrase and
        /// not a sentence: "Running read_file", "Thinking it through", "Streaming the reply". A tool
        /// name or a bot's own wording can be longer than the line, so the cap lives here with the
        /// field rather than in each of the two views that draw it.
        public static let stepLimit = 48

        public var phase: Phase

        /// When the turn began, not how long it has run.
        ///
        /// A duration would be wrong the moment the system redraws the card — Live Activity views
        /// are snapshots, so a stored `TimeInterval` freezes at the value the app last sent. A
        /// `Date` plus `Text(_, style: .timer)` makes the system's own clock do the counting, which
        /// is the only way an elapsed time stays true without the app pushing an update per second.
        public var startedAt: Date

        /// When the reply landed. `nil` while `.working`, set on the terminal update so the
        /// finished card freezes its completion time and elapsed duration.
        public var finishedAt: Date?

        /// Terminal outcome as evidence reports it: `completed`, `failed`, `cancelled`,
        /// `interrupted` or `unknown`. Optional so old/active cards decode unchanged. The phase
        /// stays the three-value transport fact; this gives finished cards an accurate word.
        public var terminalOutcome: String?

        /// The first line or two of what the bot actually said.
        ///
        /// Empty while the turn runs, and empty when the coordinator had no reply text to hand
        /// over — an empty string is the honest value, and the views draw nothing for it rather
        /// than inventing a sentence. Assigning through `init` is what enforces the cap and the
        /// single line, so a long or multi-paragraph reply cannot reach the card unflattened.
        public var replySnippet: String

        /// The owner's own words for the turn, flattened and capped.
        ///
        /// This is the request the card is answering, read from the transcript's user row for the
        /// turn in flight by the coordinator. It is *not* a bot preview or a generated summary: an
        /// empty string means the turn had no user row this process could see, and the card omits
        /// the line rather than inventing one. The same `clipped` rule as the reply keeps a pasted
        /// document from turning the Lock Screen into a wall of text.
        public var requestSnippet: String

        /// Where the turn is in the agent's real `TodoBoard`: the current task's ordinal and the
        /// board's own total. Nil when the turn has no board, or when either number is unusable.
        ///
        /// These are two integers rather than a sentence so a later build can format them its own
        /// way, and so an older card without the keys decodes to nil. `taskProgressText` is the one
        /// place that turns them into "Step 3 of 4".
        public var taskStep: Int?
        public var taskTotal: Int?

        /// What the bot is doing, in one short line: the state's word, "Running read_file", or
        /// "Streaming the reply".
        ///
        /// **Never empty.** This is the field the blank capsule was missing: the card exists from
        /// the moment `Activity.request` returns, and until now the only text it had was a literal
        /// in the view plus a name captured once at request time — so a card with no reply yet had
        /// nothing to say about the turn it was showing. The initialiser and the decoder both end
        /// at `neutral(_:)`, which is why no caller and no older activity can put a blank line on
        /// the lock screen. The coordinator writes the specific words; this type guarantees a floor.
        ///
        /// It sits *under* the phase word, not instead of it: the island and the card print
        /// `word(phase)` and then this line, which is why a card can say "Waiting for you · Running
        /// read_file" without the coordinator having to compose a sentence.
        public var step: String

        /// Earlier finished tool-call phrases, newest first (at most `DuneStepTrail.recentLimit`).
        ///
        /// The running call is `step`; this is the trail behind it, so the Lock Screen and the
        /// expanded island can show the two calls before the one running and how many have run.
        public var recent: [String]

        /// How many tool calls this turn has started so far.
        public var steps: Int

        /// What the bot is *doing*, in the eight words every surface prints.
        ///
        /// `phase` is a transport fact — a turn runs, waits on him, or is over — and three values
        /// cannot say what a face should wear: a bot reading a file, driving a computer and thinking
        /// are all `working` here. This is the raw `BotStateWord` value (`thinking`, `reading`,
        /// `computer`, `blocked`, …), handed over by the coordinator from
        /// `AppModel.activity(forBot:)` — the same answer the roster badge and the pet draw — and the
        /// card draws the bot's own avatar wearing it, so a thinking bot looks like it is thinking on
        /// the Lock Screen instead of looking idle.
        ///
        /// A `String`, not an enum, for the reason every field on this type is tolerant: a card
        /// written by a later build may carry a word this build has never heard of, and that must
        /// draw a face (the phase's) rather than throw the card away. `state(from:phase:)` is the one
        /// normaliser, and `BotStateWord` is the vocabulary it validates against.
        public var botState: String

        /// The bot's face, carried with every update.
        ///
        /// Attributes are immutable after `Activity.request`, and the app deliberately keeps one
        /// card for a bot across turns. A face stamped only into the attributes therefore could
        /// never reach a card that was left showing `Done` by an earlier turn — and a card
        /// requested before the app's avatar map finished loading could never grow one. The state
        /// is writable, so the coordinator restates the face here on every update; the extension
        /// prefers it and keeps the attributes' face as the fallback for cards written by a build
        /// that only had that half.
        public var face: Face?

        public init(phase: Phase,
                    startedAt: Date,
                    finishedAt: Date? = nil,
                    replySnippet: String = "",
                    requestSnippet: String = "",
                    taskStep: Int? = nil,
                    taskTotal: Int? = nil,
                    step: String = "",
                    recent: [String] = [],
                    steps: Int = 0,
                    botState: String = "",
                    face: Face? = nil,
                    terminalOutcome: String? = nil) {
            self.phase = phase
            self.startedAt = startedAt
            self.finishedAt = finishedAt
            self.replySnippet = Self.clipped(replySnippet)
            self.requestSnippet = Self.clipped(requestSnippet)
            self.taskStep = taskStep
            self.taskTotal = taskTotal
            self.step = Self.stepLine(step, phase: phase)
            self.recent = Self.trimmedRecent(recent)
            self.steps = max(0, steps)
            self.botState = Self.state(from: botState, phase: phase)
            self.face = face
            self.terminalOutcome = terminalOutcome
        }

        /// The board's position as the card's own line, or nil when there is no usable progress.
        ///
        /// A step past the total is clamped rather than hidden: a board can change between the
        /// snapshot and the redraw, and the last number the owner saw is still the board's. A zero,
        /// a negative total or a missing half are all "no progress to show" — never "Step 0 of 0".
        public var taskProgressText: String? {
            guard let step = taskStep, let total = taskTotal, total > 0 else { return nil }
            let current = min(max(step, 1), total)
            return "Step \(current) of \(total)"
        }

        /// The step, flattened to one line and capped — or the neutral word for the phase.
        ///
        /// Public because the coordinator normalises the same way before it decides whether an
        /// update is worth sending: comparing two raw strings would let a line that clips to the
        /// same text count as a change, and push an identical snapshot at the system.
        public static func stepLine(_ text: String, phase: Phase) -> String {
            let flat = Self.clipped(text)
            guard !flat.isEmpty else { return Self.neutral(phase) }
            guard flat.count > stepLimit else { return flat }
            return String(flat.prefix(stepLimit))
        }

        /// The earlier steps, made safe for a redraw: one line each, capped, newest two.
        public static func trimmedRecent(_ recent: [String]) -> [String] {
            Array(recent.compactMap(DuneStepTrail.clean).prefix(DuneStepTrail.recentLimit))
        }

        /// How many steps, in words: "1 step", "7 steps".
        public var stepsText: String? {
            steps > 0 ? DuneStepTrail.count(steps) : nil
        }

        /// The word for a phase, from `BotStateWord` — the one table of words the whole app uses.
        ///
        /// The compact pill, the expanded island and the Lock Screen card all draw this, so the
        /// three surfaces cannot drift into three vocabularies for the same turn. A phase is a
        /// transport fact (a turn runs, waits, or is over); the *words* are the bot vocabulary's, so
        /// `needsYou` reads "Waiting for you" and `done` reads "Done" exactly as the roster and the
        /// pet say them.
        ///
        /// Sentence case, one or two short words: it has to be legible in the compact pill, which
        /// is roughly a clock's width and is the whole point of the feature.
        /// Human word for a terminal outcome; unknown/old cards fall back to the phase word.
        public var outcomeLabel: String? {
            guard phase == .done else { return nil }
            switch terminalOutcome?.lowercased() {
            case "completed": return "Completed"
            case "failed": return "Failed"
            case "cancelled": return "Cancelled"
            case "interrupted": return "Interrupted"
            case "unknown": return "Unknown"
            default: return nil
            }
        }

        public static func word(_ phase: Phase) -> String {
            switch phase {
            case .working: return BotStateWord.working.label
            case .needsYou: return BotStateWord.waiting.label
            case .done: return BotStateWord.done.label
            }
        }

        /// What a card says under the word when the app had nothing better: the same word, never
        /// blank.
        ///
        /// "Working" rather than "Working on your message" because this is the floor, not the
        /// writing: the coordinator supplies the real line, and a neutral word that is *true* beats
        /// a sentence that claims the turn is his when it may be a background sweep. Delegating to
        /// `word(_:)` is what keeps the floor and the status word from ever disagreeing — an old
        /// card whose step is missing says the phase's own word, `BotStateWord.done.label`.
        public static func neutral(_ phase: Phase) -> String {
            word(phase)
        }

        /// The eight-word state this card should draw, from a raw value that may be absent or newer
        /// than this build.
        ///
        /// One normaliser for both ends of the type: the coordinator's initialiser and the decoder of
        /// a card written by another build. An unknown word falls back to the *phase's* state —
        /// `working` for a running turn, `waiting` for one stopped on him, `done` for a finished one —
        /// so the face is always one of the eight and an old card still draws something true.
        public static func state(from raw: String?, phase: Phase) -> String {
            if let raw, BotStateWord(rawValue: raw) != nil { return raw }
            switch phase {
            case .working: return BotStateWord.working.rawValue
            case .needsYou: return BotStateWord.waiting.rawValue
            case .done: return BotStateWord.done.rawValue
            }
        }

        /// A phase from the raw value on the wire, tolerantly.
        ///
        /// A card can outlive the build that requested it, so the decoder must never throw on this
        /// field: a value this build does not know (a state a later build added, or an older
        /// activity written before `needsYou` existed) resolves to `.working`, and a missing key
        /// does too. Dropping the whole activity, or drawing a blank phase, are both worse than
        /// showing the one word that is true of any unfinished turn.
        public static func phase(from raw: String?) -> Phase {
            guard let raw, let phase = Phase(rawValue: raw) else { return .working }
            return phase
        }

        /// One line, at most `snippetLimit` characters.
        ///
        /// Newlines are the reason this exists: a reply is markdown with paragraphs, lists and
        /// fenced code in it, and a card that keeps the newlines draws one blank line and a
        /// paragraph break instead of words. Splitting on whitespace and re-joining with one space
        /// also folds the indentation a code block carries, which is what a two-line card needs.
        public static func clipped(_ text: String) -> String {
            let flat = text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            guard flat.count > snippetLimit else { return flat }
            return String(flat.prefix(snippetLimit))
        }

        // Written out because the decoder below is hand-written: with one requirement implemented
        // by hand it is clearer to name the keys than to lean on which half the compiler still
        // synthesises.
        private enum CodingKeys: String, CodingKey {
            case phase, startedAt, finishedAt, replySnippet, requestSnippet, taskStep, taskTotal,
                 step, recent, steps, botState, face
            case terminalOutcome
        }

        // Decoded by hand for one reason: an activity requested by the previous build has no
        // `replySnippet` key (and 0.1.638's has no `step`), and the synthesised decoder would throw
        // and drop a card the owner is still looking at. A missing key is an empty string, not a
        // failure — and `step` still ends at the neutral word, so an old card in the middle of a
        // turn cannot draw a blank line either. The same tolerance covers `phase`: an unknown raw
        // value is `.working` rather than a thrown decoder, because the one field that picks the
        // word must never be the reason a card disappears.
        public init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            let rawPhase = try container.decodeIfPresent(String.self, forKey: .phase)
            let phase = Self.phase(from: rawPhase)
            self.phase = phase
            self.startedAt = try container.decode(Date.self, forKey: .startedAt)
            self.finishedAt = try container.decodeIfPresent(Date.self, forKey: .finishedAt)
            self.replySnippet = Self.clipped(try container.decodeIfPresent(String.self, forKey: .replySnippet) ?? "")
            // A card written before the request line existed has no key: the honest value is an
            // empty string, and the Lock Screen draws no request line for it.
            self.requestSnippet = Self.clipped(try container.decodeIfPresent(String.self, forKey: .requestSnippet) ?? "")
            self.taskStep = try container.decodeIfPresent(Int.self, forKey: .taskStep)
            self.taskTotal = try container.decodeIfPresent(Int.self, forKey: .taskTotal)
            self.step = Self.stepLine(try container.decodeIfPresent(String.self, forKey: .step) ?? "",
                                      phase: phase)
            // Older cards have no trail keys: an empty trail and zero steps, drawn as nothing.
            self.recent = Self.trimmedRecent(try container.decodeIfPresent([String].self, forKey: .recent) ?? [])
            self.steps = max(0, try container.decodeIfPresent(Int.self, forKey: .steps) ?? 0)
            // …and an old card has no `botState` either: the phase's own state is the floor, so the
            // face is the bot's (a drawn avatar in `working`/`waiting`/`done`) rather than nothing.
            self.botState = Self.state(from: try container.decodeIfPresent(String.self, forKey: .botState),
                                       phase: phase)
            // Absent on every card written before the face moved into the state: those keep the
            // face in the attributes, which `DuneTurnAvatar` falls back to.
            self.face = try container.decodeIfPresent(Face.self, forKey: .face)
            self.terminalOutcome = try container.decodeIfPresent(String.self, forKey: .terminalOutcome)
        }
    }

    /// Authoritative routing identity for restoration and deep linking across process restarts.
    public var hostID: String?
    public var botID: String?
    public var sessionID: String?
    public var turnID: String?

    /// What a tap on the card should open (bot conversation; rooms when routed).
    public var deepLink: String? {
        guard let botID, !botID.isEmpty else { return nil }
        return "dunebot://bot/\(botID)"
    }

    /// What the card calls a bot that has no name of its own.
    ///
    /// The app never resolves an id here — it hands over `Bot.displayName` — but a card with a
    /// blank name line is indistinguishable from a card with no content, which is the report this
    /// type exists to close. The floor is a word, not an empty string.
    public static let fallbackName = "Dunebot"

    /// What the card calls the bot: `Bot.displayName`, resolved by the app at request time.
    /// Already a display string — the extension never resolves an id, because it has no bot list.
    public var botName: String

    /// The bot's own face, carried into the extension as primitives.
    ///
    /// The card draws the avatar every other surface draws — the same renderer, the same motion —
    /// and a widget is a second process with no store, no bot list and (deliberately) no app group,
    /// so the face has to arrive in the activity itself. Primitives rather than a
    /// `BotAvatarDocument` on purpose: that type lives in `DuneUI`, the extension compiles the
    /// *drawing* in rather than linking the package, and this file is the one file both processes
    /// compile — a shared model type here would make one of them import the other's module.
    ///
    /// **Two families, one precedence.** A bot either saved a drawn avatar (a definition) or wears
    /// the classic one (`#RRGGBB::shape_N`). The host's `bot_icons` document may hold either, and
    /// most hold only the classic one — which is why a card that carried just the definition drew
    /// the phase's symbol for every bot on the host. The app resolves classic values through
    /// `BotAvatarIdentity.resolve` (the identity hash picks the body when the stored string has only
    /// a colour), so the card is handed the *resolved* colour and body index rather than re-running
    /// the hash in a second process. Precedence is the app's: `definition` first, verbatim shape
    /// face second, the phase's symbol last.
    ///
    /// Static, because a turn belongs to one bot from start to finish: the face cannot change
    /// mid-turn, so it is written once at `request` and never re-sent on an update.
    public var face: Face?

    /// Optional so an activity requested by the previous build still decodes: the synthesised
    /// decoder reads a missing optional as nil, and a bot with no drawn face keeps exactly the card
    /// it had (the phase's symbol). See `DuneTurnAvatar`.
    public struct Face: Codable, Hashable, Sendable {
        /// The definition's own JSON, exactly as the host stores it.
        public var definition: String?
        /// `#RRGGBB`, or nil for the house colour.
        public var color: String?
        /// One of `BotAvatarMaterial`'s names, or nil for `solid`.
        public var material: String?

        /// The classic face's `#RRGGBB`, already resolved by the app. nil when the bot has no
        /// classic face either.
        public var classicColor: String?
        /// The classic face's body, already resolved by the app: an index into
        /// `BotAvatarShape.shipped` (`shape_N`).
        public var classicShape: Int?

        public init(definition: String? = nil,
                    color: String? = nil,
                    material: String? = nil,
                    classicColor: String? = nil,
                    classicShape: Int? = nil) {
            self.definition = definition
            self.color = color
            self.material = material
            self.classicColor = classicColor
            self.classicShape = classicShape
        }

        /// Whether there is a classic face to draw. Both halves are written together by the app, so
        /// a colour without a body is a card written by something else and is not drawn.
        public var hasClassic: Bool {
            guard let classicColor, !classicColor.isEmpty else { return false }
            return classicShape != nil
        }

        /// Whether there is a definition to draw at all. False for a bot that never chose an avatar,
        /// which is the branch that draws the SF Symbol instead.
        public var isDrawn: Bool {
            guard let definition else { return false }
            return !definition.isEmpty
        }
    }

    public init(botName: String,
                face: Face? = nil,
                hostID: String? = nil,
                botID: String? = nil,
                sessionID: String? = nil,
                turnID: String? = nil) {
        self.botName = Self.displayName(botName)
        self.face = face
        self.hostID = hostID
        self.botID = botID
        self.sessionID = sessionID
        self.turnID = turnID
    }

    /// One line, never empty. Public for the same reason `stepLine` is: the coordinator asks the
    /// same question of the name before it decides whether the attributes are worth re-stamping.
    public static func displayName(_ name: String) -> String {
        let flat = name.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return flat.isEmpty ? fallbackName : flat
    }
}
#endif
