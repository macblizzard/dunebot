import Foundation
import DuneKit

/// The transcript's card lookups: one fetch per `(session, message, card id)`, cached, and never
/// polled.
///
/// P1 draws a card once. A marker is a reference to a file the bot wrote; the file may already be
/// gone (the snapshot route answers that), the host may refuse it, and the reply must still read as
/// a reply. So the loader's job is narrow:
///
/// * **One request per card.** A body pass happens every frame while a turn streams, and a
///   `LazyVStack` re-creates rows as they scroll — neither may become a second round trip.
/// * **A remembered failure.** `unavailable` is cached like a success. Retrying on every body pass
///   is how a bubble ends up flickering between a card and its apology.
/// * **No clock.** Polling (`final`, `mtime`) is P3; nothing here starts a timer.
/// * **The message's own row.** The key carries the message id as well as the session, because the
///   host snapshots a card per `(session, message, card)`: two messages naming one file are two
///   cards, and sharing a cache entry would show one message's card in the other's bubble.
///
/// It is `@MainActor` because everything it holds is view state: a row reads it, and a row is main
/// thread by definition. The network call itself suspends, so nothing blocks.
@MainActor
public final class CardLoader {

    /// What a marker's card is doing right now.
    ///
    /// `unavailable` keeps the *reason* rather than one flattened string: the reader sees the same
    /// line either way (`Card not available`), but "the file is gone" and "the id could never be
    /// fetched" are different facts to log, and a test can tell them apart.
    public enum State: Equatable, Sendable {
        case idle
        case loading
        case loaded(CardModel)
        case unavailable(CardFetchError)

        public var card: Card? {
            if case .loaded(let model) = self { return model.card }
            return nil
        }

        /// Whether the row should draw a card, an apology, or nothing at all. Only a finished read
        /// draws: a half-second flash of "Card not available" over a card that is on its way is
        /// worse than the prose alone for that half second.
        public var isSettled: Bool {
            switch self {
            case .loaded, .unavailable: return true
            case .idle, .loading: return false
            }
        }
    }

    /// One card read: `(card id, session id, message id)`. The caller owns the transport — this
    /// type never knows whether the answer came from a bridge, a preview or a test.
    public typealias Fetch = (_ id: String, _ session: String, _ message: String) async throws -> CardFetch

    private struct Key: Hashable {
        let session: String
        let message: String
        let cardID: String
    }

    /// The cache every row shares. Two replies naming the same card are one request, and a row
    /// scrolled out and back in is not a second one.
    ///
    /// The shared loader also remembers the answers this device gave, in `UserDefaults`, so an
    /// approved card stays ticked after the app relaunches — even when the bot never wrote
    /// `resolved` into the card file itself (the reported "it asks again after I chose").
    public static let shared = CardLoader(store: .standard)

    /// One answered card: the session and the card id, not the message that showed it. A row can
    /// be re-keyed as a live message turns into a stored one (`live:…` → `row:NN`), and the answer
    /// must survive that as well as a new launch.
    private struct ChoiceKey: Hashable {
        let session: String
        let cardID: String
    }

    private var states: [Key: State] = [:]
    /// A call already on its way, so two rows showing one card await it instead of starting another.
    private var inFlight: [Key: Task<State, Never>] = [:]
    /// A soft ceiling. A long-lived app reads every card of every conversation it ever opened, and
    /// each entry is one small document; dropping the cache costs a re-read of what is on screen —
    /// never a wrong answer, because a row keeps its own copy in view state and only asks again for
    /// a card it does not hold.
    private static let cacheLimit = 256
    /// The answers this device gave, keyed by session and card id. The default initialiser is
    /// memory-only for tests; the shared loader passes the standard store.
    private var choices: [ChoiceKey: String] = [:]
    private let store: UserDefaults?

    public init(store: UserDefaults? = nil) {
        self.store = store
    }

    private static func defaultsKey(_ key: ChoiceKey) -> String {
        "dune.card.chosen.\(key.session).\(key.cardID)"
    }

    /// The answer this device already gave this card, if any.
    private func chosenAction(session: String, cardID: String) -> String? {
        let key = ChoiceKey(session: session, cardID: cardID)
        if let kept = choices[key] { return kept }
        guard let stored = store?.string(forKey: Self.defaultsKey(key)), !stored.isEmpty else {
            return nil
        }
        choices[key] = stored
        return stored
    }

    private func remember(_ send: String, session: String, cardID: String) {
        guard !send.isEmpty else { return }
        let key = ChoiceKey(session: session, cardID: cardID)
        choices[key] = send
        store?.set(send, forKey: Self.defaultsKey(key))
    }

    /// The card as this device's answer left it — the host document is never rewritten, only the
    /// copy that is drawn carries the tick.
    private func ticked(_ card: Card, send: String) -> Card {
        Card(schema: card.schema,
             kind: card.kind,
             title: card.title,
             status: card.status,
             body: card.body,
             actions: card.actions,
             resolved: Card.Resolved(action: send),
             email: card.email,
             // A block list is not a question, so it never resolves — but the copy is still the
             // whole card, and dropping the blocks would leave the cached document unable to draw
             // itself.
             blocks: card.blocks)
    }

    /// What is already known, without touching the network.
    public func state(cardID: String, session: String, message: String) -> State {
        states[Key(session: session, message: message, cardID: cardID)] ?? .idle
    }

    /// The card a marker names, fetched at most once per `(session, message, card id)`.
    ///
    /// Never throws: every failure is a `State`, because a card is an extra under a reply and the
    /// reply has already been delivered by the time this runs.
    @discardableResult
    public func load(_ ref: CardRef,
                     session: String,
                     message: String,
                     using fetch: @escaping Fetch) async -> State {
        let key = Key(session: session, message: message, cardID: ref.id)
        // Settled already — including a failure. One read, one answer.
        if let known = states[key], known.isSettled { return known }
        // A call already on its way is the answer for every row showing this card.
        if let running = inFlight[key] { return await running.value }

        if states.count >= Self.cacheLimit { states.removeAll() }
        states[key] = .loading
        let task = Task { () -> State in
            do {
                let answer = try await fetch(ref.id, session, message)
                // `CardModel.decode` never throws: a document this client cannot draw is
                // `.unavailable`, which the row shows as the same one-line apology.
                var state = State.loaded(CardModel.decode(answer.card))
                // An answered card stays answered here even when the host's copy never says so
                // and the row was re-keyed or the app relaunched since the tap.
                if case .loaded(.available(let card)) = state, !card.isResolved,
                   let chosen = self.chosenAction(session: session, cardID: ref.id),
                   card.actions.contains(where: { $0.send == chosen || $0.label == chosen }) {
                    state = .loaded(.available(self.ticked(card, send: chosen)))
                }
                return state
            } catch let error as CardFetchError {
                return .unavailable(error)
            } catch {
                return .unavailable(.unreachable(error.localizedDescription))
            }
        }
        inFlight[key] = task
        let state = await task.value
        inFlight[key] = nil
        states[key] = state
        return state
    }

    /// Explicit read retry after a failed fetch. A successful or answered card is never discarded,
    /// and simultaneous retries still share the ordinary in-flight fetch. This never sends a choice.
    public func retry(_ ref: CardRef,
                      session: String,
                      message: String,
                      using fetch: @escaping Fetch) async -> State {
        let key = Key(session: session, message: message, cardID: ref.id)
        if case .unavailable? = states[key] { states.removeValue(forKey: key) }
        return await load(ref, session: session, message: message, using: fetch)
    }

    /// The owner tapped an action: tick it and lock the rest *before* the host answers.
    ///
    /// This changes only what the card draws. The message itself goes out through the transcript's
    /// ordinary send path, so a tap invents no second network call and no second delivery.
    @discardableResult
    public func choose(_ action: Card.Action,
                       cardID: String,
                       session: String,
                       message: String) -> State {
        let key = Key(session: session, message: message, cardID: cardID)
        // The row may have been re-keyed since the card was drawn (a live message became a stored
        // one): the same session and card id is the same card, and its choice is still this one.
        let known = states[key]
            ?? states.first { entry in
                entry.key.session == session && entry.key.cardID == cardID
                    && entry.value.card != nil
            }?.value
        guard let known,
              case .loaded(.available(let card)) = known,
              !card.isResolved else {
            return states[key] ?? .idle
        }
        // `Card` is immutable on purpose — the chosen action is a copy, so the cached document
        // stays exactly what the host sent and the tick is clearly this device's own optimism.
        let state = State.loaded(.available(ticked(card, send: action.send)))
        states[key] = state
        remember(action.send, session: session, cardID: cardID)
        return state
    }

    /// Forget every read. For a test, and for anything that has to re-read on purpose; P1 has no
    /// clock that would need it.
    public func reset() {
        states.removeAll()
        inFlight.removeAll()
        choices.removeAll()
    }
}
