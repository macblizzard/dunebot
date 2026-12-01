import Foundation

/// One field of the Soul pane: a document the bot is *told to be*, and the way to read and write it.
///
/// The pane used to be a single box titled `SOUL.md`, and on a Dunebot host that box was wired to
/// `model.soul`, which reads and writes the bot's **persona** — `binding.json`'s own field
/// (`PUT /v1/bots/{bot}/instructions`, no name). The same host also keeps a separate `soul`
/// document, `bots/{bot}/harness/instructions/soul.md`
/// (`PUT /v1/bots/{bot}/instructions/soul`), which nothing in either app could edit. Two stores,
/// two routes, one pane that showed only the first under the second's name.
///
/// So the pane takes a list of these instead of a single text: one field per document, each with
/// its own title, its own sentence about what it is, and the closures that read and write *its*
/// route. The labels and the routes are decided once, in `AppModel.soulFields(for:)`, so a shell
/// cannot wire the persona's text to the soul's route.
///
/// `empty` is the sentence the field shows while it holds nothing: an empty document is not a
/// blank page to fill in, it is a document the bot has not been given yet, and the sentence says
/// which one that is.
public struct SoulField: Identifiable {
    /// The document's name on the instructions route: `persona` is the binding's own field, and a
    /// named document is `instructions/{name}.md`. Saves send it back as the route's `{name}`.
    public let id: String
    /// What the pane calls it — "Persona", "Soul".
    public let title: String
    /// One sentence under the title: what this document is and where a save goes.
    public let caption: String
    /// What an empty field says instead of nothing. Never a blank box: it names the document.
    public let empty: String
    /// The document as the host holds it, read when the pane opens.
    public let load: () async throws -> String
    /// Write it back and answer the text the host now holds — trimmed and capped by the route, so
    /// the pane draws the file rather than what was typed.
    public let save: (String) async throws -> String

    public init(id: String,
                title: String,
                caption: String,
                empty: String,
                load: @escaping () async throws -> String,
                save: @escaping (String) async throws -> String) {
        self.id = id
        self.title = title
        self.caption = caption
        self.empty = empty
        self.load = load
        self.save = save
    }
}
