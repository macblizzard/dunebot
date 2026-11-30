import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI

/// What a bot may reach for: its skills, and its MCP servers.
///
/// One sheet for both because the question is the same — *what does this bot have* — and the answer
/// differs only in what a row is called. A toggle is not cosmetic: it rewrites the bot's own config on
/// the host, so a switch here survives a relaunch, applies to the next turn, and applies to this bot
/// alone. The sheet says that much rather than leaving it to be discovered.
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

    /// Whether the Skills pane is the host's instructions editor — the table's answer
    /// (`HostRoute.skillsManage`), not a second guess about the host.
    private var servesInstructions: Bool {
        kind == .skills && model.usesHostInstructions(bot.id)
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

    var body: some View {
        NavigationStack {
            Group {
                if isLoading {
                    ProgressView().controlSize(.large)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let failure, description == nil {
                    ContentUnavailableView {
                        Label("Couldn't read this bot's \(kind.title.lowercased())", systemImage: kind.symbol)
                    } description: {
                        Text(failure)
                    } actions: {
                        Button("Try again") { Task { await load() } }
                        .duneFocusQuiet()
                    }
                } else if servesInstructions {
                    instructionsPane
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
            .navigationTitle(kind.title)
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
                    .accessibilityLabel("Refresh \(kind.title)")
                    .duneFocusQuiet()
                }
            }
        }
        .task { await load() }
        // A long list owns the sheet's own drag gesture; this strip does not (see `duneSwipeToDismiss`).
        .duneSwipeToDismiss()
    }

    /// The host's instructions: the persona and the named documents, read and written through
    /// `/v1/bots/{bot}/instructions`. No toggles — there is no index to turn an entry off in here;
    /// a document is text the bot follows, and the way to change that is to edit it.
    @ViewBuilder
    private var instructionsPane: some View {
        if let instructions {
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text("\(bot.displayName)'s persona and the documents behind it. What you save is "
                         + "what the bot reads on its next turn.")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)

                    InstructionsEditor(persona: instructions.persona,
                                       documents: instructions.documents,
                                       isSaving: isSavingInstruction,
                                       failure: instructionFailure) { name, text in
                        Task { await saveInstruction(name: name, text: text) }
                    }
                }
                .padding(16)
            }
        } else if isLoading {
            ProgressView().controlSize(.large)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ContentUnavailableView {
                Label("Couldn't read these instructions", systemImage: kind.symbol)
            } description: {
                Text(instructionFailure ?? "The host did not answer.")
            } actions: {
                Button("Try again") { Task { await loadInstructions() } }
                    .duneFocusQuiet()
            }
        }
    }

    private func loadInstructions() async {
        isLoading = instructions == nil
        instructionFailure = nil
        do {
            instructions = try await model.instructions(for: bot.id)
        } catch {
            instructionFailure = Self.sentence(error)
        }
        isLoading = false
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
            await loadInstructions()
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
}
