import SwiftUI
import DuneKit

/// What a bot does on its own: its routines, and a switch beside each one.
///
/// This is the phone's page and the Mac's sheet, one view, because the question is identical in both
/// shells — *what does this bot run without me, and is it still running* — and a feature that exists
/// on one platform only reads as a bug on the other.
///
/// Two rules the rows keep:
///
/// - The list is read from the host every time the sheet opens. A cached routine could say "every
///   day at 3am" about a job that was paused on the desktop last week, and the switch would then be
///   drawn in the wrong position — the one thing a switch must never be.
/// - A switch that fails puts itself back. `paused` is host state, so the row is flipped locally to
///   answer the finger immediately, then re-read from the host on failure rather than left showing a
///   change the scheduler never accepted.
/// - **A host with no engine gets one sentence, not an error.** Routines are the engine's
///   `cron.manage`; a Dunebot host has no scheduler and says so in its own words (`EngineOnlyRefusal`
///   from a `503 engine_only`), which this sheet draws as its whole content — no banner, no retry,
///   and no + button, because there is nothing here that a new routine could be added to.
public struct BotRoutinesSheet: View {
    private let botName: String
    private let load: () async throws -> [BotRoutine]
    private let setPaused: (String, Bool) async throws -> Void
    /// Creates one from the New Routine form. Nil closes the + button, for a shell that can read
    /// routines but cannot write them (a preview, or an older host).
    private let create: ((RoutineDraft) async throws -> BotRoutine)?
    /// Fire one now (`POST /v1/routines/{id}/run`). Nil hides the row action: the engine's cron
    /// has no run-now, so an engine bot's sheet does not offer it.
    private let runNow: ((String) async throws -> Void)?
    /// Delete one after the confirm. Nil hides the row action.
    private let delete: ((String) async throws -> Void)?
    /// The form's "Send to" choices, supplied by the shell that knows the roster.
    private let deliveries: [RoutineDelivery]

    @Environment(\.dismiss) private var dismiss
    @State private var routines: [BotRoutine] = []
    @State private var isLoading = true
    @State private var failure: String?
    /// The host's one sentence when it has no engine to ask: routines are the engine's `cron.manage`,
    /// and this host does not have a scheduler. Kept apart from `failure` on purpose — it is an
    /// explanation, not an error: no banner, no retry, no create button, and no empty state claiming
    /// the bot has nothing scheduled.
    @State private var engineReason: String?
    @State private var busyJobID: String?
    @State private var showNewRoutine = false
    /// The routine whose Delete was pressed, waiting on the confirm. Nil closes the dialog.
    @State private var pendingDelete: BotRoutine?
    @State private var deletingJobID: String?

    public init(botName: String,
                load: @escaping () async throws -> [BotRoutine],
                setPaused: @escaping (String, Bool) async throws -> Void,
                create: ((RoutineDraft) async throws -> BotRoutine)? = nil,
                runNow: ((String) async throws -> Void)? = nil,
                delete: ((String) async throws -> Void)? = nil,
                deliveries: [RoutineDelivery] = [.local, .defaultBotChat]) {
        self.botName = botName
        self.load = load
        self.setPaused = setPaused
        self.create = create
        self.runNow = runNow
        self.delete = delete
        self.deliveries = deliveries
    }

    public var body: some View {
        NavigationStack {
            List {
                if let engineReason {
                    // The whole sheet, because there is nothing else true to say: this host has no
                    // scheduler, so there is no list to draw, nothing to add and nothing to pause.
                    // The sentence names what routines need (`cron.manage`) instead of the 502/404
                    // the route used to answer with.
                    Section {
                        Label("Routines need the engine", systemImage: "clock.arrow.circlepath")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textSecondary)
                        Text(engineReason)
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("routines.engineOnly")
                    }
                } else {
                // What a routine is, once, in the sheet's own words: the switch below is a real
                // change to the host's scheduler, not a display filter.
                Section {
                    Text("Routines are the jobs this bot runs on a schedule, on the host itself. "
                         + "A pause here survives a relaunch and applies to every device.")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                }

                if isLoading {
                    Section {
                        HStack(spacing: 10) {
                            ProgressView().controlSize(.small)
                            Text("Reading \(botName)'s routines…")
                                .font(TypeScale.font(TypeScale.sm))
                                .foregroundStyle(Tokens.textDim)
                        }
                    }
                } else if routines.isEmpty, failure == nil {
                    Section {
                        Label("No routines", systemImage: "clock.arrow.circlepath")
                            .font(TypeScale.font(TypeScale.md))
                            .foregroundStyle(Tokens.textSecondary)
                        Text("\(botName) has nothing scheduled. Tap + to add one, or ask it in chat.")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textDim)
                    }
                } else {
                    Section {
                        ForEach(routines) { routine in
                            row(routine)
                        }
                    } footer: {
                        if let failure {
                            Text(failure)
                                .font(TypeScale.font(TypeScale.sm))
                                .foregroundStyle(Tokens.danger)
                        }
                    }
                }
                }
            }
            .listStyle(.plain)
            .background(Tokens.canvas)
            .navigationTitle("Routines")
            .inlineSheetTitle()
            .sheetSizing()
            .toolbar {
                // The + sits beside the title, before Done — and both live in ONE toolbar item, as an
                // HStack. A `ToolbarItemGroup` whose first member is conditional is not portable: on
                // macOS the group collapsed to the member that existed, so the + replaced Done and the
                // sheet had no way out (reported 2026-11-16, force-quit required). One item, two
                // buttons, no placement left to the platform.
                ToolbarItem(placement: .confirmationAction) {
                    HStack(spacing: 12) {
                        if let create, engineReason == nil {
                            Button {
                                showNewRoutine = true
                            } label: {
                                Image(systemName: "plus")
                            }
                            .accessibilityLabel("Add routine")
                            .accessibilityIdentifier("routines.add")
                            .duneFocusQuiet()
                        }
                        // Done is unconditional: this sheet is reached from a drawer row on the phone and
                        // from a panel on the Mac, and neither has another way back.
                        Button("Done") { dismiss() }
                            .accessibilityIdentifier("routines.done")
                            .duneFocusQuiet()
                    }
                }
                ToolbarItem(placement: .cancellationAction) {
                    Button {
                        Task { await reload() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .accessibilityLabel("Refresh routines")
                    .duneFocusQuiet()
                }
            }
        }
        .task { await reload() }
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
        .sheet(isPresented: $showNewRoutine) {
            if let create {
                RoutineEditorSheet(botName: botName, deliveries: deliveries) { draft in
                    let made = try await create(draft)
                    // Re-read rather than append: the row the scheduler will actually fire carries a
                    // `next_run_at` only the host knows, and guessing at it puts a wrong time on
                    // screen that the next refresh then has to correct.
                    await reload()
                    return made
                }
                .duneSheetChrome()
            }
        }
    }

    private func row(_ routine: BotRoutine) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(routine.name)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)

                if routine.completed {
                    Text("FINISHED")
                        .font(.system(size: 9, weight: .semibold, design: .monospaced))
                        .padding(.horizontal, 5)
                        .padding(.vertical, 2)
                        .background(Tokens.textDim.opacity(0.16))
                        .foregroundStyle(Tokens.textDim)
                        .clipShape(Capsule())
                }

                Spacer(minLength: 8)

                if routine.canToggle {
                    if busyJobID == routine.id {
                        ProgressView().controlSize(.mini)
                    } else {
                        Toggle("", isOn: Binding(
                            get: { !routine.paused },
                            set: { wanted in
                                Task { await toggle(routine, paused: !wanted) }
                            }
                        ))
                        .labelsHidden()
                        .accessibilityLabel(routine.paused
                                            ? "Resume \(routine.name)"
                                            : "Pause \(routine.name)")
                        .duneFocusQuiet()
                    }
                }
            }

            Text(routine.schedule)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textSecondary)
                .lineLimit(2)

            HStack(spacing: 6) {
                Text(routine.timingText())
                if let lastRun = routine.lastRunText() {
                    Text("·")
                    Text(lastRun)
                }
            }
            .font(TypeScale.font(TypeScale.micro))
            .foregroundStyle(routine.lastStatus?.lowercased().hasPrefix("fail") == true
                             || routine.lastStatus?.lowercased() == "error"
                             ? Tokens.danger : Tokens.textDim)
            .lineLimit(2)
        }
        .padding(.vertical, 4)
        .contextMenu { routineActions(routine) }
    }

    /// The row's own actions: run now, and delete behind a confirm. One menu, so a finger and a
    /// cursor meet the same two verbs in the same place on both platforms.
    @ViewBuilder
    private func routineActions(_ routine: BotRoutine) -> some View {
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

    /// Run now: the busy marker is the row's own, and a refusal is the host's sentence in the
    /// footer — the row keeps its place.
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

    /// Delete, after the confirm: the row leaves only when the host said yes, so a refused
    /// delete never takes a schedule that still fires off the screen.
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
        } catch {
            // `503 engine_only` is the host saying routines are the engine's `cron.manage` and it has
            // no engine to ask. That is not a failure to report in red over an empty list — it is
            // what this sheet is about on this host, so it becomes the sheet's own sentence.
            if let refusal = error as? EngineOnlyRefusal {
                routines = []
                engineReason = refusal.sentence
                failure = nil
            } else {
                failure = error.localizedDescription
            }
        }
        isLoading = false
    }

    /// Flip the row first — a switch that lags its own finger reads as broken — then let the host's
    /// answer stand, or re-read it when the host refused.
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
