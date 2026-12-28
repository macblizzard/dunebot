import Foundation

/// What a bot is doing, said on its face.
///
/// The vocabulary starts from the reference's own (`LogoAvatarActivity` in
/// `packages/core/src/logo-avatar-activity.ts`), and it is derived the same way: from explicit
/// run lifecycle, the name of the tool that was *last called*, and the composing/thinking flags —
/// never from a provider's free-text status, which is why the tool sets below are exact.
///
/// Four states were added to the reference's eight so the word can say what the bot is *doing*:
/// `writing`, `running`, `searching` and `analysing`. They are not new poses — the renderer maps
/// each onto a pose it already draws (`OpenBotAvatarState(activity:)`) — they are new sentences,
/// which is what the roster, the pet and the Live Activity actually print.
///
/// **This lives in `DuneKit`, not `DuneUI`, on purpose.** It is the one vocabulary two layers
/// need: `BotActivityTracker` reduces `ClientEvent`s to it (wire layer, no UI), and `BotAvatarView`
/// draws it (design system, which depends on `DuneKit`). Keeping it here is what lets the tracker
/// return a real activity instead of a parallel enum that the UI would have to translate — a second
/// copy of these rules is exactly how a face starts disagreeing with the reference.
///
/// `error` is gone — a failed run is `blocked`, and a tool that failed is not a failed run. A turn
/// that has finished is `done`, which the tracker holds for a few seconds before the face falls
/// back to `idle`. The words those states print come from `BotStateWord`, the only place they exist.
public enum BotAvatarActivity: String, CaseIterable, Hashable, Sendable {
    case idle
    case thinking
    case reading
    case writing
    case running
    case searching
    case analysing
    case working
    case computer
    case waiting
    case blocked
    case done

    /// Tools that read something: a file, a page, the transcript, a skill.
    ///
    /// Exactly the reference's set, name for name — `Tests/test_bot_avatar_parity.py` diffs it
    /// against `logo-avatar-activity.ts`. The app's own listing and grep names live in
    /// `toolWords` for that reason rather than being appended here.
    public static let readingTools: Set<String> = ["read_file", "web_fetch", "read_history", "skill_read"]

    /// Tools that write something down.
    ///
    /// The reference calls these plain work, and this set stays exactly its own; here they say
    /// `Writing`, which is the honest word for a bot with a pen in its hand.
    public static let writingTools: Set<String> = ["write_file"]

    /// The one tool the reference files under the computer that is really a command.
    ///
    /// `shell` is in `computerTools` too, and `from` asks this set first: a command should say what
    /// it does, and "Using the computer" is the vaguer of the two words.
    public static let runningTools: Set<String> = ["shell"]

    /// Every name this build can place that the reference's three sets do not cover, with the word
    /// it earns.
    ///
    /// One table rather than a set per word, because the word is the only thing that differs
    /// between them, and a second table keyed by word would be a second place to look. A name that
    /// is *not* here is not guessed at: `from` answers `working` for it.
    public static let toolWords: [String: BotAvatarActivity] = [
        "list_files": .reading,
        "list_directory": .reading,
        "glob": .reading,
        "grep": .reading,
        "search_files": .reading,
        "find_files": .reading,
        "edit_file": .writing,
        "patch": .writing,
        "apply_patch": .writing,
        "run_command": .running,
        "run_shell": .running,
        "execute_command": .running,
        "bash": .running,
        "terminal": .running,
        "web_search": .searching,
        "search_web": .searching,
        "web_browse": .searching,
        "browse": .searching,
    ]

    /// Fold a provider/tool name onto its canonical spelling. The one normalization table both
    /// the activity word here and `ToolPhrase` in the main app read.
    public static func canonicalToolName(_ name: String) -> String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        let unwrapped = trimmed.hasPrefix("functions.") ? String(trimmed.dropFirst("functions.".count)) : trimmed
        return toolAliases[unwrapped] ?? toolAliases[unwrapped.lowercased()] ?? unwrapped
    }

    /// Provider/harness tool-name aliases, shared by the activity word and `ToolPhrase`. Kept in
    /// this file (rather than ToolPhrase) because the widget extension compiles BotAvatarActivity
    /// alone and must still classify names identically.
    public static let toolAliases: [String: String] = [
        "bash": "terminal", "shell": "terminal", "command": "terminal", "run_shell": "terminal",
        "read": "read_file", "Read": "read_file", "read_file": "read_file", "view_file": "read_file",
        "write": "write_file", "Write": "write_file", "write_file": "write_file", "create_file": "write_file",
        "edit": "patch", "Edit": "patch", "patch": "patch", "apply_patch": "patch", "str_replace": "patch",
        "grep": "search_files", "Grep": "search_files", "glob": "search_files", "Glob": "search_files",
        "search_files": "search_files", "find_files": "search_files", "ripgrep": "search_files",
        "websearch": "web_search", "WebSearch": "web_search", "web_search": "web_search",
        "webfetch": "web_extract", "WebFetch": "web_extract", "web_extract": "web_extract", "fetch": "web_extract",
        "execute": "execute_code", "code_interpreter": "execute_code",
        "task": "delegate_task", "Task": "delegate_task", "delegate_task": "delegate_task",
    ]

    /// Tools that drive a machine: a screen, a browser.
    ///
    /// Exactly the reference's set, `shell` included: it is asked after `runningTools`, so the one
    /// name it shares with that set says `Running code`.
    public static let computerTools: Set<String> = [
        "computer_observe",
        "computer_act",
        "browser_navigate",
        "browser_snapshot",
        "browser_act",
        "user_computer_shell",
        "user_computer_observe",
        "user_computer_act",
        "shell",
        "open_path",
        "launch_app",
    ]

    /// Statuses that mean a run is in flight (`WORKING_RUN_STATUSES`).
    public static let workingStatuses: Set<String> = ["queued", "leased", "running"]

    /// Statuses that mean the run is paused on the user (`WAITING_ON_USER_RUN_STATUSES`).
    public static let waitingStatuses: Set<String> = ["waiting_input", "waiting_takeover"]

    public static func isWorking(status: String?) -> Bool {
        guard let status else { return false }
        return workingStatuses.contains(status)
    }

    public static func isWaitingOnUser(status: String?) -> Bool {
        guard let status else { return false }
        return waitingStatuses.contains(status)
    }

    /// The activity for a run, in the reference's precedence order.
    ///
    /// 1. a background run is `idle` — helper work must not leak into the chat as activity,
    /// 2. `failed` is `blocked`,
    /// 3. a run paused on the user (an answer, an approval, a takeover) is `waiting`,
    /// 4. anything not in flight — completed, cancelled, unknown, `nil` — is `idle`,
    /// 5. otherwise the **last** tool called picks the word: `running` (code), `computer` (the bot's
    ///    own screen), `searching` (the web), `reading`, `writing` — and any name this build cannot
    ///    place is plain `working`.
    /// 6. with no tool call in flight, composing is `writing` and thinking is `thinking`,
    /// 7. and a working run with neither — it has the result and is working out what to do with it —
    ///    is `analysing`.
    ///
    /// The order of 5 matters twice over. `running` is asked before `computer` because `shell` is in
    /// both sets and a command is better described by what it does. `computer` is asked before the
    /// rest because driving a screen is the most specific thing a tool can be doing. And a tool
    /// beats composing, because a bot with a tool call out is no longer just typing.
    ///
    /// `working` is the one deliberate shrug: an unknown tool name says the bot is working rather
    /// than guessing at a word, because a wrong word is worse than a plain one.
    public static func from(status: String?,
                            toolNames: [String] = [],
                            composing: Bool = false,
                            thinking: Bool = false,
                            background: Bool = false) -> BotAvatarActivity {
        if background { return .idle }
        if status == "failed" { return .blocked }
        if isWaitingOnUser(status: status) { return .waiting }
        if !isWorking(status: status) { return .idle }
        if let tool = toolNames.last {
            // One normalized semantic vocabulary with ToolPhrase: provider aliases and
            // `functions.` wrappers land on the canonical tool before either table is consulted.
            let canonical = Self.canonicalToolName(tool)
            switch canonical {
            case "terminal", "execute_code": return .running
            case "read_file", "search_files", "web_extract", "skill_view": return .reading
            case "web_search": return .searching
            case "browser_navigate", "browser_type": return .computer
            case "write_file", "patch": return .writing
            default: break
            }
            if runningTools.contains(tool) { return .running }
            if computerTools.contains(tool) { return .computer }
            if let word = toolWords[tool] { return word }
            if readingTools.contains(tool) { return .reading }
            if writingTools.contains(tool) { return .writing }
            return .working
        }
        if composing { return .writing }
        if thinking { return .thinking }
        return .analysing
    }

    /// The word this state is printed as, everywhere.
    ///
    /// Delegated rather than restated: `BotStateWord` is the table of words, and this is the door a
    /// caller holding an activity walks through. The Live Activity extension asks `BotStateWord`
    /// directly for the same reason it cannot link this module.
    public var label: String {
        BotStateWord(rawValue: rawValue)?.label ?? rawValue
    }

    /// The working ring, drawn for every state but rest, a failure and a finished turn — the
    /// reference's `data-working={activity !== "idle" && activity !== "error"}`, with `done` added
    /// because a ring on a turn that already landed is a lie.
    public var showsWorkingRing: Bool {
        self != .idle && self != .blocked && self != .done
    }

    /// Waiting is the one state that is asking the user for something (`logoAvatarNeedsAttention`).
    public var needsAttention: Bool {
        self == .waiting
    }

    /// Whether the body moves at all. A failure and a finished turn rest.
    public var isAnimated: Bool {
        self != .blocked && self != .done
    }

    /// Spoken as part of an avatar's label, where a caller gives one. The same word, lowercased: a
    /// second set of spoken words is a second vocabulary.
    public var accessibilityDescription: String {
        label.lowercased()
    }
}
