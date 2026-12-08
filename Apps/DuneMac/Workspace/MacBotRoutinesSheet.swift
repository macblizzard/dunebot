import SwiftUI
import DuneKit
import DuneUI

/// A bot's schedule, on the Mac: the same panel language as Skills and MCP.
///
/// The phone's sheet and this one answer the same question, but they are not the same window. The Mac's
/// menu items open fixed-size panels with a header row — icon, "Title · bot", a subtitle, the actions on
/// the right — and a plain `NavigationStack` around a `List` is the iOS idiom wearing a Mac window: no
/// header, different spacing, no Escape. Asked for on 2026-11-16 ("it doesnt match the other windows
/// like mcp or skills … and the routines window modal doesnt close with ESC").
///
/// Escape is `onExitCommand` rather than a keyboard shortcut on a button: it belongs to the window, not
/// to one control, so it works while a text field or the list has focus.
struct MacBotRoutinesSheet: View {
    let bot: Bot
    let load: () async throws -> [BotRoutine]
    let setPaused: (String, Bool) async throws -> Void
    let create: (RoutineDraft) async throws -> BotRoutine
    /// Fire one now (`POST /v1/routines/{id}/run`). Nil hides the row action — the engine's cron
    /// has no run-now, so an engine bot's panel does not offer it.
    let runNow: ((String) async throws -> Void)?
    /// Delete one, behind the confirm.
    let delete: ((String) async throws -> Void)?
    let deliveries: [RoutineDelivery]

    @Environment(\.dismiss) private var dismiss
    @State private var routines: [BotRoutine] = []
    @State private var isLoading = true
    @State private var failure: String?
    @State private var busyJobID: String?
    @State private var showNewRoutine = false
    /// The host's one sentence when neither the store nor an engine can serve routines — an
    /// **explanation**, not an error: it is drawn as the panel's content, with no banner, no
    /// retry, and no ＋. This is the fix for the panel that printed
    /// `the host refused the turn (503)` verbatim: the `EngineOnlyRefusal` the phone's sheet
    /// already turned into a sentence reached this panel's `reload` and fell into the same
    /// `localizedDescription` bucket as every other failure.
    @State private var engineReason: String?
    /// The routine whose Delete was pressed, waiting on the confirm. Nil closes the dialog.
    @State private var pendingDelete: BotRoutine?
    @State private var deletingJobID: String?

    private var runningCount: Int { routines.filter { !$0.paused && !$0.completed }.count }

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            if let engineReason {
                engineOnly(engineReason)
            } else if isLoading {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if routines.isEmpty {
                empty
            } else {
                list
            }
        }
        .frame(width: 560, height: 520)
        .background(Tokens.canvas)
        .onExitCommand { dismiss() }
        .confirmationDialog(
            "Delete \(pendingDelete?.name ?? "this routine")?",
            isPresented: Binding(
                get: { pendingDelete != nil },
                set: { shown in if !shown { pendingDelete = nil } }
            ),
            titleVisibility: .visible
        ) {
            Button("Delete", role: .destructive) {
                if let routine = pendingDelete {
                    Task { await confirmDelete(routine) }
                }
                pendingDelete = nil
            }
            .accessibilityIdentifier("routines.deleteConfirm")
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pendingDelete = nil }
                .duneFocusQuiet()
        } message: {
            Text("\(pendingDelete?.name ?? "This routine") will never fire again. This cannot be undone.")
        }
        .task { await reload() }
        .sheet(isPresented: $showNewRoutine) {
            MacRoutineEditorSheet(botName: bot.displayName, deliveries: deliveries) { draft in
                let made = try await create(draft)
                // Re-read rather than append: `next_run_at` is the scheduler's answer.
                await reload()
                return made
            }
            .duneSheetChrome()
        }
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(systemName: "clock.arrow.circlepath")
                .foregroundStyle(Tokens.textSecondary)
            VStack(alignment: .leading, spacing: 1) {
                Text("Routines · \(bot.displayName)")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                Text(runningCount == 1 ? "1 running on the host" : "\(runningCount) running on the host")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }
            Spacer()
            if engineReason == nil {
                Button {
                    showNewRoutine = true
                } label: {
                    Image(systemName: "plus")
                }
                .buttonStyle(.plain)
                .help("Add a routine")
                .accessibilityIdentifier("routines.add")
                .duneFocusQuiet()
            }
            Button {
                Task { await reload() }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.plain)
            .help("Reload from the host")
            .duneFocusQuiet()
            Button("Done") { dismiss() }
                .keyboardShortcut(.defaultAction)
                .accessibilityIdentifier("routines.done")
                .duneFocusQuiet()
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
    }

    /// What the panel says when routines are genuinely unavailable here: the host's sentence as
    /// the content — no list, no ＋, no error banner — the same answer the phone's sheet draws.
    private func engineOnly(_ sentence: String) -> some View {
        VStack(spacing: 12) {
            Image(systemName: "clock.arrow.circlepath")
                .font(.system(size: 28, weight: .light))
                .foregroundStyle(Tokens.textSecondary)
            Text(sentence)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 32)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("routines.engineOnly")
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var empty: some View {
        VStack(spacing: 12) {
            Image(systemName: "clock.arrow.circlepath")
                .font(.system(size: 28, weight: .light))
                .foregroundStyle(Tokens.textSecondary)
            Text("\(bot.displayName) has nothing scheduled.")
                .font(TypeScale.font(TypeScale.md))
            Button("Add a routine") { showNewRoutine = true }
            .duneFocusQuiet()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var list: some View {
        VStack(spacing: 0) {
            Text("Routines are the jobs this bot runs on a schedule, on the host itself. A pause here "
                 + "survives a relaunch and applies to every device.")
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
                    ForEach(routines) { routine in
                        row(routine)
                    }
                }
            }
        }
    }

    private func row(_ routine: BotRoutine) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(routine.name)
                        .font(TypeScale.font(TypeScale.md, weight: .medium))
                        .lineLimit(1)
                    if routine.completed {
                        Text("FINISHED")
                            .font(.system(size: 9, weight: .semibold, design: .monospaced))
                            .padding(.horizontal, 5)
                            .padding(.vertical, 2)
                            .background(Tokens.textDim.opacity(0.16))
                            .foregroundStyle(Tokens.textTertiary)
                            .clipShape(Capsule())
                    }
                }
                Text(routine.schedule)
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textSecondary)
                    .lineLimit(1)
                Text(routine.timingText())
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(routine.lastStatus?.lowercased().hasPrefix("fail") == true
                                     || routine.lastStatus?.lowercased() == "error"
                                     ? Tokens.danger : Tokens.textTertiary)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            if routine.canToggle {
                if busyJobID == routine.id {
                    ProgressView().controlSize(.small)
                } else {
                    Toggle("", isOn: Binding(get: { !routine.paused },
                                             set: { wanted in
                                                 Task { await toggle(routine, paused: !wanted) }
                                             }))
                    .labelsHidden()
                    .toggleStyle(.switch)
                    .help(routine.paused ? "Paused — click to put back on its schedule"
                                         : "Running — click to pause")
                    .duneFocusQuiet()
                }
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 7)
        .overlay(alignment: .bottom) { Divider().opacity(0.35) }
        .contextMenu { rowActions(routine) }
    }

    /// The row's own actions — the same two verbs the phone's rows carry, in the same menu.
    @ViewBuilder
    private func rowActions(_ routine: BotRoutine) -> some View {
        if let runNow, !routine.completed {
            Button {
                Task { await fire(routine) }
            } label: {
                Label("Run now", systemImage: "play")
            }
            .disabled(busyJobID == routine.id || deletingJobID == routine.id)
            .accessibilityIdentifier("routines.runNow")
            .duneFocusQuiet()
        }
        if let delete {
            Button(role: .destructive) {
                pendingDelete = routine
            } label: {
                Label("Delete…", systemImage: "trash")
            }
            .accessibilityIdentifier("routines.delete")
            .duneFocusQuiet()
        }
    }

    private func fire(_ routine: BotRoutine) async {
        guard let runNow else { return }
        busyJobID = routine.id
        failure = nil
        do {
            try await runNow(routine.id)
        } catch {
            failure = error.localizedDescription
        }
        busyJobID = nil
    }

    /// Delete, after the confirm — the row leaves only when the host said yes.
    private func confirmDelete(_ routine: BotRoutine) async {
        guard let delete else { return }
        deletingJobID = routine.id
        failure = nil
        do {
            try await delete(routine.id)
            await reload()
        } catch {
            failure = error.localizedDescription
        }
        deletingJobID = nil
    }

    private func reload() async {
        if routines.isEmpty { isLoading = true }
        failure = nil
        do {
            routines = try await load()
            engineReason = nil
        } catch let refusal as EngineOnlyRefusal {
            // `503 engine_only` is the host saying routines are not served here. That is what
            // this panel is about on this host, so it becomes the panel's own sentence — never
            // the `the host refused the turn (503)` wrapper a generic failure prints.
            routines = []
            engineReason = refusal.sentence
            failure = nil
        } catch {
            failure = error.localizedDescription
        }
        isLoading = false
    }

    private func toggle(_ routine: BotRoutine, paused: Bool) async {
        guard let index = routines.firstIndex(where: { $0.id == routine.id }) else { return }
        busyJobID = routine.id
        failure = nil
        routines[index] = BotRoutine(id: routine.id, name: routine.name, schedule: routine.schedule,
                                     nextRunAt: routine.nextRunAt, lastRunAt: routine.lastRunAt,
                                     lastStatus: routine.lastStatus, lastError: routine.lastError,
                                     paused: paused, completed: routine.completed)
        do {
            try await setPaused(routine.id, paused)
        } catch {
            failure = error.localizedDescription
            await reload()
        }
        busyJobID = nil
    }
}
