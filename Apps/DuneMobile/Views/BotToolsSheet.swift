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
/// **Instructions** is the text the bot reads on its next turn, **Skills** is the directories its
/// harness loads, and **MCP** is the servers its sessions are given. The title names what is inside,
/// so a list of documents cannot read as a list of skills again.
///
/// A switch is not cosmetic, and it means the same thing on both kinds of host: off is off for the
/// next turn, not hidden-and-still-callable.
///
/// - **A host-served skill** is off when its `SKILL.md` has been renamed to `SKILL.md.disabled` —
///   the harness's own rule for what it loads, so nothing has to be taught to respect a flag.
/// - **A host-served MCP server** is off when the host leaves it out of the array it sends on
///   `session/new`. ACP hands a session its servers once, so that reaches the bot's *next* session;
///   the footer says so rather than implying a switch can reach back into a running turn.
///
/// Neither write is optimistic: the switch draws `skill.enabled` / `server.enabled`, which are the
/// **host's** answers, so it moves when the host has accepted and not before. A refusal leaves the row
/// where it was and prints the host's own sentence under the list.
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

    /// The MCP servers this bot's sessions are given (`GET /v1/bots/{bot}/mcp-servers`), and the
    /// sentence for a host that could not answer.
    @State private var hostServers: [HostMCPServer] = []
    @State private var serversFailure: String?
    /// One switch at a time, per row: the name whose write is in flight.
    @State private var busySkill: String?
    @State private var busyServer: String?
    /// A switch the host refused. Apart from the read failures above, because it is about an act,
    /// not about a list.
    @State private var writeFailure: String?
    @State private var showNewSkill = false
    @State private var showNewServer = false

    /// Whether the Skills pane is the host's instructions editor — the table's answer
    /// (`HostRoute.skillsManage`), not a second guess about the host.
    private var servesInstructions: Bool {
        kind == .skills && model.usesHostInstructions(bot.id)
    }

    /// Whether the MCP pane is the host's own record. Same question, same table: the servers a
    /// host-served bot runs are `bots/{bot}/harness/mcp-servers.json`, which the turn reads.
    private var servesHostMCP: Bool {
        kind == .mcp && model.usesHostInstructions(bot.id)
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
                } else if servesHostMCP {
                    serversPane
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
                // One item, two controls. A `ToolbarItemGroup` whose first member is conditional
                // collapsed on macOS and left the sheet with no way out (see `BotRoutinesSheet`,
                // reported 2026-11-16), so Done must never depend on whether the other button drew.
                ToolbarItem(placement: .topBarTrailing) {
                    HStack(spacing: 14) {
                        if canAddSkill {
                            Button {
                                writeFailure = nil
                                showNewSkill = true
                            } label: {
                                Image(systemName: "plus")
                            }
                            .accessibilityLabel("Add skill")
                            .accessibilityIdentifier("skills.add")
                            .duneFocusQuiet()
                        }
                        // The same ＋ for the MCP pane: a host-served bot's servers are this host's
                        // record, and adding one is a write it performs. Two different resources,
                        // two different forms — the sheet the ＋ opens is chosen by `kind`.
                        if canAddServer {
                            Button {
                                writeFailure = nil
                                showNewServer = true
                            } label: {
                                Image(systemName: "plus")
                            }
                            .accessibilityLabel("Add MCP server")
                            .accessibilityIdentifier("mcp.add")
                            .duneFocusQuiet()
                        }
                        Button("Done") { dismiss() }
                        .accessibilityIdentifier("tools.done")
                        .duneFocusQuiet()
                    }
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
        // Creating a skill is a write the host performs: the form collects three fields, and the route
        // answers the row it wrote or the sentence that refused it.
        .sheet(isPresented: $showNewSkill) {
            NewSkillSheet(botName: bot.displayName) { name, summary, prose in
                do {
                    let made = try await model.addSkill(name: name, description: summary,
                                                       body: prose, for: bot.id)
                    // Re-read rather than insert the row returned: the list is the host's, and a
                    // locally-built row could show a description the file does not have.
                    await load()
                    return made
                } catch {
                    // The host's sentence, under the list it belongs to as well as in the form: a
                    // refusal must survive the sheet being dismissed.
                    writeFailure = Self.sentence(error)
                    throw error
                }
            }
            .duneSheetChrome()
        }
        // Adding an MCP server is the same kind of write, from the same shared client call. The form
        // sends `env`/header values once; the host never answers them, so the row that lands holds
        // their key names and no value to redraw.
        .sheet(isPresented: $showNewServer) {
            NewMCPServerSheet(botName: bot.displayName) { draft in
                do {
                    let made = try await model.addMCPServer(draft, for: bot.id)
                    await loadServers()
                    return made
                } catch {
                    writeFailure = Self.sentence(error)
                    throw error
                }
            }
            .duneSheetChrome()
        }
        // A long list owns the sheet's own drag gesture; this strip does not (see `duneSwipeToDismiss`).
        .duneSwipeToDismiss()
    }

    /// A host-served bot can be given a new skill: its skills are files this host writes, and the
    /// route is the one that decides whether a name is one it will take.
    private var canAddSkill: Bool { servesInstructions }

    /// And a new MCP server, for the same reason: its servers are this host's record.
    private var canAddServer: Bool { servesHostMCP }

    // MARK: A host-served bot: instructions, then skills

    /// Two sections, two routes. **Instructions** is what the bot reads (`/instructions`), **Skills**
    /// is what its harness loads (`/skills`). The first is text the bot follows and is edited in the
    /// shared editor; the second is a directory in the bot's own folder, and a switch renames one file
    /// in it.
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
                if let writeFailure {
                    sheetFailure(writeFailure)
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

    /// One skill: its name, the one line its `SKILL.md` says about itself when it says anything, and
    /// whether the harness loads it.
    ///
    /// The switch reads the host's `enabled`, so it does not move until the host has answered; the row
    /// dims while its write is in flight. A skill with no description is printed as its name alone —
    /// a sentence this sheet made up would be indistinguishable from the file's own.
    private func skillRow(_ skill: HostSkill) -> some View {
        Toggle(isOn: Binding(
            get: { skill.enabled },
            set: { wanted in Task { await setHostSkill(skill, enabled: wanted) } }
        )) {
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
                if !skill.enabled {
                    Text("off — its SKILL.md is set aside, so the next turn does not load it")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .disabled(busySkill != nil)
        .opacity(busySkill == skill.name ? 0.5 : 1)
        .duneFocusQuiet()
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
        let total = hostSkills.count == 1
            ? "1 skill this bot's harness loads."
            : "\(hostSkills.count) skills this bot's harness loads."
        let off = hostSkills.filter { !$0.enabled }.count
        guard off > 0 else { return total }
        return off == 1 ? "\(total) One is off." : "\(total) \(off) are off."
    }

    /// One switch write. The host renames the marker file and answers the row it read back; the list
    /// takes that answer rather than the finger's, so what is drawn is what is on disk.
    private func setHostSkill(_ skill: HostSkill, enabled: Bool) async {
        busySkill = skill.name
        writeFailure = nil
        do {
            let updated = try await model.setSkill(skill.name, enabled: enabled, for: bot.id)
            if let index = hostSkills.firstIndex(where: { $0.name == skill.name }) {
                hostSkills[index] = updated
            } else {
                hostSkills.append(updated)
            }
        } catch {
            writeFailure = Self.sentence(error)
        }
        busySkill = nil
    }

    // MARK: A host-served bot: its MCP servers

    /// Each server its next session is given, with a switch. Empty is an ordinary answer — a bot that
    /// has never had one — so it gets a sentence, not an error.
    private var serversPane: some View {
        List {
            Section {
                if hostServers.isEmpty {
                    Text(serversEmptySentence)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(serversFailure == nil ? Tokens.textSecondary : Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    ForEach(hostServers) { server in
                        serverRow(server)
                            // Deleting is not switching off: it removes the entry from the bot's
                            // record, so it is a swipe with a word on it, not a switch beside one.
                            .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                                Button(role: .destructive) {
                                    Task { await removeServer(server) }
                                } label: {
                                    Label("Delete", systemImage: "trash")
                                }
                                .accessibilityIdentifier("mcpDelete-\(server.name)")
                                .duneFocusQuiet()
                            }
                    }
                }
                if let writeFailure {
                    sheetFailure(writeFailure)
                }
            } header: {
                Text("MCP servers")
            } footer: {
                Text(serversFooter)
                    .font(TypeScale.font(TypeScale.sm))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .listStyle(.insetGrouped)
        .refreshable { await load() }
    }

    private func serverRow(_ server: HostMCPServer) -> some View {
        Toggle(isOn: Binding(
            get: { server.enabled },
            set: { wanted in Task { await setHostServer(server, enabled: wanted) } }
        )) {
            VStack(alignment: .leading, spacing: 2) {
                Text(server.name)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Text(server.detail)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(2)
                // The keys, never the values: the host holds them, and a row that printed one would
                // be a second copy of a credential on a phone.
                if let secrets = server.secretSummary {
                    Text(secrets)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                }
            }
        }
        .disabled(busyServer != nil)
        .opacity(busyServer == server.name ? 0.5 : 1)
        .duneFocusQuiet()
        .accessibilityIdentifier("mcpRow-\(server.name)")
    }

    private var serversEmptySentence: String {
        if let serversFailure {
            return "Couldn't read this bot's MCP servers. \(serversFailure)"
        }
        return "\(bot.displayName) has no MCP servers recorded on this host yet."
    }

    private var serversFooter: String {
        guard !hostServers.isEmpty else {
            return "This host keeps a bot's MCP servers beside its binding, and hands them to the "
                 + "agent when it opens a session."
        }
        let on = hostServers.filter(\.enabled).count
        return "\(on) of \(hostServers.count) on. A change is picked up when the bot's next session "
             + "opens — an agent is given its servers once, at the start of a session."
    }

    private func setHostServer(_ server: HostMCPServer, enabled: Bool) async {
        busyServer = server.name
        writeFailure = nil
        do {
            let updated = try await model.setMCPServer(server.name, enabled: enabled, for: bot.id)
            if let index = hostServers.firstIndex(where: { $0.name == server.name }) {
                hostServers[index] = updated
            }
        } catch {
            writeFailure = Self.sentence(error)
        }
        busyServer = nil
    }

    /// `DELETE` — the entry leaves the bot's record, so the row leaves the list. The list is re-read
    /// rather than filtered locally: the host's answer is the count that is true.
    private func removeServer(_ server: HostMCPServer) async {
        busyServer = server.name
        writeFailure = nil
        do {
            try await model.deleteMCPServer(server.name, for: bot.id)
            await loadServers()
        } catch {
            writeFailure = Self.sentence(error)
        }
        busyServer = nil
    }

    /// A refused write, said under the list it belongs to: the host's own sentence, and nothing else.
    /// Not a `ContentUnavailableView` — the list is still there and still true; only that one act did
    /// not happen.
    private func sheetFailure(_ sentence: String) -> some View {
        Label(sentence, systemImage: "exclamationmark.triangle")
            .font(TypeScale.font(TypeScale.sm))
            .foregroundStyle(Tokens.danger)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("tools.writeFailure")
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
        if servesHostMCP {
            await loadServers()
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

    /// The MCP list is its own route and its own failure: a host that cannot answer it says so under
    /// the heading rather than blanking a sheet that has nothing else on it.
    private func loadServers() async {
        isLoading = hostServers.isEmpty
        serversFailure = nil
        do {
            hostServers = try await model.mcpServers(for: bot.id)
        } catch {
            hostServers = []
            serversFailure = Self.sentence(error)
        }
        isLoading = false
    }
}

/// The Add skill form: three fields and one button.
///
/// The name is checked here only for being non-empty. Every rule — lowercase, hyphens, uniqueness — is
/// the route's, and it answers with a sentence. Two validators would be two chances to disagree, and
/// the only one that matters is the one the file on disk obeys.
private struct NewSkillSheet: View {
    let botName: String
    let create: (String, String, String) async throws -> HostSkill

    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var summary = ""
    @State private var prose = ""
    @State private var failure: String?
    @State private var isSaving = false

    private var canSave: Bool {
        !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isSaving
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("release-notes", text: $name)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("newSkill.name")
                } header: {
                    Text("Name")
                } footer: {
                    Text("Lowercase letters, digits and single hyphens, starting and ending with a "
                         + "letter or digit. It becomes the folder the skill lives in, and the name "
                         + "\(botName) reaches for.")
                        .font(TypeScale.font(TypeScale.sm))
                }

                Section {
                    TextField("What it is for, in one line", text: $summary)
                        .accessibilityIdentifier("newSkill.description")
                } header: {
                    Text("Description")
                } footer: {
                    Text("The line the Skills list prints under the name. Leave it empty and the list "
                         + "shows the name alone.")
                        .font(TypeScale.font(TypeScale.sm))
                }

                Section {
                    TextField("How \(botName) should use it…", text: $prose, axis: .vertical)
                        .lineLimit(6...12)
                        .accessibilityIdentifier("newSkill.body")
                } header: {
                    Text("Instructions (optional)")
                }

                if let failure {
                    Section {
                        Label(failure, systemImage: "exclamationmark.triangle")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("newSkill.failure")
                    }
                }
            }
            .navigationTitle("Add skill")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    HStack(spacing: 14) {
                        if isSaving {
                            ProgressView().controlSize(.small)
                        }
                        Button("Add") { Task { await save() } }
                            .disabled(!canSave)
                            .accessibilityIdentifier("newSkill.add")
                            .duneFocusQuiet()
                    }
                }
            }
        }
        .duneSwipeToDismiss()
    }

    private func save() async {
        isSaving = true
        failure = nil
        do {
            _ = try await create(name.trimmingCharacters(in: .whitespacesAndNewlines), summary, prose)
            // The list is re-read by the caller; closing is all this sheet has left to do.
            dismiss()
        } catch {
            if let localized = error as? LocalizedError, let description = localized.errorDescription {
                failure = description
            } else {
                failure = error.localizedDescription
            }
        }
        isSaving = false
    }
}

/// The Add MCP server form: a transport, the fields that transport needs, and optional key/value
/// rows for its credentials.
///
/// The body is not assembled here. It is `MCPServerDraft.payload` (DuneKit), the same value the Mac's
/// form sends, so the two apps cannot add two slightly different entries. The picker decides which
/// fields exist: `stdio` takes a command and its arguments, `http` takes a URL, and only the chosen
/// one is drawn — a field that is not on screen cannot be sent by accident.
///
/// `env` and `headers` are **write-only**. Their values travel in the request and are never answered:
/// the host keeps them in a 0600 file and reports their key names, so after a save this form has
/// nothing to redraw them from, and nothing here tries. The row that lands says "1 key set: TOKEN".
private struct NewMCPServerSheet: View {
    let botName: String
    let create: (MCPServerDraft) async throws -> HostMCPServer

    @Environment(\.dismiss) private var dismiss
    @State private var draft = MCPServerDraft()
    @State private var failure: String?
    @State private var isSaving = false

    private var canSave: Bool { draft.isReady && !isSaving }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("github", text: $draft.name)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("newServer.name")
                } header: {
                    Text("Name")
                } footer: {
                    Text("Lowercase letters, digits and single hyphens, starting and ending with a "
                         + "letter or digit. It is the name \(botName) calls this server by.")
                        .font(TypeScale.font(TypeScale.sm))
                }

                Section {
                    // A segmented picker: two transports, and the form under it follows the choice.
                    Picker("Transport", selection: $draft.transport) {
                        ForEach(MCPServerDraft.Transport.allCases, id: \.self) { transport in
                            Text(transport.rawValue).tag(transport)
                        }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("newServer.transport")
                    .duneFocusQuiet()
                } header: {
                    Text("Transport")
                } footer: {
                    Text(draft.transport.label)
                        .font(TypeScale.font(TypeScale.sm))
                }

                if draft.transport == .stdio {
                    Section {
                        TextField("npx", text: $draft.command)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .accessibilityIdentifier("newServer.command")
                        TextField("The command's arguments, one per line",
                                  text: $draft.args, axis: .vertical)
                            .lineLimit(2...6)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .accessibilityIdentifier("newServer.args")
                    } header: {
                        Text("Command")
                    } footer: {
                        Text("The program this host runs to start the server, and what it is given — "
                             + "for example `npx` with `-y` and `server-github`.")
                            .font(TypeScale.font(TypeScale.sm))
                    }
                    variables("Environment", rows: $draft.env, keyHint: "TOKEN",
                              footer: "Passed to the command as its environment. The value is sent "
                                  + "once and never read back — the host keeps it and shows the key only.")
                } else {
                    Section {
                        TextField("https://mcp.example.com/mcp", text: $draft.url)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .keyboardType(.URL)
                            .accessibilityIdentifier("newServer.url")
                    } header: {
                        Text("URL")
                    } footer: {
                        Text("The address this host calls. It starts with `http://` or `https://`.")
                            .font(TypeScale.font(TypeScale.sm))
                    }
                    variables("Headers", rows: $draft.headers, keyHint: "Authorization",
                              footer: "Sent with every request. The value is sent once and never "
                                  + "read back — the host keeps it and shows the key only.")
                }

                if let failure {
                    Section {
                        Label(failure, systemImage: "exclamationmark.triangle")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("newServer.failure")
                    }
                }
            }
            .navigationTitle("Add MCP server")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    HStack(spacing: 14) {
                        if isSaving {
                            ProgressView().controlSize(.small)
                        }
                        Button("Add") { Task { await save() } }
                            .disabled(!canSave)
                            .accessibilityIdentifier("newServer.add")
                            .duneFocusQuiet()
                    }
                }
            }
        }
        .duneSwipeToDismiss()
    }

    /// One block of key/value rows, with a delete per row and a button to add one. The rows are
    /// `MCPServerDraft.Variable`, so what the form edits is exactly what the payload is built from.
    @ViewBuilder
    private func variables(_ title: String, rows: Binding<[MCPServerDraft.Variable]>,
                           keyHint: String, footer: String) -> some View {
        Section {
            ForEach(rows) { $row in
                HStack(spacing: 8) {
                    TextField(keyHint, text: $row.key)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .font(TypeScale.mono(TypeScale.sm))
                    Divider().frame(height: 18)
                    // A `SecureField`: a credential typed into a phone should not be readable over a
                    // shoulder. It is never filled back in — the host does not send values.
                    SecureField("value", text: $row.value)
                        .font(TypeScale.mono(TypeScale.sm))
                }
            }
            .onDelete { offsets in
                rows.wrappedValue.remove(atOffsets: offsets)
            }
            Button {
                rows.wrappedValue.append(MCPServerDraft.Variable())
            } label: {
                Label("Add key", systemImage: "plus.circle")
            }
            .duneFocusQuiet()
        } header: {
            Text("\(title) (optional)")
        } footer: {
            Text(footer)
                .font(TypeScale.font(TypeScale.sm))
        }
    }

    private func save() async {
        isSaving = true
        failure = nil
        do {
            _ = try await create(draft)
            // The caller re-reads the list; closing is all this sheet has left to do. Nothing is
            // kept: the values are not in the answer, so there is nothing to restore.
            dismiss()
        } catch {
            if let localized = error as? LocalizedError, let description = localized.errorDescription {
                failure = description
            } else {
                failure = error.localizedDescription
            }
        }
        isSaving = false
    }
}
