import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI

/// What a bot may reach for, on the Mac: the instructions it reads and the skills its harness
/// loads, or its MCP servers.
///
/// The same contract as the phone's sheet — one row per entry, and on an engine host a switch that
/// writes the bot's own config on the host, optimistic and reverted with the host's reason if it
/// refuses — laid out as a Mac panel: a scroll of sections, a sentence under each heading, the
/// counts in the header.
///
/// A host-served bot's sheet used to answer two questions under one heading: it listed the persona
/// and its documents under a title that said *Skills*, left `memory` out whenever the bot had not
/// written it yet, and said nothing at all about the skills its harness was loading (reported with a
/// screenshot, 2026-12-01). Two sections now, because they are two things: **Instructions** is the
/// text the bot reads on its next turn (`GET /v1/bots/{bot}/instructions`), **Skills** is the
/// folders its harness loads (`GET /v1/bots/{bot}/skills`). The title names both, so a list of
/// documents cannot read as a list of skills again.
///
/// Both sections can be **added to**, through the same shared calls the phone uses
/// (`AppModel.addSkill`, `AppModel.addMCPServer`): *Add skill* under the Skills heading, and *Add
/// server* on the MCP pane, which is the host's own record (`GET|POST|PATCH|DELETE
/// /v1/bots/{bot}/mcp-servers`). `env`/`header` values are entered once and never come back — the
/// host answers key names, so a row says "1 key set: TOKEN" and no sheet holds a credential.
struct MacBotToolsSheet: View {
    enum Kind {
        case skills
        case mcp

        var title: String { self == .skills ? "Skills" : "MCP" }
        var symbol: String { self == .skills ? "book.closed" : "puzzlepiece.extension" }

        var explanation: String {
            switch self {
            case .skills:
                return "Skills are the instructions this bot can follow. Turning one off removes it from this bot's own index, so it cannot be reached by name either. Other bots keep theirs."
            case .mcp:
                return "MCP servers give this bot tools from outside Dunebot. Turning one off stops it being started for this bot; the tools it provided disappear on the next turn."
            }
        }
    }

    let bot: Bot
    let kind: Kind
    let model: AppModel

    @Environment(\.dismiss) private var dismiss
    @State private var described: ProfileDescription?
    @State private var failure: String?
    @State private var busy: Set<String> = []
    @State private var isLoading = true
    @State private var query = ""

    /// The persona and the documents, when this bot's instructions are the host's
    /// (`GET|PUT /v1/bots/{bot}/instructions`) rather than a profile the engine reads.
    @State private var instructions: HostInstructions?
    @State private var instructionDraftFailure: String?
    @State private var isSavingInstruction = false

    /// The skills the bot's own harness home holds (`GET /v1/bots/{bot}/skills`), and why that
    /// section could not read them when that is the answer. A different route from the
    /// instructions: a list of the persona is not a list of the folders the harness loads.
    @State private var hostSkills: [HostSkill] = []
    @State private var skillsFailure: String?

    /// The MCP servers this bot's sessions are given (`GET /v1/bots/{bot}/mcp-servers`), and why the
    /// pane could not read them.
    @State private var hostServers: [HostMCPServer] = []
    @State private var serversFailure: String?

    /// One write at a time, per row: the name whose switch or delete is in flight.
    @State private var busySkill: String?
    @State private var busyServer: String?

    /// A refusal from a write — a switch, a delete, an add — said under the list it belongs to. Apart
    /// from the read failures above, because it is about an act, not about a list.
    @State private var writeFailure: String?

    /// The two forms: the shared writes, in a panel of their own.
    @State private var showsNewSkill = false
    @State private var showsNewMCP = false

    /// The shared editor, in a sheet of its own — the same editor the phone opens from a row.
    @State private var showsEditor = false

    /// Whether the Skills pane is the host's instructions editor. `HostRoute.skillsManage` is
    /// `.host` for a bot this daemon serves and `.engine` (the engine's skill index) for a bot it
    /// does not, so this is the table's answer rather than a second guess about the host.
    private var servesInstructions: Bool {
        kind == .skills && model.usesHostInstructions(bot.id)
    }

    /// Whether the MCP pane is the host's own record. The same question and the same table: the
    /// servers a host-served bot runs are `bots/{bot}/harness/mcp-servers.json`, which the turn reads
    /// — so a bot the host serves must not be shown the engine's list, which would be empty.
    private var servesHostMCP: Bool {
        kind == .mcp && model.usesHostInstructions(bot.id)
    }

    /// The sheet's own name. A host-served bot's sheet holds instructions **and** skills, so the
    /// title stops claiming the documents are skills; an engine bot's sheet is still just its
    /// skills, and the MCP sheet is its servers.
    private var heading: String {
        if kind == .mcp { return Kind.mcp.title }
        return servesInstructions ? "Instructions and Skills" : Kind.skills.title
    }

    /// Why this list is short, when the host is the reason (`HostRoute.skillsManage`). A host-served
    /// bot's sheet reads two routes of its own, so the engine's reason does not apply to it.
    private var notice: String? {
        kind == .skills && !servesInstructions ? model.unavailableReason(.skillsManage) : nil
    }

    // MARK: The engine's list

    private var filteredSkills: [ProfileSkill] {
        let all = described?.skills ?? []
        guard !query.isEmpty else { return all }
        return all.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    private var filteredServers: [ProfileMCPServer] {
        let all = described?.mcpServers ?? []
        guard !query.isEmpty else { return all }
        return all.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    private var enabledCount: Int {
        kind == .skills
            ? (described?.skills.filter(\.enabled).count ?? 0)
            : (described?.mcpServers.filter(\.enabled).count ?? 0)
    }

    private var totalCount: Int {
        kind == .skills ? (described?.skills.count ?? 0) : (described?.mcpServers.count ?? 0)
    }

    // MARK: The host's two sections

    /// The rows the Instructions section draws: the persona, `soul` and `memory`, then anything else
    /// the host reported. The three fixed names are listed even when the host has no file for one
    /// yet — `memory` above all, since a pane that omits it reads as a bot that remembers nothing.
    private var instructionRows: [HostInstructionDocument] {
        instructions?.listing ?? []
    }

    /// The Instructions rows the filter leaves. A document a bot always reads is never filtered out,
    /// so typing in the field can not take `memory` out of the list of what the bot remembers.
    private var filteredInstructions: [HostInstructionDocument] {
        let all = instructionRows
        guard !query.isEmpty else { return all }
        let matching = Set(all.filter {
            $0.label.localizedCaseInsensitiveContains(query)
                || $0.name.localizedCaseInsensitiveContains(query)
        }.map(\.name))
        return all.filter {
            HostInstructions.requiredNames.contains($0.name) || matching.contains($0.name)
        }
    }

    private var filteredHostSkills: [HostSkill] {
        guard !query.isEmpty else { return hostSkills }
        return hostSkills.filter {
            $0.name.localizedCaseInsensitiveContains(query)
                || $0.description.localizedCaseInsensitiveContains(query)
        }
    }

    private var filteredHostServers: [HostMCPServer] {
        guard !query.isEmpty else { return hostServers }
        return hostServers.filter {
            $0.name.localizedCaseInsensitiveContains(query)
                || $0.detail.localizedCaseInsensitiveContains(query)
        }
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
            ? "1 skill this bot's harness loads — a folder in its own home, not a document it reads."
            : "\(hostSkills.count) skills this bot's harness loads — folders in its own home, not documents it reads."
    }

    /// The header's second line for a host-served bot: one count per section, so the title's two
    /// halves are both accounted for.
    private var countLine: String {
        let documents = instructionRows.count
        let skills = hostSkills.count
        return "\(documents) document\(documents == 1 ? "" : "s") it reads"
            + " · \(skills) skill\(skills == 1 ? "" : "s") its harness loads"
    }

    /// The header's second line, for whichever kind of bot this sheet is showing: two sections on a
    /// host-served skills bot, the server count on its MCP pane, the engine's own count otherwise.
    private var headerDetail: String {
        if servesInstructions { return countLine }
        if servesHostMCP {
            let on = hostServers.filter(\.enabled).count
            return "\(on) of \(hostServers.count) on for this bot"
        }
        return "\(enabledCount) of \(totalCount) on for this bot"
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let notice {
                Text(notice)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 14)
                    .padding(.bottom, 8)
            }
            Divider()
            if servesInstructions {
                instructionsPane
            } else if servesHostMCP {
                serversPane
            } else if isLoading {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let failure, described == nil {
                VStack(spacing: 12) {
                    Image(systemName: kind.symbol)
                        .font(.system(size: 28, weight: .light))
                        .foregroundStyle(Tokens.textSecondary)
                    Text(failure)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                    Button("Try again") { Task { await load() } }
                    .duneFocusQuiet()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                list
            }
        }
        .frame(width: 560, height: 520)
        .background(Tokens.canvas)
        .task { await load() }
        // The editor is the shared one, unchanged: the Instructions section lists the documents,
        // and editing one is still the pane behind its row.
        .sheet(isPresented: $showsEditor) {
            editorSheet
                .duneSheetChrome()
        }
        // Adding a skill: the shared write (`AppModel.addSkill`), in a panel of its own. The form
        // checks the name as it is typed — `SkillNameRule`, which is the route's rule in the route's
        // words — and prints the host's sentence if the host refuses anyway.
        .sheet(isPresented: $showsNewSkill) {
            MacNewSkillForm(botName: bot.displayName) { name, summary, prose in
                do {
                    let made = try await model.addSkill(name: name, description: summary,
                                                       body: prose, for: bot.id)
                    // Re-read rather than insert the row returned: the list is the host's, and a
                    // locally-built row could show a description the file does not have.
                    await loadSetup()
                    return made
                } catch {
                    writeFailure = Self.sentence(error)
                    throw error
                }
            }
            .duneSheetChrome()
        }
        // Adding an MCP server: the same shared write, from the same draft the phone fills in. The
        // values go one way — the answer carries key names, so nothing here can redraw a credential.
        .sheet(isPresented: $showsNewMCP) {
            MacNewMCPForm(botName: bot.displayName) { draft in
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
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(systemName: kind.symbol)
                .foregroundStyle(Tokens.textSecondary)
            VStack(alignment: .leading, spacing: 1) {
                Text("\(heading) · \(bot.displayName)")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                Text(headerDetail)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .monospacedDigit()
            }
            Spacer()
            TextField("Filter", text: $query)
                .textFieldStyle(.roundedBorder)
                .frame(width: 150)
            Button {
                Task { await load() }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.plain)
            .help("Reload from the host")
            .duneFocusQuiet()
            Button("Done") { dismiss() }
                .keyboardShortcut(.defaultAction)
                .duneFocusQuiet()
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
    }

    // MARK: A host-served bot: instructions, then skills

    /// Two sections, two routes. **Instructions** is what the bot reads (`/instructions`), **Skills**
    /// is what its harness loads (`/skills`). Neither is a switch: a document is text the bot
    /// follows and a skill is a folder in its own home, so a row here opens the first for editing and
    /// the second is printed as the host answered it.
    @ViewBuilder
    private var instructionsPane: some View {
        if instructions == nil && isLoading {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    sectionHeading("Instructions",
                                   footer: "What \(bot.displayName) reads on its next turn: the persona, "
                                       + "then the documents behind it. Open one to edit it — a save is "
                                       + "read on the next message, not this one.")

                    if instructions != nil {
                        ForEach(filteredInstructions) { document in
                            instructionRow(document)
                        }
                    } else {
                        // The two sections read two routes, and one failing must not blank the
                        // other: this one says why it is empty, and the Skills section below is
                        // still read.
                        Text("Couldn't read these instructions. "
                             + (instructionDraftFailure ?? "The host did not answer."))
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 16)
                            .padding(.bottom, 8)
                    }

                    sectionHeading("Skills", footer: skillsFooter,
                                   addTitle: "Add skill", addIdentifier: "skills.add",
                                   add: {
                                       writeFailure = nil
                                       showsNewSkill = true
                                   })

                    if filteredHostSkills.isEmpty {
                        Text(skillsEmptySentence)
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(skillsFailure == nil ? Tokens.textSecondary : Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.horizontal, 16)
                            .padding(.bottom, 10)
                    } else {
                        ForEach(filteredHostSkills) { skill in
                            skillRow(skill)
                        }
                    }

                    if let writeFailure {
                        sheetFailure(writeFailure)
                    }
                }
                .padding(.bottom, 12)
            }
        }
    }

    /// One heading: a small label and the sentence that says what its rows are. Instructions first,
    /// always — the sheet reads top to bottom in the order the host reads it.
    ///
    /// A heading may carry the ＋ for its own resource: adding a skill belongs to the Skills heading,
    /// just as adding a server belongs to the MCP pane's, so the verb sits where the rows are.
    private func sectionHeading(_ title: String, footer: String,
                                addTitle: String? = nil,
                                addIdentifier: String? = nil,
                                add: (() -> Void)? = nil) -> some View {
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                    .textCase(.uppercase)
                    .tracking(0.6)
                    .foregroundStyle(Tokens.textSecondary)
                Text(footer)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if let add, let addTitle {
                Button(addTitle, action: add)
                    .accessibilityIdentifier(addIdentifier ?? "section.add")
                    .duneFocusQuiet()
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 14)
        .padding(.bottom, 6)
    }

    /// One document: its name and its size. `present` is what separates "208 characters" from "not
    /// written yet" — the same distinction the host's answer makes, so an empty document is never
    /// printed as a document with no content worth reading.
    private func instructionRow(_ document: HostInstructionDocument) -> some View {
        Button {
            showsEditor = true
        } label: {
            HStack(spacing: 10) {
                Image(systemName: document.isPersona ? "person.text.rectangle" : "doc.text")
                    .font(.system(size: 13))
                    .foregroundStyle(Tokens.textSecondary)
                    .frame(width: 20)

                VStack(alignment: .leading, spacing: 1) {
                    Text(document.isPersona ? "Persona" : document.label)
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)
                    Text(document.present
                         ? "\(document.chars) characters"
                         : "not written yet — this document is empty")
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.textDim)
                        .monospacedDigit()
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                if let error = document.error {
                    Text(error)
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.danger)
                        .lineLimit(1)
                }

                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(Tokens.textDim)
            }
            .padding(.horizontal, 16)
            .frame(height: 40)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .overlay(alignment: .bottom) { Divider().opacity(0.35) }
        .duneFocusQuiet()
        .accessibilityIdentifier("instructionRow-\(document.name)")
    }

    /// One skill: its name, the one line its `SKILL.md` says about itself when it says anything, and
    /// the switch that sets it aside.
    ///
    /// The switch is drawn from the host's `enabled` and moves only when the host has answered — a
    /// skill that is off still has its directory and its text (the marker inside is renamed
    /// `SKILL.md.disabled`), so this is the same reversible act the phone's row performs, through the
    /// same `AppModel.setSkill`. A description the file does not have is never invented: no
    /// description means the name alone.
    private func skillRow(_ skill: HostSkill) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 1) {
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
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            Toggle("", isOn: Binding(
                get: { skill.enabled },
                set: { wanted in Task { await setHostSkill(skill, enabled: wanted) } }
            ))
            .labelsHidden()
            .toggleStyle(.switch)
            .disabled(busySkill != nil)
            .opacity(busySkill == skill.name ? 0.5 : 1)
            .help(skill.enabled ? "On — click to set it aside for the next turn"
                                : "Off — click to load it again")
            .accessibilityIdentifier("skillToggle-\(skill.name)")
            .duneFocusQuiet()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 7)
        .overlay(alignment: .bottom) { Divider().opacity(0.35) }
        .accessibilityIdentifier("skillRow-\(skill.name)")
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
            }
        } catch {
            writeFailure = Self.sentence(error)
        }
        busySkill = nil
    }

    // MARK: A host-served bot: its MCP servers

    /// The servers this bot's next session is given, with a switch and a way to remove one.
    ///
    /// Nothing here is optimistic: the switch draws `server.enabled`, which is the **host's** answer,
    /// so it moves when the host has accepted and not before. Empty is an ordinary answer — a bot
    /// that has never had a server — so it gets a sentence, not an error.
    private var serversPane: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                sectionHeading("MCP servers", footer: serversFooter,
                               addTitle: "Add server", addIdentifier: "mcp.add",
                               add: {
                                   writeFailure = nil
                                   showsNewMCP = true
                               })

                if filteredHostServers.isEmpty {
                    Text(serversEmptySentence)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(serversFailure == nil ? Tokens.textSecondary : Tokens.danger)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 16)
                        .padding(.bottom, 10)
                } else {
                    ForEach(filteredHostServers) { server in
                        serverRow(server)
                    }
                }

                if let writeFailure {
                    sheetFailure(writeFailure)
                        .padding(.horizontal, 16)
                        .padding(.top, 8)
                }
            }
            .padding(.bottom, 12)
        }
    }

    /// One server: its name, what it connects to, the **keys** it is given credentials under, a
    /// switch for "off", and a control that deletes the entry.
    ///
    /// No value is printed and none could be: the host answers `env_keys`/`header_keys`, never a
    /// value, so `secretSummary` is a count and some key names.
    private func serverRow(_ server: HostMCPServer) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 1) {
                Text(server.name)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Text(server.detail)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(2)
                if let secrets = server.secretSummary {
                    Text(secrets)
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.textDim)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 8)

            Button {
                Task { await removeServer(server) }
            } label: {
                Image(systemName: "trash")
            }
            .buttonStyle(.plain)
            .disabled(busyServer != nil)
            .help("Remove \(server.name) from this bot's record")
            .accessibilityIdentifier("mcpDelete-\(server.name)")
            .duneFocusQuiet()

            Toggle("", isOn: Binding(
                get: { server.enabled },
                set: { wanted in Task { await setHostServer(server, enabled: wanted) } }
            ))
            .labelsHidden()
            .toggleStyle(.switch)
            .disabled(busyServer != nil)
            .opacity(busyServer == server.name ? 0.5 : 1)
            .help(server.enabled ? "On — click to take it out of the next session"
                                 : "Off — click to give it back")
            .accessibilityIdentifier("mcpToggle-\(server.name)")
            .duneFocusQuiet()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 7)
        .overlay(alignment: .bottom) { Divider().opacity(0.35) }
        .accessibilityIdentifier("mcpRow-\(server.name)")
    }

    /// What the pane says with no rows: two different nothings, said differently.
    private var serversEmptySentence: String {
        if let serversFailure {
            return "Couldn't read this bot's MCP servers. \(serversFailure)"
        }
        return "\(bot.displayName) has no MCP servers recorded on this host yet."
    }

    /// The footer says the thing ACP makes true: a server is given to a session once.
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

    /// `DELETE` — the entry leaves the record, so the row leaves the list. The list is re-read rather
    /// than filtered locally: the host's count is the one that is true.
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
    /// Not a replacement view — the list is still there and still true; only that one act did not
    /// happen.
    private func sheetFailure(_ sentence: String) -> some View {
        Label(sentence, systemImage: "exclamationmark.triangle")
            .font(TypeScale.font(TypeScale.sm))
            .foregroundStyle(Tokens.danger)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("tools.writeFailure")
    }

    /// The shared editor, in a sheet of its own: this pane's Instructions section is the table of
    /// contents, and editing happens where it always has — the rows, and the box under them.
    @ViewBuilder
    private var editorSheet: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Image(systemName: "doc.text")
                    .foregroundStyle(Tokens.textSecondary)
                Text("Instructions · \(bot.displayName)")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                Spacer()
                Button("Done") { showsEditor = false }
                    .keyboardShortcut(.defaultAction)
                    .duneFocusQuiet()
            }
            .padding(.horizontal, 16)
            .frame(height: 52)

            Divider()

            if let instructions {
                InstructionsEditor(persona: instructions.persona,
                                   documents: instructions.documents,
                                   isSaving: isSavingInstruction,
                                   failure: instructionDraftFailure) { name, text in
                    Task { await saveInstruction(name: name, text: text) }
                }
            } else {
                Text(instructionDraftFailure ?? "These instructions could not be read.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(width: 560, height: 460)
        .background(Tokens.canvas)
    }

    // MARK: Reading and writing

    /// The two sections read two routes, and one failing must not blank the other: a host that
    /// cannot answer `/skills` still has instructions worth reading, and a host with no instructions
    /// still loads skills. Each section carries its own sentence.
    private func loadSetup() async {
        isLoading = instructions == nil
        instructionDraftFailure = nil
        skillsFailure = nil
        do {
            instructions = try await model.instructions(for: bot.id)
        } catch {
            instructionDraftFailure = Self.sentence(error)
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
    /// the heading rather than blanking a pane that has nothing else on it.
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

    private func saveInstruction(name: String?, text: String) async {
        isSavingInstruction = true
        instructionDraftFailure = nil
        do {
            _ = try await model.saveInstruction(text, name: name, for: bot.id)
            // Read back rather than patching the local copy: the route's answer is the document as
            // the host stored it (trimmed size, `present`, the file's own timestamp).
            instructions = try await model.instructions(for: bot.id)
        } catch {
            instructionDraftFailure = Self.sentence(error)
        }
        isSavingInstruction = false
    }

    /// The host's own sentence for a refusal, or the transport's if there was no route answer.
    private static func sentence(_ error: Error) -> String {
        if let localized = error as? LocalizedError, let description = localized.errorDescription {
            return description
        }
        return error.localizedDescription
    }

    // MARK: The engine's list

    private var list: some View {
        VStack(spacing: 0) {
            Text(kind.explanation)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 16)
                .padding(.vertical, 10)

            if let failure {
                Label(failure, systemImage: "exclamationmark.triangle")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(.orange)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .padding(.bottom, 8)
            }

            Divider()

            ScrollView {
                LazyVStack(spacing: 0) {
                    if kind == .skills {
                        ForEach(filteredSkills) { skill in
                            row(title: skill.title, detail: skill.name, isOn: skill.enabled,
                                busy: busy.contains(skill.name)) { wanted in
                                await setSkill(skill, enabled: wanted)
                            }
                        }
                    } else {
                        ForEach(filteredServers) { server in
                            row(title: server.name, detail: server.transport, isOn: server.enabled,
                                busy: busy.contains(server.name)) { wanted in
                                await setServer(server, enabled: wanted)
                            }
                        }
                    }
                }
            }
        }
    }

    private func row(title: String, detail: String, isOn: Bool, busy: Bool,
                     action: @escaping (Bool) async -> Void) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 1) {
                Text(title)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                Text(detail)
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textSecondary)
            }
            Spacer(minLength: 8)
            Toggle("", isOn: Binding(get: { isOn }, set: { wanted in
                Task { await action(wanted) }
            }))
            .labelsHidden()
            .toggleStyle(.switch)
            .disabled(busy)
            .opacity(busy ? 0.5 : 1)
            .help(isOn ? "On for \(bot.displayName) — click to turn off" : "Off — click to turn on")
            .duneFocusQuiet()
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 7)
        .overlay(alignment: .bottom) { Divider().opacity(0.35) }
    }

    private func setSkill(_ skill: ProfileSkill, enabled: Bool) async {
        guard let current = described else { return }
        var next = current
        if let index = next.skills.firstIndex(where: { $0.name == skill.name }) {
            next.skills[index].enabled = enabled
        }
        described = next
        busy.insert(skill.name)
        failure = nil
        do {
            try await model.setSkill(skill.name, enabled: enabled, for: bot.id, using: current)
        } catch {
            described = current
            failure = error.localizedDescription
        }
        busy.remove(skill.name)
    }

    private func setServer(_ server: ProfileMCPServer, enabled: Bool) async {
        guard let current = described else { return }
        var next = current
        if let index = next.mcpServers.firstIndex(where: { $0.name == server.name }) {
            next.mcpServers[index].enabled = enabled
        }
        described = next
        busy.insert(server.name)
        failure = nil
        do {
            try await model.setMCPServer(server.name, enabled: enabled, for: bot.id, using: current)
        } catch {
            described = current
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
        isLoading = described == nil
        failure = nil
        do {
            var current = try await model.describeBot(bot.id)
            // `skills.manage` is the engine's index; a host with no engine has none, and its reason
            // is drawn under the header instead of a list that would silently be the bot's own
            // folder only.
            if kind == .skills, model.isAvailable(.skillsManage) {
                // `profiles.describe` only knows the bot's own folder; the hub's list is the real index.
                let available = Set(try await model.availableSkills(bot.id))
                var merged = current.skills
                let known = Set(merged.map(\.name))
                merged.append(contentsOf: available.subtracting(known).sorted()
                    .map { ProfileSkill(name: $0, enabled: true) })
                current.skills = merged
                    .map { ProfileSkill(name: $0.name, enabled: available.contains($0.name)) }
                    .sorted { $0.name < $1.name }
            }
            described = current
        } catch {
            failure = error.localizedDescription
        }
        isLoading = false
    }
}
