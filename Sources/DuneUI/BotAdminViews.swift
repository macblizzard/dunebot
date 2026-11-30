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
/// **What Create sends.** `onCreate(name, description, face)` reaches `AppModel.addBot`, which POSTs
/// the host's own `POST /v1/bots` with `name`, the description as the binding's `persona`, and the
/// driver and model the new bot will run (the first driver the host reports as installed, and the
/// driver's own default model). None of that needs a relay socket: a host with no engine answers the
/// route, which is the whole point — this sheet used to reach `profiles.create` over the relay and
/// could only ever answer "not connected". There is deliberately **no** connected pre-condition
/// here: the gate is whether the host answers, and the host's own sentence is what a refusal shows.
public struct AddBotSheet: View {
    private let onCreate: (String, String, BotFaceChoice?) async throws -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var description = ""
    @State private var face: BotFaceChoice?
    @State private var busy = false
    @State private var failure: String?

    public init(onCreate: @escaping (String, String, BotFaceChoice?) async throws -> Void) {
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

    private func create() async {
        busy = true
        failure = nil
        do {
            try await onCreate(normalised,
                               description.trimmingCharacters(in: .whitespacesAndNewlines),
                               face)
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

// MARK: - SOUL.md

/// The bot's soul — its `SOUL.md`, which on a Dunebot host *is* the persona — loaded from the host
/// and written back to it.
///
/// `save` answers with the text the host now holds, not with nothing: the sheet draws the host's
/// copy of what was just written (it may have been trimmed or capped) and stays open, so "saved"
/// is something the reader can see rather than something they have to reopen the sheet to check. A
/// refusal is the host's own sentence, shown unchanged — a `422` on a name, a `409` on a symlink.
///
/// A turn that is already running keeps the soul it started with; the next one reads this text.
/// The footnote says that instead of letting the owner wonder.
public struct SoulEditorSheet: View {
    private let botName: String
    private let load: () async throws -> String
    private let save: (String) async throws -> String

    @Environment(\.dismiss) private var dismiss
    @State private var text = ""
    @State private var original = ""
    @State private var loading = true
    @State private var saving = false
    @State private var failure: String?
    @State private var saved = false

    public init(botName: String,
                load: @escaping () async throws -> String,
                save: @escaping (String) async throws -> String) {
        self.botName = botName
        self.load = load
        self.save = save
    }

    private var dirty: Bool { text != original }

    public var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 0) {
                if loading {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    TextEditor(text: $text)
                        .font(.system(size: TypeScale.sm, design: .monospaced))
                        .scrollContentBackground(.hidden)
                        .padding(12)
                        .background(Tokens.canvas)
                    Text(saved
                         ? "Saved — this is the text \(botName) reads on its next turn."
                         : "A turn already running keeps the soul it started with; the next turn reads this.")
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
                        .padding(.horizontal, 14)
                        .padding(.bottom, 8)
                }
            }
            .navigationTitle("SOUL.md · \(botName)")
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

    /// The host's text, read as the sheet opens: not a copy the settings list was already holding,
    /// which can be a roster read old.
    private func readFresh() async {
        do {
            let loaded = try await load()
            text = loaded
            original = loaded
            failure = nil
        } catch {
            // The host's sentence, not a paraphrase: an engine-free host refusing this names the
            // route it would not take, and that is the thing worth reading.
            failure = error.localizedDescription
        }
        loading = false
    }

    private func commit() async {
        saving = true
        failure = nil
        do {
            // What the host stored, which is what the next turn reads — the editor draws that, not
            // the local string that produced it.
            let stored = try await save(text)
            text = stored
            original = stored
            saved = true
        } catch {
            failure = error.localizedDescription
        }
        saving = false
    }
}
