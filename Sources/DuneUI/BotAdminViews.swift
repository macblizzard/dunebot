import SwiftUI
import DuneKit

/// The three screens the owner asked for, written once for both apps.
///
/// Each takes closures rather than an `AppModel`: the phone and the Mac own their own model
/// instances and their own navigation, and a sheet that reached into a singleton would be the one
/// thing in this project the two apps could not share. The closures are `async throws` so a failure
/// on the host — a refused name, an unreachable bridge — lands in the sheet instead of vanishing.

// MARK: - Add a bot

/// Name, description, and a face.
///
/// The name is the profile name, which is also a directory name and a shell alias on the host, so
/// it is normalised here rather than rejected later by the host: lowercase, dashes, no spaces.
///
/// **What Create sends.** `onCreate(name, description, face, harness)` reaches `AppModel.addBot`,
/// which POSTs the host's own `POST /v1/bots` with `name`, the description as the binding's
/// `persona`, and the harness the new bot will run. A harness that is named is sent as `harness`;
/// one that is not is left out and the host picks the first driver it can execute. None of that
/// needs a relay socket: a host with no engine answers the route, which is the whole point — this
/// sheet used to reach `profiles.create` over the relay and could only ever answer "not connected".
/// There is deliberately **no** connected pre-condition here: the gate is whether the host answers,
/// and the host's own sentence is what a refusal shows.
///
/// **The Harness picker** is the owner's, not the host's: `opencode`, `omp` and `codex` are three
/// different agents, and which one a bot runs is a decision about the bot. The list is read from
/// `GET /v1/providers`, so a harness that is installed but has never been signed in is **still
/// selectable** — the row says "not signed in — Sign in in Providers" instead of greying out — and
/// one that is not installed at all is disabled with its reason on the row.
public struct AddBotSheet: View {
    private let onCreate: (String, String, BotFaceChoice?, String?) async throws -> Void
    private let loadHarnesses: () async -> [HarnessOption]

    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var description = ""
    @State private var face: BotFaceChoice?
    /// The chosen harness id, or nil for "the host decides".
    @State private var harness: String?
    @State private var harnesses: [HarnessOption] = []
    @State private var busy = false
    @State private var failure: String?

    public init(loadHarnesses: @escaping () async -> [HarnessOption] = { [] },
                onCreate: @escaping (String, String, BotFaceChoice?, String?) async throws -> Void) {
        self.loadHarnesses = loadHarnesses
        self.onCreate = onCreate
    }

    /// `Ada Lovelace!` → `ada-lovelace`. What the host accepts, decided before the round trip.
    private var normalised: String {
        let lowered = name.lowercased()
        let dashes = lowered.replacingOccurrences(of: " ", with: "-")
        let allowed = dashes.filter { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }
        return String(allowed.prefix(64))
    }

    private var canCreate: Bool {
        guard let first = normalised.first else { return false }
        guard first.isLetter || first.isNumber else { return false }
        return normalised.count >= 2
    }

    public var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    field("Name", hint: normalised.isEmpty ? "lowercase, dashes, no spaces"
                                                          : "becomes \(normalised)") {
                        TextField("ops", text: $name)
                            .noAutoCapitalisation()
                            .autocorrectionDisabled()
                            .font(.system(size: TypeScale.md, design: .monospaced))
                    }

                    field("Description", hint: "the line under its name in the bot list") {
                        TextField("Chief of staff, runs the ops board", text: $description)
                            .lineLimit(2)
                    }

                    // The agent this bot runs. Three harnesses, one choice; an installed one is
                    // always selectable, and the row itself says when it still needs signing in.
                    field("Harness", hint: "which agent answers as this bot") {
                        HarnessPicker(options: harnesses,
                                      selection: $harness,
                                      emptySentence: "Reading the host's harnesses…")
                    }

                    // Shape × colour, at the top, because the face is the first thing a person
                    // recognises in the list afterwards. No SOUL.md here: who the bot *is* is a
                    // long-form thing that belongs in the bot's own settings, next to its name and
                    // description, not in the way of creating it.
                    BotFacePicker(identity: normalised, value: face) { face = $0 }

                    if let failure {
                        Text(failure)
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(18)
            }
            .background(Tokens.canvas)
            .navigationTitle("Add bot")
            .inlineSheetTitle()
            .sheetSizing()
            .task { await readHarnesses() }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                    .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    if busy {
                        ProgressView()
                    } else {
                        Button("Create") { Task { await create() } }
                            .disabled(!canCreate)
                            .duneFocusQuiet()
                    }
                }
            }
        }
    }

    private func field<Content: View>(_ title: String, hint: String? = nil,
                                      @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(title)
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .foregroundStyle(Tokens.textSecondary)
                if let hint {
                    Text(hint)
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.textDim)
                        .lineLimit(1)
                }
            }
            content()
                .padding(10)
                .background(Tokens.surface)
                .clipShape(RoundedRectangle(cornerRadius: 8))
        }
    }

    /// Read the host's three harnesses, and choose one the way the host would choose with no
    /// instruction: the first installed one. A signed-out harness is still chosen — an installed
    /// harness is what "this bot can run at all" means — and its row says it needs a sign-in.
    private func readHarnesses() async {
        let options = await loadHarnesses()
        harnesses = options
        if harness == nil {
            harness = (options.first(where: { $0.installed && $0.signedIn })
                       ?? options.first(where: { $0.installed }))?.id
        }
    }

    private func create() async {
        busy = true
        failure = nil
        do {
            try await onCreate(normalised,
                               description.trimmingCharacters(in: .whitespacesAndNewlines),
                               face,
                               harness)
            dismiss()
        } catch {
            // The host's own words: "a bot called `aria` already exists on this host", "`Aria` is not
            // a bot name: …", "`claude` is not a driver this host can run". `BotEventsError` carries
            // the route's `detail` through `errorDescription`, so no sentence is rewritten here —
            // and the sheet stays open with the name still in it, because the person has fixing to do.
            failure = error.localizedDescription
        }
        busy = false
    }
}

// MARK: - Manage bots

/// Hide, disable, or delete a bot.
///
/// The three verbs are deliberately different sizes: hiding is a local tap and instantly undone;
/// disabling pauses the bot's schedules on the host and is undone by the same switch; deleting is
/// final and asks for the bot's name typed back, because the host's delete cannot be undone from
/// the app.
public struct ManageBotsSheet: View {
    private let bots: [Bot]
    private let hidden: (String) -> Bool
    private let disabled: Set<String>
    private let onToggleHidden: (String) -> Void
    private let onToggleEnabled: (String, Bool) async throws -> Void
    private let onDelete: (String) async throws -> Void
    /// The owner's groups, as the host has them, and which bot is in which.
    ///
    /// Defaulted so a caller with no category support (a preview, an older host) still compiles and
    /// simply shows Uncategorized for everything.
    private let categories: [BotCategory]
    private let categoryID: (String) -> String?
    private let onSetCategory: (String, String?) async throws -> Void
    /// Whether the host behind this list has an engine, and therefore whether the two engine-only
    /// verbs (turning a bot off, and the archived profile delete) exist at all.
    ///
    /// On a host with no engine both routes are the engine's and can only answer `not connected`, so
    /// the control is **not drawn**: a switch that is offered and then refuses is the bug this
    /// parameter removes. Deleting a harness bot still works — it goes to `DELETE /v1/bots/{bot}`,
    /// which is why only the switch is hidden.
    private let engineBacked: Bool

    @Environment(\.dismiss) private var dismiss
    @State private var confirming: Bot?
    @State private var typedName = ""
    @State private var busy: String?
    @State private var failure: String?

    public init(bots: [Bot],
                hidden: @escaping (String) -> Bool,
                disabled: Set<String>,
                onToggleHidden: @escaping (String) -> Void,
                onToggleEnabled: @escaping (String, Bool) async throws -> Void,
                onDelete: @escaping (String) async throws -> Void,
                categories: [BotCategory] = [],
                categoryID: @escaping (String) -> String? = { _ in nil },
                onSetCategory: @escaping (String, String?) async throws -> Void = { _, _ in },
                engineBacked: Bool = true) {
        self.bots = bots
        self.hidden = hidden
        self.disabled = disabled
        self.onToggleHidden = onToggleHidden
        self.onToggleEnabled = onToggleEnabled
        self.onDelete = onDelete
        self.categories = categories
        self.categoryID = categoryID
        self.onSetCategory = onSetCategory
        self.engineBacked = engineBacked
    }

    public var body: some View {
        NavigationStack {
            List {
                ForEach(bots) { bot in
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(spacing: 8) {
                            Text(bot.displayName)
                                .font(TypeScale.font(TypeScale.md, weight: .medium))
                                .foregroundStyle(Tokens.textPrimary)
                            if disabled.contains(bot.id) {
                                Text("OFF")
                                    .font(.system(size: 9, weight: .semibold, design: .monospaced))
                                    .padding(.horizontal, 5)
                                    .padding(.vertical, 2)
                                    .background(Tokens.warning.opacity(0.16))
                                    .foregroundStyle(Tokens.warning)
                                    .clipShape(Capsule())
                            }
                            Spacer(minLength: 0)
                        }
                        if let described = bot.description, !described.isEmpty {
                            Text(described)
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textDim)
                                .lineLimit(2)
                        }
                        // Which group this bot sits in. The host holds the answer, so the picker's
                        // choice is the list's grouping on both apps (asked for 2026-11-15).
                        HStack(spacing: 8) {
                            Text("Category")
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textMuted)
                            Picker("Category", selection: Binding(
                                get: { categoryID(bot.id) ?? "" },
                                set: { wanted in
                                    Task {
                                        busy = bot.id
                                        failure = nil
                                        do {
                                            try await onSetCategory(bot.id,
                                                                    wanted.isEmpty ? nil : wanted)
                                        } catch {
                                            failure = error.localizedDescription
                                        }
                                        busy = nil
                                    }
                                }
                            )) {
                                Text("Uncategorized").tag("")
                                ForEach(categories) { category in
                                    Text(category.name).tag(category.id)
                                }
                            }
                            .labelsHidden()
                            .pickerStyle(.menu)
                            .duneFocusQuiet()
                            Spacer(minLength: 0)
                        }
                        HStack(spacing: 14) {
                            Toggle(isOn: Binding(
                                get: { !hidden(bot.id) },
                                set: { _ in onToggleHidden(bot.id) }
                            )) {
                                Text("Visible").font(TypeScale.font(TypeScale.caption))
                            }
                            .labelsHidden()
                            .duneFocusQuiet()
                            Text(hidden(bot.id) ? "Hidden" : "Visible")
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textMuted)

                            // Engine bots only: turning a bot off is a marker the *engine* keeps, and
                            // a host with no engine has no route for it. Not drawn rather than drawn
                            // and refused — an offered control that answers "not connected" is the
                            // defect, not the message.
                            if engineBacked {
                                Toggle(isOn: Binding(
                                    get: { !disabled.contains(bot.id) },
                                    set: { wanted in
                                        Task {
                                            busy = bot.id
                                            failure = nil
                                            do { try await onToggleEnabled(bot.id, wanted) }
                                            catch { failure = error.localizedDescription }
                                            busy = nil
                                        }
                                    }
                                )) {
                                    Text("Active").font(TypeScale.font(TypeScale.caption))
                                }
                                .labelsHidden()
                                .duneFocusQuiet()
                                Text(disabled.contains(bot.id) ? "Off" : "Active")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textMuted)
                            }
                            Spacer(minLength: 0)
                            Button(role: .destructive) {
                                typedName = ""
                                confirming = bot
                            } label: {
                                Label("Delete", systemImage: "trash")
                                    .font(TypeScale.font(TypeScale.caption))
                            }
                            .buttonStyle(.plain)
                            .foregroundStyle(Tokens.danger)
                            .duneFocusQuiet()
                        }
                        .disabled(busy == bot.id)
                    }
                    .padding(.vertical, 4)
                }
            }
            .listStyle(.plain)
            .background(Tokens.canvas)
            .navigationTitle("Manage bots")
            .inlineSheetTitle()
            .sheetSizing()
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.duneFocusQuiet() }
            }
            .overlay(alignment: .bottom) {
                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.danger)
                        .padding(10)
                        .frame(maxWidth: .infinity)
                        .background(Tokens.surface)
                }
            }
            .alert("Delete \(confirming?.displayName ?? "this bot")?",
                   isPresented: Binding(get: { confirming != nil }, set: { if !$0 { confirming = nil } })) {
                TextField("type \(confirming?.id ?? "")", text: $typedName)
                Button("Cancel", role: .cancel) { confirming = nil }
                .duneFocusQuiet()
                Button("Delete", role: .destructive) {
                    guard let bot = confirming else { return }
                    Task {
                        busy = bot.id
                        do {
                            try await onDelete(bot.id)
                            confirming = nil
                        } catch {
                            failure = error.localizedDescription
                        }
                        busy = nil
                    }
                }
                .disabled(typedName != (confirming?.id ?? ""))
                .duneFocusQuiet()
            } message: {
                Text("The profile is removed from the host. A copy is kept on the server for a week.")
            }
        }
    }
}

// MARK: - Soul and persona

/// The bot's soul and its persona — the two documents a host keeps about *who this bot is* — read
/// from the host as the pane opens and written back to it, one field each.
///
/// It used to be one box titled `SOUL.md`, wired to `model.soul`, and on a Dunebot host that box was
/// the **persona** (`binding.json`'s own field) while the host's actual `soul` document
/// (`bots/{bot}/harness/instructions/soul.md`) had no editor anywhere in either app. So the pane now
/// takes `SoulField`s — one per document, built by `AppModel.soulFields(for:)`, each carrying its own
/// title, its own sentence about what it is, the route its save goes to, and the sentence it shows
/// while it holds nothing. The persona is one of them, as its own labelled section, because this is
/// where it lives now: the Skills sheet lists skills and nothing else. Any *other* document the bot
/// reads — one written into its `instructions/` folder by hand — is a field here too, so nothing the
/// old Skills sheet could open has lost its door.
///
/// `save` answers with the text the host now holds, not with nothing: the pane draws the host's copy
/// of what was just written (it may have been trimmed or capped), so "saved" is something the reader
/// can see rather than something to reopen the pane to check. A refusal is the host's own sentence,
/// shown unchanged — a `422` on a name, a `409` on a symlink.
///
/// A turn that is already running keeps the text it started with; the next one reads this.
public struct SoulEditorSheet: View {
    private let botName: String
    /// The pane's documents, read when it opens: the persona and the soul, then any other document
    /// the bot reads. A closure, not an array, because the list is the host's answer and one of its
    /// reads — the named documents — can only be made once the sheet is on screen.
    private let fields: () async throws -> [SoulField]

    @Environment(\.dismiss) private var dismiss
    /// What the host listed, drawn once it has arrived.
    @State private var listing: [SoulField] = []
    @State private var drafts: [String: String] = [:]
    @State private var originals: [String: String] = [:]
    @State private var loading = true
    @State private var saving = false
    @State private var failure: String?
    @State private var saved = false

    /// The floor of one editor: six to eight lines at the body size. **A floor, not a height** — the
    /// soul document grows past it into whatever the pane has left, because two fixed boxes left the
    /// rest of the sheet as dead space. The persona stays at the floor: it is a sentence, not a file.
    private static let editorHeight: CGFloat = 132

    public init(botName: String, fields: @escaping () async throws -> [SoulField]) {
        self.botName = botName
        self.fields = fields
    }

    private var dirty: Bool {
        listing.contains { drafts[$0.id] != originals[$0.id] }
    }

    public var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 0) {
                if loading {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    // **The pane fills the sheet.** It used to be a `ScrollView`, which sizes its
                    // content to the content — so the flexible soul editor never got the space the
                    // sheet had left, and the sheet drew a hole under the editors instead. The
                    // editors scroll their own text; the pane does not need to scroll as well.
                    VStack(alignment: .leading, spacing: 20) {
                        ForEach(listing) { field in
                            section(field)
                        }
                    }
                    .padding(16)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    Text(saved
                         ? "Saved — this is the text \(botName) reads on its next turn."
                         : "A turn already running keeps the text it started with; the next turn reads this.")
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.textDim)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Tokens.surface)
                }
                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.horizontal, 14)
                        .padding(.bottom, 8)
                }
            }
            .navigationTitle("Soul · \(botName)")
            .sheetSizing(minWidth: 560, minHeight: 520)
            .inlineSheetTitle()
            .toolbar {
                // Once the file on the host is the file in the editor, the way out is Done: the
                // button that closed without saving is no longer the only exit.
                ToolbarItem(placement: .cancellationAction) {
                    Button(dirty || saving ? "Cancel" : "Done") { dismiss() }.duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    if saving {
                        ProgressView()
                    } else {
                        Button("Save") { Task { await commit() } }.disabled(!dirty || loading)
                        .duneFocusQuiet()
                    }
                }
            }
            .task {
                await readFresh()
            }
        }
    }

    /// One document: its name, what it is, its text — and, while it holds nothing, the sentence that
    /// names the document instead of leaving a blank box that reads as "nothing to see".
    private func section(_ field: SoulField) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(field.title)
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .accessibilityIdentifier("soul.title.\(field.id)")

            Text(field.caption)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            // **One box grows.** Two fixed-height editors left the sheet's own height as dead space
            // under them — a hole the owner could see and nothing could use. The soul document is
            // the long one, so it takes what the pane has above the floor; the persona keeps the
            // fixed height, because it is a sentence or two, not a file.
            TextEditor(text: draft(for: field))
                .font(.system(size: TypeScale.sm, design: .monospaced))
                .scrollContentBackground(.hidden)
                .frame(minHeight: Self.editorHeight,
                       maxHeight: field.id == "soul" ? .infinity : Self.editorHeight)
                .padding(8)
                .background(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .fill(Tokens.surface))
                .overlay(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .stroke(Tokens.border, lineWidth: 1))
                .overlay(alignment: .topLeading) {
                    if (drafts[field.id] ?? "").isEmpty {
                        Text(field.empty)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textDim)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 14)
                            .allowsHitTesting(false)
                    }
                }
                .accessibilityIdentifier("soul.editor.\(field.id)")
        }
    }

    private func draft(for field: SoulField) -> Binding<String> {
        Binding(get: { drafts[field.id] ?? "" }, set: { drafts[field.id] = $0 })
    }

    /// The host's text, read as the sheet opens: not a copy the settings list was already holding,
    /// which can be a roster read old. One field failing does not blank the other — each carries its
    /// own attempt, and the one that failed says so under the editors.
    private func readFresh() async {
        do {
            listing = try await fields()
        } catch {
            // The host's own sentence: a pane that cannot list the documents says so rather than
            // drawing two empty boxes that would read as empty documents.
            failure = error.localizedDescription
            loading = false
            return
        }
        for field in listing {
            do {
                let loaded = try await field.load()
                drafts[field.id] = loaded
                originals[field.id] = loaded
            } catch {
                // The host's sentence, not a paraphrase: a host refusing this names the route it
                // would not take, and that is the thing worth reading.
                originals[field.id] = drafts[field.id]
                failure = error.localizedDescription
            }
        }
        loading = false
    }

    /// Save every field whose text differs from the host's, persona first. The first refusal stops
    /// the rest — a host that would not take the persona has not taken the soul either — and leaves
    /// each field's own text in the editor, so nothing typed is thrown away.
    private func commit() async {
        saving = true
        failure = nil
        for field in listing where drafts[field.id] != originals[field.id] {
            do {
                // What the host stored, which is what the next turn reads — the editor draws that,
                // not the local string that produced it.
                let stored = try await field.save(drafts[field.id] ?? "")
                drafts[field.id] = stored
                originals[field.id] = stored
                saved = true
            } catch {
                failure = error.localizedDescription
                saving = false
                return
            }
        }
        saving = false
    }
}
