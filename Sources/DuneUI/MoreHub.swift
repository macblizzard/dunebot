import Foundation
import SwiftUI
import DuneKit

/// The reader's pinned artifacts, kept per device in `UserDefaults`.
public final class ArtifactPins: ObservableObject {
    @Published public private(set) var ids: Set<String>
    private let defaults: UserDefaults
    private let key = "dunebot.more.pinnedArtifacts"

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let saved = defaults.stringArray(forKey: key) ?? []
        self.ids = Set(saved)
    }

    public func contains(_ artifact: HostArtifact) -> Bool { ids.contains(artifact.id) }

    public func toggle(_ artifact: HostArtifact) {
        if ids.contains(artifact.id) { ids.remove(artifact.id) } else { ids.insert(artifact.id) }
        defaults.set(Array(ids), forKey: key)
    }
}

/// The More hub: the visible front door for Jobs, Usage, Status, Tasks, Artifacts and Settings.
public struct MoreHubView: View {
    private let loadRoutines: () async throws -> [BotRoutine]
    private let botName: (String) -> String
    private let setRoutinePaused: (BotRoutine, Bool) async throws -> Void
    private let runRoutineNow: (BotRoutine) async throws -> Void
    private let deleteRoutine: (BotRoutine) async throws -> Void
    private let loadUsage: () async throws -> HostUsageSummary
    private let loadStatus: () async throws -> HostStatusReport
    private let loadTasks: () async throws -> [HostTask]
    private let addTask: (String, String?) async throws -> HostTask
    private let setTaskDone: (String, Bool) async throws -> Void
    private let deleteTask: (String) async throws -> Void
    private let loadArtifacts: () async throws -> [HostArtifact]
    private let openSettings: () -> Void
    private let embedded: Bool

    @Environment(\.dismiss) private var dismiss
    @StateObject private var pins = ArtifactPins()
    @State private var search = ""
    @State private var recentArtifacts: [HostArtifact] = []

    public init(loadRoutines: @escaping () async throws -> [BotRoutine],
                botName: @escaping (String) -> String,
                setPaused: @escaping (BotRoutine, Bool) async throws -> Void,
                runNow: @escaping (BotRoutine) async throws -> Void,
                deleteRoutine: @escaping (BotRoutine) async throws -> Void,
                loadUsage: @escaping () async throws -> HostUsageSummary,
                loadStatus: @escaping () async throws -> HostStatusReport,
                loadTasks: @escaping () async throws -> [HostTask],
                addTask: @escaping (String, String?) async throws -> HostTask,
                setTaskDone: @escaping (String, Bool) async throws -> Void,
                deleteTask: @escaping (String) async throws -> Void,
                loadArtifacts: @escaping () async throws -> [HostArtifact],
                openSettings: @escaping () -> Void,
                embedded: Bool = false) {
        self.loadRoutines = loadRoutines
        self.botName = botName
        self.setRoutinePaused = setPaused
        self.runRoutineNow = runNow
        self.deleteRoutine = deleteRoutine
        self.loadUsage = loadUsage
        self.loadStatus = loadStatus
        self.loadTasks = loadTasks
        self.addTask = addTask
        self.setTaskDone = setTaskDone
        self.deleteTask = deleteTask
        self.loadArtifacts = loadArtifacts
        self.openSettings = openSettings
        self.embedded = embedded
    }

    private enum Route: Hashable { case jobs, usage, status, tasks, artifacts }

    private struct Tile: Identifiable {
        let id: String
        let title: String
        let subtitle: String
        let symbol: String
        let tint: Color
        let route: Route?
        let keywords: String
    }

    private var tiles: [Tile] {
        [
            Tile(id: "jobs", title: "Jobs", subtitle: "Scheduled jobs & history", symbol: "clock.arrow.circlepath", tint: Tokens.accent, route: .jobs, keywords: "jobs routines schedules cron"),
            Tile(id: "usage", title: "Usage", subtitle: "Tokens & cost by day", symbol: "chart.bar.fill", tint: Tokens.success, route: .usage, keywords: "usage tokens cost spend models"),
            Tile(id: "status", title: "Status", subtitle: "Host health & recent logs", symbol: "waveform.path.ecg", tint: Tokens.warning, route: .status, keywords: "status health logs host diagnostics"),
            Tile(id: "tasks", title: "Tasks", subtitle: "Shared to-do list", symbol: "checklist", tint: Tokens.accent, route: .tasks, keywords: "tasks todo checklist"),
            Tile(id: "artifacts", title: "Artifacts", subtitle: "Files bots produced", symbol: "shippingbox.fill", tint: Tokens.accent, route: .artifacts, keywords: "artifacts files images outputs pins"),
            Tile(id: "settings", title: "Settings", subtitle: "Host, bots & app", symbol: "gearshape.fill", tint: Tokens.textSecondary, route: nil, keywords: "settings preferences connect"),
        ]
    }

    private var filteredTiles: [Tile] {
        let q = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return tiles }
        return tiles.filter { $0.title.lowercased().contains(q) || $0.keywords.contains(q) }
    }

    public var body: some View {
        if embedded {
            content
        } else {
            NavigationStack {
                content
                    .navigationTitle("More")
                    .inlineSheetTitle()
                    .sheetSizing(minWidth: 440, minHeight: 560)
                    .toolbar {
                        ToolbarItem(placement: .confirmationAction) {
                            Button("Done") { dismiss() }
                                .duneFocusQuiet()
                                .accessibilityIdentifier("more.done")
                        }
                    }
            }
            .background(Tokens.canvas)
            .task { await loadRecentArtifacts() }
        }
    }

    private var content: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                searchField
                if !recentArtifacts.isEmpty {
                    pinnedShelf
                }
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 12) {
                    ForEach(filteredTiles) { tile in
                        tileView(tile)
                    }
                }
                if filteredTiles.isEmpty {
                    Text("No tile matches “\(search)”.")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textTertiary)
                        .padding(.top, 8)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
        }
        .background(Tokens.canvas)
        .navigationDestination(for: Route.self) { route in
            switch route {
            case .jobs:
                JobsHubSheet(load: loadRoutines, botName: botName,
                             setPaused: setRoutinePaused, runNow: runRoutineNow,
                             delete: deleteRoutine, embedded: true)
                    .navigationTitle("Jobs")
            case .usage:
                UsagePage(load: loadUsage).navigationTitle("Usage")
            case .status:
                StatusPage(load: loadStatus).navigationTitle("Status")
            case .tasks:
                TasksPage(load: loadTasks, add: addTask, setDone: setTaskDone, delete: deleteTask)
                    .navigationTitle("Tasks")
            case .artifacts:
                ArtifactsPage(load: loadArtifacts, pins: pins).navigationTitle("Artifacts")
            }
        }
    }

    private var searchField: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(Tokens.textMuted)
            TextField("Search the hub", text: $search)
            if !search.isEmpty {
                Button {
                    search = ""
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(Tokens.textTertiary)
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel("Clear hub search")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .background(Tokens.surface.opacity(0.7), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Tokens.border.opacity(0.6), lineWidth: 0.5))
    }

    private func tileView(_ tile: Tile) -> some View {
        Group {
            if let route = tile.route {
                NavigationLink(value: route) { tileLabel(tile) }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
            } else {
                Button {
                    dismiss()
                    openSettings()
                } label: {
                    tileLabel(tile)
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
            }
        }
    }

    private func tileLabel(_ tile: Tile) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Image(systemName: tile.symbol)
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(tile.tint)
                .frame(width: 34, height: 34, alignment: .leading)
            Text(tile.title)
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
            Text(tile.subtitle)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(14)
        .frame(maxWidth: .infinity, minHeight: 126, alignment: .topLeading)
        .background(Tokens.surface.opacity(0.72), in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Tokens.border.opacity(0.55), lineWidth: 0.5))
    }

    private var pinnedShelf: some View {
        let pinned = recentArtifacts.filter { pins.contains($0) }
        let shown = pinned.isEmpty ? Array(recentArtifacts.prefix(4)) : Array(pinned.prefix(6))
        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(pinned.isEmpty ? "LIVE ARTIFACT TILES" : "PINNED ARTIFACTS")
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                    .tracking(0.6)
                    .foregroundStyle(Tokens.textMuted)
                Spacer()
                NavigationLink(value: Route.artifacts) {
                    Text("See all")
                        .font(TypeScale.font(TypeScale.sm, weight: .medium))
                        .foregroundStyle(Tokens.accentText)
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 10) {
                    ForEach(shown) { artifact in
                        NavigationLink(value: Route.artifacts) {
                            VStack(alignment: .leading, spacing: 5) {
                                Image(systemName: artifactSymbol(artifact.kind))
                                    .font(.system(size: 17, weight: .medium))
                                    .foregroundStyle(Tokens.accent)
                                Text(artifact.name)
                                    .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                                    .foregroundStyle(Tokens.textPrimary)
                                    .lineLimit(1)
                                Text("\(botName(artifact.bot)) · \(artifactKindLabel(artifact.kind))")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textMuted)
                                    .lineLimit(1)
                            }
                            .padding(11)
                            .frame(width: 148, alignment: .leading)
                            .background(Tokens.surface.opacity(0.8), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Tokens.border.opacity(0.5), lineWidth: 0.5))
                        }
                        .buttonStyle(.plain)
                        .duneFocusQuiet()
                    }
                }
            }
        }
    }

    private func loadRecentArtifacts() async {
        recentArtifacts = (try? await loadArtifacts()) ?? []
    }
}

/// The host's token and cost story: 7/30/90 days, a bar chart, per-model and per-bot rows.
public struct UsagePage: View {
    private let load: () async throws -> HostUsageSummary
    @State private var summary: HostUsageSummary?
    @State private var days = 30
    @State private var failure: String?
    @State private var loading = false

    public init(load: @escaping () async throws -> HostUsageSummary) { self.load = load }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Picker("Range", selection: $days) {
                    Text("7 days").tag(7)
                    Text("30 days").tag(30)
                    Text("90 days").tag(90)
                }
                .pickerStyle(.segmented)
                .duneFocusQuiet()
                if let failure {
                    Text(failure).font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.danger)
                }
                if loading, summary == nil {
                    ProgressView("Reading usage…")
                }
                if let summary {
                    kpiRow(summary)
                    let window = Array(summary.daily.suffix(days))
                    usageChart(window)
                    if !summary.models.isEmpty {
                        blockTitle("BY MODEL")
                        ForEach(summary.models.prefix(10)) { row in
                            HStack {
                                Text(row.model).font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.textPrimary).lineLimit(1)
                                Spacer()
                                Text("\(tokenText(row.totalTokens)) · \(costText(row.costUSD))")
                                    .font(TypeScale.font(TypeScale.sm))
                                    .foregroundStyle(Tokens.textSecondary)
                                    .monospacedDigit()
                            }
                        }
                    }
                    if !summary.bots.isEmpty {
                        blockTitle("BY BOT")
                        ForEach(summary.bots) { row in
                            HStack {
                                Text(row.bot.capitalized).font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.textPrimary).lineLimit(1)
                                Spacer()
                                Text("\(tokenText(row.total.totalTokens)) · \(costText(row.total.costUSD))")
                                    .font(TypeScale.font(TypeScale.sm))
                                    .foregroundStyle(Tokens.textSecondary)
                                    .monospacedDigit()
                            }
                        }
                    }
                }
            }
            .padding(16)
        }
        .background(Tokens.canvas)
        .task { await reload() }
        .refreshable { await reload() }
    }

    private func blockTitle(_ text: String) -> some View {
        Text(text)
            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
            .tracking(0.6)
            .foregroundStyle(Tokens.textMuted)
            .padding(.top, 4)
    }

    private func kpiRow(_ summary: HostUsageSummary) -> some View {
        HStack(spacing: 10) {
            kpi("Tokens", tokenText(windowTokens(summary)))
            kpi("Cost", costText(windowCost(summary)))
            kpi("Turns", "\(windowTurns(summary))")
        }
    }

    private func kpi(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label.uppercased())
                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                .foregroundStyle(Tokens.textMuted)
            Text(value)
                .font(TypeScale.font(TypeScale.lg, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .lineLimit(1)
                .minimumScaleFactor(0.7)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.surface.opacity(0.75), in: RoundedRectangle(cornerRadius: 13, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(Tokens.border.opacity(0.5), lineWidth: 0.5))
    }

    private func windowRows(_ summary: HostUsageSummary) -> [UsageDayRow] { Array(summary.daily.suffix(days)) }
    private func windowTokens(_ s: HostUsageSummary) -> Int { windowRows(s).reduce(0) { $0 + $1.totalTokens } }
    private func windowTurns(_ s: HostUsageSummary) -> Int { windowRows(s).reduce(0) { $0 + $1.turns } }
    private func windowCost(_ s: HostUsageSummary) -> Double? {
        let costs = windowRows(s).compactMap(\.costUSD)
        return costs.isEmpty ? nil : costs.reduce(0, +)
    }

    private func usageChart(_ rows: [UsageDayRow]) -> some View {
        let maxValue = max(1, rows.map(\.totalTokens).max() ?? 1)
        return VStack(alignment: .leading, spacing: 8) {
            blockTitle("TOKENS BY DAY")
            if rows.isEmpty {
                Text("No turns recorded in this range yet.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textTertiary)
            } else {
                GeometryReader { geo in
                    let barWidth = max(2, (geo.size.width - CGFloat(max(0, rows.count - 1)) * 2) / CGFloat(max(1, rows.count)))
                    HStack(alignment: .bottom, spacing: 2) {
                        ForEach(rows) { row in
                            RoundedRectangle(cornerRadius: 2, style: .continuous)
                                .fill(Tokens.accent.opacity(0.85))
                                .frame(width: barWidth, height: max(2, geo.size.height * CGFloat(row.totalTokens) / CGFloat(maxValue)))
                                .frame(maxHeight: .infinity, alignment: .bottom)
                                .accessibilityLabel("\(row.day): \(tokenText(row.totalTokens))")
                        }
                    }
                }
                .frame(height: 110)
                if let first = rows.first?.day, let last = rows.last?.day {
                    HStack {
                        Text(first).font(TypeScale.font(TypeScale.caption)).foregroundStyle(Tokens.textTertiary)
                        Spacer()
                        Text(last).font(TypeScale.font(TypeScale.caption)).foregroundStyle(Tokens.textTertiary)
                    }
                }
            }
        }
    }

    private func tokenText(_ n: Int) -> String {
        if n >= 1_000_000 { return String(format: "%.1fM", Double(n) / 1_000_000) }
        if n >= 1_000 { return String(format: "%.1fk", Double(n) / 1_000) }
        return "\(n)"
    }

    private func costText(_ value: Double?) -> String {
        guard let value else { return "—" }
        return String(format: "$%.2f", value)
    }

    private func reload() async {
        loading = true
        failure = nil
        do { summary = try await load() } catch { failure = error.localizedDescription }
        loading = false
    }
}

/// The host's health, counts and newest audit records.
public struct StatusPage: View {
    private let load: () async throws -> HostStatusReport
    @State private var report: HostStatusReport?
    @State private var failure: String?

    public init(load: @escaping () async throws -> HostStatusReport) { self.load = load }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if let failure {
                    Text(failure).font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.danger)
                }
                if let report {
                    HStack(spacing: 10) {
                        stat("Host", "Healthy", tone: Tokens.success)
                        stat("Version", report.version, tone: Tokens.textPrimary)
                    }
                    HStack(spacing: 10) {
                        stat("Bots", "\(report.bots)", tone: Tokens.textPrimary)
                        stat("Routines", "\(report.routines)", tone: Tokens.textPrimary)
                        stat("Open tasks", "\(report.tasksOpen)", tone: Tokens.textPrimary)
                    }
                    Text("RECENT ACTIVITY")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .tracking(0.6)
                        .foregroundStyle(Tokens.textMuted)
                        .padding(.top, 4)
                    if report.logs.isEmpty {
                        Text("No audit records in this process yet.")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textTertiary)
                    } else {
                        ForEach(Array(report.logs.enumerated()), id: \.offset) { _, line in
                            Text(line)
                                .font(.system(size: 11, design: .monospaced))
                                .foregroundStyle(Tokens.textSecondary)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(8)
                                .background(Tokens.surface.opacity(0.55), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                        }
                    }
                } else if failure == nil {
                    ProgressView("Checking the host…")
                }
            }
            .padding(16)
        }
        .background(Tokens.canvas)
        .task { await reload() }
        .refreshable { await reload() }
    }

    private func stat(_ label: String, _ value: String, tone: Color) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label.uppercased()).font(TypeScale.font(TypeScale.caption, weight: .semibold)).foregroundStyle(Tokens.textMuted)
            Text(value).font(TypeScale.font(TypeScale.md, weight: .semibold)).foregroundStyle(tone).lineLimit(1)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.surface.opacity(0.75), in: RoundedRectangle(cornerRadius: 13, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 13, style: .continuous).strokeBorder(Tokens.border.opacity(0.5), lineWidth: 0.5))
    }

    private func reload() async {
        failure = nil
        do { report = try await load() } catch { failure = error.localizedDescription }
    }
}

/// A shared to-do list synced through the host.
public struct TasksPage: View {
    private let load: () async throws -> [HostTask]
    private let add: (String, String?) async throws -> HostTask
    private let setDone: (String, Bool) async throws -> Void
    private let delete: (String) async throws -> Void
    @State private var tasks: [HostTask] = []
    @State private var newTitle = ""
    @State private var failure: String?
    @State private var busy = false

    public init(load: @escaping () async throws -> [HostTask],
                add: @escaping (String, String?) async throws -> HostTask,
                setDone: @escaping (String, Bool) async throws -> Void,
                delete: @escaping (String) async throws -> Void) {
        self.load = load; self.add = add; self.setDone = setDone; self.delete = delete
    }

    public var body: some View {
        List {
            Section {
                HStack(spacing: 8) {
                    TextField("Add a task", text: $newTitle)
                        .onSubmit { Task { await addTask() } }
                    Button {
                        Task { await addTask() }
                    } label: {
                        Image(systemName: "plus.circle.fill").font(.system(size: 22))
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .disabled(newTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
                    .accessibilityLabel("Add task")
                }
            }
            if let failure {
                Section { Text(failure).font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.danger) }
            }
            Section("Open") {
                if openTasks.isEmpty {
                    Text("Nothing open.").font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.textTertiary)
                }
                ForEach(openTasks) { task in taskRow(task) }
            }
            if !doneTasks.isEmpty {
                Section("Done") {
                    ForEach(doneTasks) { task in taskRow(task) }
                }
            }
        }
        .listStyle(.plain)
        .background(Tokens.canvas)
        .task { await reload() }
        .refreshable { await reload() }
    }

    private var openTasks: [HostTask] { tasks.filter { !$0.done } }
    private var doneTasks: [HostTask] { tasks.filter(\.done) }

    private func taskRow(_ task: HostTask) -> some View {
        HStack(spacing: 10) {
            Button {
                Task {
                    do {
                        try await setDone(task.id, !task.done)
                        await reload()
                    } catch { failure = error.localizedDescription }
                }
            } label: {
                Image(systemName: task.done ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 18))
                    .foregroundStyle(task.done ? Tokens.success : Tokens.textMuted)
            }
            .buttonStyle(.plain)
            .duneFocusQuiet()
            .accessibilityLabel(task.done ? "Mark not done" : "Mark done")
            Text(task.title)
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(task.done ? Tokens.textMuted : Tokens.textPrimary)
                .strikethrough(task.done)
            Spacer(minLength: 6)
            if let bot = task.bot, !bot.isEmpty {
                Text(bot.capitalized).font(TypeScale.font(TypeScale.caption)).foregroundStyle(Tokens.textMuted)
            }
            Button {
                Task {
                    do {
                        try await delete(task.id)
                        await reload()
                    } catch { failure = error.localizedDescription }
                }
            } label: {
                Image(systemName: "trash").foregroundStyle(Tokens.textTertiary)
            }
            .buttonStyle(.plain)
            .duneFocusQuiet()
            .accessibilityLabel("Delete task")
        }
    }

    private func addTask() async {
        let title = newTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !title.isEmpty else { return }
        busy = true
        failure = nil
        do {
            _ = try await add(title, nil)
            newTitle = ""
            await reload()
        } catch { failure = error.localizedDescription }
        busy = false
    }

    private func reload() async {
        do { tasks = try await load() } catch { failure = error.localizedDescription }
    }
}

/// Files the bots produced, with pins stored on this device.
public struct ArtifactsPage: View {
    private let load: () async throws -> [HostArtifact]
    @ObservedObject var pins: ArtifactPins
    @State private var artifacts: [HostArtifact] = []
    @State private var failure: String?

    public init(load: @escaping () async throws -> [HostArtifact], pins: ArtifactPins) {
        self.load = load; self.pins = pins
    }

    private var ordered: [HostArtifact] {
        artifacts.sorted { a, b in
            let pa = pins.contains(a), pb = pins.contains(b)
            if pa != pb { return pa }
            return a.modified > b.modified
        }
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                if let failure {
                    Text(failure).font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.danger)
                }
                if artifacts.isEmpty && failure == nil {
                    ProgressView("Reading workspaces…").padding(.top, 12)
                } else if artifacts.isEmpty {
                    Text("No files in any bot's workspace yet.")
                        .font(TypeScale.font(TypeScale.sm)).foregroundStyle(Tokens.textTertiary)
                } else {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 12) {
                        ForEach(ordered) { artifact in
                            artifactCard(artifact)
                        }
                    }
                }
            }
            .padding(16)
        }
        .background(Tokens.canvas)
        .task { await reload() }
        .refreshable { await reload() }
    }

    private func artifactCard(_ artifact: HostArtifact) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack {
                Image(systemName: artifactSymbol(artifact.kind))
                    .font(.system(size: 18, weight: .medium))
                    .foregroundStyle(Tokens.accent)
                Spacer()
                Button {
                    pins.toggle(artifact)
                } label: {
                    Image(systemName: pins.contains(artifact) ? "pin.fill" : "pin")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(pins.contains(artifact) ? Tokens.accent : Tokens.textTertiary)
                        .frame(width: 28, height: 28)
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel(pins.contains(artifact) ? "Unpin artifact" : "Pin artifact")
            }
            Text(artifact.name)
                .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .lineLimit(1)
            Text("\(artifact.bot.capitalized) · \(artifactKindLabel(artifact.kind)) · \(byteText(artifact.size))")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .lineLimit(1)
            Text(relativeDate(artifact.modified))
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textTertiary)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.surface.opacity(0.78), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Tokens.border.opacity(0.5), lineWidth: 0.5))
    }

    private func reload() async {
        failure = nil
        do { artifacts = try await load() } catch { failure = error.localizedDescription }
    }
}

private func artifactSymbol(_ kind: String) -> String {
    switch kind {
    case "image": return "photo.fill"
    case "text": return "doc.text.fill"
    case "pdf": return "doc.richtext.fill"
    default: return "shippingbox.fill"
    }
}

private func artifactKindLabel(_ kind: String) -> String {
    switch kind {
    case "image": return "Image"
    case "text": return "Text"
    case "pdf": return "PDF"
    default: return "File"
    }
}

private func byteText(_ size: Int) -> String {
    if size >= 1_048_576 { return String(format: "%.1f MB", Double(size) / 1_048_576) }
    if size >= 1_024 { return String(format: "%.0f KB", Double(size) / 1_024) }
    return "\(size) B"
}

private func relativeDate(_ stamp: Double) -> String {
    let date = Date(timeIntervalSince1970: stamp)
    let formatter = RelativeDateTimeFormatter()
    formatter.unitsStyle = .abbreviated
    return formatter.localizedString(for: date, relativeTo: Date())
}


public extension Notification.Name {
    /// Posted by the Mac sidebar's More button; WorkspaceRoot opens the More hub sheet.
    static let duneShowMoreHub = Notification.Name("duneShowMoreHub")
}
