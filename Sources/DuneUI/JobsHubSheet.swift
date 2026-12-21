import SwiftUI
import DuneKit

/// Every bot's scheduled jobs in one place: what needs attention, what is scheduled, what is
/// paused or finished — with run history, run-now, pause and delete. The host already stores the
/// last twenty runs per routine; this hub is the screen that reads them.
public struct JobsHubSheet: View {
    private let load: () async throws -> [BotRoutine]
    private let botName: (String) -> String
    private let setPaused: (BotRoutine, Bool) async throws -> Void
    private let runNow: (BotRoutine) async throws -> Void
    private let delete: (BotRoutine) async throws -> Void
    private let embedded: Bool

    @Environment(\.dismiss) private var dismiss
    @State private var routines: [BotRoutine] = []
    @State private var isLoading = true
    @State private var failure: String?
    @State private var expandedID: String?
    @State private var busyID: String?
    @State private var pendingDelete: BotRoutine?
    @State private var actionFailure: String?

    public init(load: @escaping () async throws -> [BotRoutine],
                botName: @escaping (String) -> String,
                setPaused: @escaping (BotRoutine, Bool) async throws -> Void,
                runNow: @escaping (BotRoutine) async throws -> Void,
                delete: @escaping (BotRoutine) async throws -> Void,
                embedded: Bool = false) {
        self.load = load
        self.botName = botName
        self.setPaused = setPaused
        self.runNow = runNow
        self.delete = delete
        self.embedded = embedded
    }

    private var attention: [BotRoutine] { routines.filter { $0.failedLastRun || $0.isRunningLastRun } }
    private var scheduled: [BotRoutine] { routines.filter { !$0.failedLastRun && !$0.isRunningLastRun && !$0.paused && !$0.completed } }
    private var paused: [BotRoutine] { routines.filter { !$0.failedLastRun && !$0.isRunningLastRun && $0.paused && !$0.completed } }
    private var completed: [BotRoutine] { routines.filter { $0.completed } }

    public var body: some View {
        Group {
            if embedded {
                list
            } else {
                NavigationStack {
                    list
                        .navigationTitle("Jobs")
                        .inlineSheetTitle()
                        .sheetSizing()
                        .toolbar {
                            ToolbarItem(placement: .confirmationAction) {
                                Button("Done") { dismiss() }
                                    .duneFocusQuiet()
                                    .accessibilityIdentifier("jobs.done")
                            }
                            ToolbarItem(placement: .cancellationAction) {
                                Button {
                                    Task { await reload() }
                                } label: {
                                    Image(systemName: "arrow.clockwise")
                                }
                                .accessibilityLabel("Refresh jobs")
                                .duneFocusQuiet()
                            }
                        }
                }
            }
        }
        .background(Tokens.canvas)
        .task { await reload() }
        .alert("Delete this job?", isPresented: Binding(
            get: { pendingDelete != nil },
            set: { if !$0 { pendingDelete = nil } }
        )) {
            Button("Delete", role: .destructive) {
                if let job = pendingDelete { Task { await perform(job, kind: .delete) } }
                pendingDelete = nil
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pendingDelete = nil }
            .duneFocusQuiet()
        } message: {
            Text(pendingDelete?.name ?? "")
        }
    }

    private var list: some View {
        List {
            if let failure {
                Section {
                    Label(failure, systemImage: "exclamationmark.triangle")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.danger)
                }
            }
            if let actionFailure {
                Section {
                    Text(actionFailure)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.danger)
                }
            }
            if isLoading && routines.isEmpty {
                Section {
                    HStack(spacing: 10) {
                        ProgressView().controlSize(.small)
                        Text("Reading every bot's jobs…")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textTertiary)
                    }
                }
            } else if routines.isEmpty {
                Section {
                    Label("No scheduled jobs", systemImage: "clock.arrow.circlepath")
                        .font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textSecondary)
                    Text("Ask a bot in chat to schedule something; its job will appear here.")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textTertiary)
                }
            } else {
                section("Needs attention", attention)
                section("Scheduled", scheduled)
                section("Paused", paused)
                section("Completed", completed)
            }
        }
        .listStyle(.plain)
        .refreshable { await reload() }
    }

    @ViewBuilder
    private func section(_ title: String, _ rows: [BotRoutine]) -> some View {
        if !rows.isEmpty {
            Section(title) {
                ForEach(rows) { routine in
                    jobRow(routine)
                }
            }
        }
    }

    @ViewBuilder
    private func jobRow(_ routine: BotRoutine) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                expandedID = expandedID == routine.id ? nil : routine.id
            } label: {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 8) {
                        Text(routine.name)
                            .font(TypeScale.font(TypeScale.md, weight: .semibold))
                            .foregroundStyle(Tokens.textPrimary)
                            .lineLimit(1)
                        Spacer(minLength: 8)
                        if busyID == routine.id {
                            ProgressView().controlSize(.small)
                        } else {
                            Text(routine.timingText())
                                .font(TypeScale.font(TypeScale.sm))
                                .foregroundStyle(Tokens.textSecondary)
                        }
                    }
                    Text("\(botName(routine.bot.isEmpty ? routine.id : routine.bot)) · \(routine.schedule)")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                    if let last = routine.lastRunText() {
                        Text(last)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(routine.failedLastRun ? Tokens.danger : Tokens.textTertiary)
                            .lineLimit(2)
                    }
                    if routine.paused, let when = routine.nextRunAt {
                        Text("Last scheduled for \(BotRoutine.whenText(when, now: Date()) ?? when)")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textTertiary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .duneFocusQuiet()
            .accessibilityLabel("\(routine.name), \(routine.timingText())")
            .accessibilityHint("Shows this job's run history and actions")

            if expandedID == routine.id {
                VStack(alignment: .leading, spacing: 6) {
                    if let error = routine.lastError, !error.isEmpty {
                        Text(error)
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Text("\(routine.runs.count) recorded run\(routine.runs.count == 1 ? "" : "s")")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.textSecondary)
                    if routine.runs.isEmpty {
                        Text("No runs recorded yet.")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textTertiary)
                    } else {
                        ForEach(Array(routine.runs.enumerated()).reversed(), id: \.offset) { entry in
                            let run = entry.element
                            HStack(alignment: .firstTextBaseline, spacing: 6) {
                                Circle()
                                    .fill(runFailed(run) ? Tokens.danger : Tokens.success)
                                    .frame(width: 6, height: 6)
                                Text(runLine(run))
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(runFailed(run) ? Tokens.danger : Tokens.textSecondary)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    HStack(spacing: 8) {
                        actionButton("Run now", symbol: "play.fill") {
                            Task { await perform(routine, kind: .run) }
                        }
                        if routine.canToggle {
                            actionButton(routine.paused ? "Resume" : "Pause",
                                         symbol: routine.paused ? "play.circle" : "pause.circle") {
                                Task { await perform(routine, kind: .toggle) }
                            }
                        }
                        Spacer(minLength: 0)
                        actionButton("Delete", symbol: "trash") { pendingDelete = routine }
                    }
                    .padding(.top, 2)
                }
                .padding(.leading, 2)
                .transition(.opacity)
            }
        }
        .padding(.vertical, 4)
        .animation(.easeInOut(duration: 0.18), value: expandedID)
    }

    private enum Action { case run, toggle, delete }

    @ViewBuilder
    private func actionButton(_ title: String, symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: symbol)
                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(Tokens.control, in: Capsule())
                .foregroundStyle(Tokens.textPrimary)
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
        .disabled(busyID != nil)
    }

    private func runFailed(_ run: BotRoutineRun) -> Bool {
        switch (run.status ?? "").lowercased() {
        case "error", "failed", "failure": return true
        default: return false
        }
    }

    private func runLine(_ run: BotRoutineRun) -> String {
        let when = BotRoutine.whenText(run.at, now: Date()) ?? (run.at ?? "unknown time")
        let status = (run.status ?? "ran").lowercased()
        var line = "\(when) · \(status)"
        if run.late { line += " (late)" }
        if let detail = run.detail, !detail.isEmpty { line += " — \(detail)" }
        return line
    }

    private func reload() async {
        isLoading = true
        failure = nil
        do {
            routines = try await load()
        } catch {
            failure = error.localizedDescription
        }
        isLoading = false
    }

    private func perform(_ routine: BotRoutine, kind: Action) async {
        busyID = routine.id
        actionFailure = nil
        do {
            switch kind {
            case .run: try await runNow(routine)
            case .toggle: try await setPaused(routine, !routine.paused)
            case .delete: try await delete(routine)
            }
            await reload()
        } catch {
            actionFailure = error.localizedDescription
        }
        busyID = nil
    }
}
