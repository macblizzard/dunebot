import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI

/// What a bot has: the instructions it reads, the skills it can reach for, and its MCP servers.
///
/// The Skills sheet answered three questions under one heading. On an engine host it was a list of
/// skills with a switch each; on a host-served bot it was the persona and its documents — under a
/// title that said *Skills*, with `memory` missing whenever the bot had not written one yet, and with
/// nothing at all about the skills its harness was loading (reported with a screenshot, 2026-12-01).
/// Two headings now, because they are two different things: **Instructions** is the text the bot
/// reads on its next turn, **Skills** is the directories its harness loads. The title names both, so
/// a list of documents cannot read as a list of skills again.
///
/// A toggle is not cosmetic: on an engine host it rewrites the bot's own config, so a switch here
/// survives a relaunch, applies to the next turn, and applies to this bot alone. A host-served bot's
/// skills have no switch — they are files in its own folder, listed by the host's skills route, and
/// turning one off is not a thing that route can do.
struct BotToolsSheet: View {
    enum Kind {
        case skills
        case mcp

        var title: String {
            switch self {
            case .skills: return "Skills"
            case .mcp: return "MCP"
            }
        }

        var symbol: String {
            switch self {
            case .skills: return "book.closed"
            case .mcp: return "puzzlepiece.extension"
            }
        }

        /// What "off" means. Never "hidden and still callable" — it is off.
        var explanation: String {
            switch self {
            case .skills:
                return "Skills are the instructions this bot can follow. Turning one off removes it from the bot's own index, so it cannot be reached by name either. Other bots keep theirs."
            case .mcp:
                return "MCP servers give this bot tools from outside Dunebot. Turning one off stops it being started for this bot; the tools it provided disappear on the next turn."
            }
        }
    }

    let bot: Bot
    let kind: Kind
    let model: AppModel
    @Environment(\.dismiss) private var dismiss

    @State private var description: ProfileDescription?
    @State private var failure: String?
    @State private var busy: Set<String> = []
    @State private var isLoading = true

    /// The persona and the documents, when this bot's instructions are the host's
    /// (`GET|PUT /v1/bots/{bot}/instructions`) rather than a profile the engine reads.
    @State private var instructions: HostInstructions?
    @State private var instructionFailure: String?
    @State private var isSavingInstruction = false
    /// The skills the bot's own harness home holds (`GET /v1/bots/{bot}/skills`), and why the section
    /// could not read them when that is the answer.
    @State private var hostSkills: [HostSkill] = []
    @State private var skillsFailure: String?
    @State private var showInstructions = false

    /// Whether the Skills pane is the host's instructions editor — the table's answer
    /// (`HostRoute.skillsManage`), not a second guess about the host.
    private var servesInstructions: Bool {
        kind == .skills && model.usesHostInstructions(bot.id)
    }

    /// The sheet's own name. A host-served bot's sheet holds instructions **and** skills, so the title
    /// stops claiming the documents are skills; an engine bot's sheet is still just its skills.
    private var title: String {
        if kind == .mcp { return Kind.mcp.title }
        return servesInstructions ? "Instructions and Skills" : Kind.skills.title
    }

    private var skills: [ProfileSkill] { description?.skills ?? [] }

    /// What an empty list means here. On a host with no engine it is not "nothing installed" — a
    /// bot's skills are the engine's own index (`HostRoute.skillsManage` is `.engineOnly`), so the
    /// honest sentence is the table's reason instead of an empty shelf.
    private var emptySentence: String {
        if kind == .skills, let why = model.unavailableReason(.skillsManage) { return why }
        return kind == .skills
            ? "\(bot.displayName) has no skills of its own yet."
            : "\(bot.displayName) has no MCP servers configured."
    }
    private var servers: [ProfileMCPServer] { description?.mcpServers ?? [] }

    private var isEmpty: Bool {
        kind == .skills ? skills.isEmpty : servers.isEmpty
    }

    /// The rows the Instructions section draws: the persona, `soul` and `memory`, then anything else
    /// the host reported. The three fixed names are listed even when the host has no file for one yet
    /// — `memory` above all, since a pane that omits it reads as a bot that remembers nothing.
    private var instructionRows: [HostInstructionDocument] {
        instructions?.listing ?? []
    }

    var body: some View {
        NavigationStack {
            Group {
                if isLoading {
                    ProgressView().controlSize(.large)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if servesInstructions {
                    setupPane
                } else if let failure, description == nil {
                    ContentUnavailableView {
                        Label("Couldn't read this bot's \(kind.title.lowercased())", systemImage: kind.symbol)
                    } description: {
                        Text(failure)
                    } actions: {
                        Button("Try again") { Task { await load() } }
                        .duneFocusQuiet()
                    }
                } else if isEmpty {
                    ContentUnavailableView {
                        Label("Nothing installed", systemImage: kind.symbol)
                    } description: {
                        Text(emptySentence)
                    }
                } else {
                    list
                }
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                    .duneFocusQuiet()
                }
                ToolbarItem(placement: .topBarLeading) {
                    Button {
                        Task { await load() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .accessibilityLabel("Refresh \(title)")
                    .duneFocusQuiet()
                }
            }
        }
        .task { await load() }
        // The editor is the shared one, unchanged: the phone lists the documents, and editing one is
        // still the pane behind this sheet's tap.
        .sheet(isPresented: $showInstructions) {
            instructionsEditor
                .duneSheetChrome()
        }
        // A long list owns the sheet's own drag gesture; this strip does not (see `duneSwipeToDismiss`).
        .duneSwipeToDismiss()
    }

    // MARK: A host-served bot: instructions, then skills

    /// Two sections, two routes. **Instructions** is what the bot reads (`/instructions`), **Skills**
    /// is what its harness loads (`/skills`). Neither is a toggle: a document is text the bot follows,
    /// a skill is a directory in its own folder, and this sheet edits the first and lists the second.
    private var setupPane: some View {
        List {
            Section {
                if instructions == nil {
                    // The two sections read two routes, and one failing must not blank the other:
                    // this one says why it is empty, and the Skills section below is still read.
                    Text("Couldn't read these instructions. \(instructionFailure ?? "The host did not answer.")")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    ForEach(instructionRows) { document in
                        instructionRow(document)
                    }
                }
            } header: {
                Text("Instructions")
            } footer: {
                Text("What \(bot.displayName) reads on its next turn: the persona, then the documents "
                     + "behind it. Tap one to edit it — a save is read on the next message, not this one.")
                    .font(TypeScale.font(TypeScale.sm))
            }

            Section {
                if hostSkills.isEmpty {
                    Text(skillsEmptySentence)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(skillsFailure == nil ? Tokens.textSecondary : Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    ForEach(hostSkills) { skill in
                        skillRow(skill)
                    }
                }
            } header: {
                Text("Skills")
            } footer: {
                Text(skillsFooter)
                    .font(TypeScale.font(TypeScale.sm))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .listStyle(.insetGrouped)
        .refreshable { await load() }
    }

    /// One document: its name and its size. `present` is what separates "208 characters" from "not
    /// written yet" — the same distinction the host's answer makes, so an empty document is never
    /// printed as a document with no content worth reading.
    private func instructionRow(_ document: HostInstructionDocument) -> some View {
        Button {
            showInstructions = true
        } label: {
            HStack(spacing: 10) {
                Image(systemName: document.isPersona ? "person.text.rectangle" : "doc.text")
                    .font(.system(size: 13))
                    .foregroundStyle(Tokens.textMuted)
                    .frame(width: 22)

                VStack(alignment: .leading, spacing: 2) {
                    Text(document.isPersona ? "Persona" : document.label)
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)
                    Text(document.present
                         ? "\(document.chars) characters"
                         : "not written yet — this document is empty")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .monospacedDigit()
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(Tokens.textDim)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
        .accessibilityIdentifier("instructionRow-\(document.name)")
    }

    /// One skill: its name, and the one line its `SKILL.md` says about itself when it says anything.
    /// A skill with no description is printed as its name alone — a sentence this sheet made up would
    /// be indistinguishable from the file's own.
    private func skillRow(_ skill: HostSkill) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(skill.name)
                .font(TypeScale.font(TypeScale.md, weight: .medium))
                .foregroundStyle(Tokens.textPrimary)
            if !skill.description.isEmpty {
                Text(skill.description)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 1)
        .accessibilityIdentifier("skillRow-\(skill.name)")
    }

    /// What the Skills section says with no rows. Two different nothings, said differently: the host
    /// listed none, or the host could not answer at all.
    private var skillsEmptySentence: String {
        if let skillsFailure {
            return "Couldn't read this bot's skills. \(skillsFailure)"
        }
        return "\(bot.displayName) has no skills in its harness folder yet."
    }

    private var skillsFooter: String {
        guard !hostSkills.isEmpty else {
            return "Skills are the folders this bot's harness loads from its own home on the host."
        }
        return hostSkills.count == 1
            ? "1 skill this bot's harness loads."
            : "\(hostSkills.count) skills this bot's harness loads."
    }

    /// The shared editor, in a sheet of its own: the phone's list is a table of contents, and editing
    /// happens where it always has.
    private var instructionsEditor: some View {
        NavigationStack {
            Group {
                if let instructions {
                    InstructionsEditor(persona: instructions.persona,
                                       documents: instructions.documents,
                                       isSaving: isSavingInstruction,
                                       failure: instructionFailure) { name, text in
                        Task { await saveInstruction(name: name, text: text) }
                    }
                } else {
                    ProgressView().controlSize(.large)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .navigationTitle("Instructions")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { showInstructions = false }
                    .duneFocusQuiet()
                }
            }
        }
    }

    private func saveInstruction(name: String?, text: String) async {
        isSavingInstruction = true
        instructionFailure = nil
        do {
            _ = try await model.saveInstruction(text, name: name, for: bot.id)
            instructions = try await model.instructions(for: bot.id)
        } catch {
            instructionFailure = Self.sentence(error)
        }
        isSavingInstruction = false
    }

    /// The host's own sentence for a refusal, or the transport's when there was no route answer.
    private static func sentence(_ error: Error) -> String {
        if let localized = error as? LocalizedError, let description = localized.errorDescription {
            return description
        }
        return error.localizedDescription
    }

    // MARK: An engine bot: one list, one switch per row

    private var list: some View {
        List {
            Section {
                Text(kind.explanation)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }

            if let failure {
                Section {
                    Label(failure, systemImage: "exclamationmark.triangle")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(.orange)
                }
            }

            Section {
                if kind == .skills {
                    ForEach(skills) { skill in
                        toggle(title: skill.title,
                               detail: skill.name,
                               isOn: skill.enabled,
                               busy: busy.contains(skill.name)) { wanted in
                            await setSkill(skill, enabled: wanted)
                        }
                    }
                } else {
                    ForEach(servers) { server in
                        toggle(title: server.name,
                               detail: server.transport,
                               isOn: server.enabled,
                               busy: busy.contains(server.name)) { wanted in
                            await setServer(server, enabled: wanted)
                        }
                    }
                }
            } footer: {
                Text(kind == .skills
                     ? "\(skills.filter(\.enabled).count) of \(skills.count) on for this bot — a skill this host cannot run is listed but never on."
                     : "\(servers.filter(\.enabled).count) of \(servers.count) on for this bot.")
                    .font(TypeScale.font(TypeScale.sm))
            }
        }
        .listStyle(.insetGrouped)
        .refreshable { await load() }
    }

    private func toggle(title: String, detail: String, isOn: Bool, busy: Bool,
                        toggle action: @escaping (Bool) async -> Void) -> some View {
        Toggle(isOn: Binding(get: { isOn }, set: { wanted in
            Task { await action(wanted) }
        })) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                Text(detail)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }
        }
        .disabled(busy)
        .opacity(busy ? 0.5 : 1)
        .duneFocusQuiet()
    }

    private func setSkill(_ skill: ProfileSkill, enabled: Bool) async {
        guard let current = description else { return }
        // Optimistic: the switch moves now, and moves back if the host refuses.
        var next = current
        if let index = next.skills.firstIndex(where: { $0.name == skill.name }) {
            next.skills[index].enabled = enabled
        }
        description = next
        busy.insert(skill.name)
        failure = nil
        do {
            try await model.setSkill(skill.name, enabled: enabled, for: bot.id, using: current)
        } catch {
            description = current
            failure = error.localizedDescription
        }
        busy.remove(skill.name)
    }

    private func setServer(_ server: ProfileMCPServer, enabled: Bool) async {
        guard let current = description else { return }
        var next = current
        if let index = next.mcpServers.firstIndex(where: { $0.name == server.name }) {
            next.mcpServers[index].enabled = enabled
        }
        description = next
        busy.insert(server.name)
        failure = nil
        do {
            try await model.setMCPServer(server.name, enabled: enabled, for: bot.id, using: current)
        } catch {
            description = current
            failure = error.localizedDescription
        }
        busy.remove(server.name)
    }

    private func load() async {
        if servesInstructions {
            await loadSetup()
            return
        }
        isLoading = description == nil
        failure = nil
        do {
            var described = try await model.describeBot(bot.id)
            // The hub's index is the engine's; with none, the bot's own folder is all there is and
            // `emptySentence` says why it is empty.
            if kind == .skills, model.isAvailable(.skillsManage) {
                // `profiles.describe` only knows the skills sitting in the bot's own folder — one or
                // two on this host. The full index is the hub's list, which the host has already
                // filtered by what is disabled and by what this platform can run.
                let available = Set(try await model.availableSkills(bot.id))
                var merged: [ProfileSkill] = described.skills
                let known = Set(merged.map(\.name))
                merged.append(contentsOf: available.subtracting(known)
                    .sorted()
                    .map { ProfileSkill(name: $0, enabled: true) })
                described.skills = merged.map { skill in
                    ProfileSkill(name: skill.name, enabled: available.contains(skill.name))
                }.sorted { $0.name < $1.name }
            }
            description = described
        } catch {
            failure = error.localizedDescription
        }
        isLoading = false
    }

    /// The two sections read two routes, and one failing must not blank the other: a host that cannot
    /// answer `/skills` still has instructions worth reading, and a host with no instructions still
    /// loads skills. Each section carries its own sentence.
    private func loadSetup() async {
        isLoading = instructions == nil
        instructionFailure = nil
        skillsFailure = nil
        do {
            instructions = try await model.instructions(for: bot.id)
        } catch {
            instructionFailure = Self.sentence(error)
            instructions = nil
        }
        do {
            hostSkills = try await model.skills(for: bot.id)
        } catch {
            hostSkills = []
            skillsFailure = Self.sentence(error)
        }
        isLoading = false
    }
}
