import Foundation

/// What a bot is up to right now, as its face acts it out.
///
/// The acting vocabulary of the face engine (`FaceRoutines` in DuneUI): twelve moods, each with its
/// own authored routines — the body turning, tipping, hopping and squashing as if it were round,
/// the eyes looking about, blinking and narrowing. `BotAvatarActivity` (the words the app prints)
/// maps onto these in `mood(for:)`; a mood with `once` plays once and is done (a finished turn, a
/// failure), the rest last while the bot is at it.
public enum BotMood: String, CaseIterable, Hashable, Sendable {
    /// Between steps, or before the first: chin up, eyes up and to the side, turning it over.
    case thinking
    /// A file, a page, an image: head down, narrowed eyes reading along line by line.
    case reading
    /// The web, files, past chats: looking this way and that, eyes first, leaning in to peer.
    case searching
    /// A command or code: bobbing away at the work, a look at what came out.
    case running
    /// A file, a patch, memory, a schedule: eyes and head following each line as it's typed.
    case writing
    /// Its browser or its screen: a pointer the eyes and head follow, a peck where it clicks.
    case browsing
    /// Another bot, an email, a hand-off: turned to the side, winding up and sending.
    case messaging
    /// An image, a video, a voice: eyes up at it, wiggling, bouncing, admiring it.
    case making
    /// Its answer is coming in: it nods and sways along as it talks.
    case replying
    /// It waits for your answer or approval: head on one side, looking at you, little hops.
    case asking
    /// The turn just finished (once): a jump, eyes up, two blinks at you.
    case done
    /// The turn failed (once): eyes screwed shut, a shake of the head, then a droop, eyes down.
    case failed

    /// Shown once and then gone (the others last while the bot is at it).
    public var once: Bool { self == .done || self == .failed }

    /// How long a once-only mood plays.
    public var length: TimeInterval { self == .failed ? 1.9 : self == .done ? 2.4 : 0 }

    /// A step's mood stays at least this long, so a step that ends at once still shows.
    public static let dwell: TimeInterval = 2.2

    /// The mood a bot's face acts out for the activity the app prints.
    ///
    /// `idle` is no mood at all: the face rests. Wait-for-user is `asking` (it is asking you);
    /// a failed run is `failed` (which plays once and rests); a finished turn is `done` (once).
    /// The generic `working` activity borrows `running`, the engine's working-away routine.
    public static func mood(for activity: BotAvatarActivity) -> BotMood? {
        switch activity {
        case .idle: return nil
        case .thinking, .analysing: return .thinking
        case .reading: return .reading
        case .writing: return .writing
        case .searching: return .searching
        case .running, .working: return .running
        case .computer: return .browsing
        case .waiting: return .asking
        case .blocked: return .failed
        case .done: return .done
        }
    }
}
