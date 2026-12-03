import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// **All sessions…** — every conversation the host holds for one bot, newest first, with the one
/// on screen marked.
///
/// A bot's endless conversation is what the app opens; it is not the only session the host keeps.
/// Anything Dunebot started on its own — a routine's run, a DM, a `dunebot -p <bot> chat` from a
/// terminal — lives beside it, and until now the Mac had no door to any of them. Picking a row
/// resumes that session in the pane behind this sheet.
///
/// It reads `AppModel.sessions`, which is scoped to the *selected* bot, so the caller selects the
/// bot before presenting: a sheet that quietly listed another bot's history under this bot's name
/// is the one bug worth designing out.
struct BotSessionsSheet: View {
    @ObservedObject var model: AppModel
    let bot: Bot
    /// The chosen session: the caller resumes it and dismisses.
    var onOpen: (SessionSummary) -> Void

    @Environment(\.dismiss) private var dismiss
    /// Whether this sheet's window is key. AppKit's tracking stops when it is not, without sending
    /// an exit, so the hover is dropped on that edge.
    @Environment(\.controlActiveState) private var controlActive
    /// The row under the pointer — one value for the sheet, the same way the roster keeps its own.
    /// The rows report their crossings here; none holds a flag of its own.
    @State private var hoveredID: String?

    private var rows: [SessionSummary] { model.sessions }

    /// The conversations the field matches — title and preview, folded by `AppSearch`, the same rule
    /// the bot panel uses. This is a picker over a list already in memory, so it answers at the first
    /// character instead of waiting on the host.
    private var filtered: [SessionSummary] { AppSearch.sessions(rows, query: query) }

    private var isFilteredEmpty: Bool { !AppSearch.trimmed(query).isEmpty && filtered.isEmpty }

    @State private var query = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            header

            if model.sessionsLoading && rows.isEmpty {
                loading
            } else if isFilteredEmpty {
                noMatches
            } else if rows.isEmpty {
                empty
            } else {
                list
            }
        }
        .padding(16)
        .frame(width: 560, height: 470)
        .background(Tokens.canvas)
        // The hover cannot outlive the row it was on: a resume changes the row marked OPEN, the
        // filter rebuilds the list under the pointer, and a window that is not key has no pointer
        // over the sheet at all. None of those sends the row an exit. The scroll is handled inside
        // the scroll content, where the scroll view can be found.
        .onChange(of: model.selectedSessionID) { _, _ in clearHover() }
        .onChange(of: query) { _, _ in clearHover() }
        .onChange(of: controlActive) { _, state in
            if state != .key { clearHover() }
        }
        // Re-read on every open: a session started on the phone while this Mac was asleep is not
        // in the list this host sent an hour ago.
        .task(id: bot.id) { await model.loadSessions() }
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                SectionCaption("SESSIONS")
                Text(bot.displayName)
                    .font(TypeScale.font(TypeScale.lg, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
            }

            Spacer(minLength: 8)

            // The picker's own field. The panel's field filters bots; this one reaches inside a bot's
            // conversations, which is a different list on a different surface.
            MacSidebarSearchField(text: $query, prompt: "Search conversations")
                .frame(width: 160)
                .accessibilityIdentifier("sessions.search")

            DuneIconButton("arrow.clockwise", label: "Refresh", size: .small,
                              isBusy: model.sessionsLoading) {
                Task { await model.loadSessions() }
            }
            .help("Ask the host for this bot's sessions again")

            DuneIconButton("xmark", label: "Close", size: .small) { dismiss() }
                .help("Close")
        }
    }

    private var list: some View {
        ScrollView(.vertical, showsIndicators: true) {
            LazyVStack(alignment: .leading, spacing: 1) {
                ForEach(filtered) { session in
                    row(session)
                }
            }
            .padding(.vertical, 4)
            // A scroll moves the rows under a resting pointer without sending any row an exit, so
            // the hover is dropped here rather than left on the row that scrolled away. Inside the
            // content, because `enclosingScrollView` is nil outside it.
            .reportingScrollMovement { clearHover() }
        }
        .background(
            RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                .fill(Tokens.sidebar)
        )
        .overlay(
            RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                .strokeBorder(Tokens.border, lineWidth: 1)
        )
    }

    private func row(_ session: SessionSummary) -> some View {
        let isCurrent = model.selectedSessionID == session.id
        let isHovered = hoveredID == session.id

        return Button {
            onOpen(session)
            dismiss()
        } label: {
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 6) {
                        Text(session.displayTitle)
                            .font(TypeScale.font(TypeScale.sessionTitle,
                                                 weight: isCurrent ? .semibold : .regular))
                            .foregroundStyle(Tokens.textPrimary)
                            .lineLimit(1)
                            .truncationMode(.tail)

                        if session.running {
                            // A word, not a moving bar: a list of sessions that animates in five
                            // rows is a list nobody can read (see the roster's own faces).
                            Text("RUNNING")
                                .font(.system(size: 8, weight: .bold))
                                .tracking(0.5)
                                .foregroundStyle(Tokens.success)
                                .padding(.horizontal, 4)
                                .padding(.vertical, 1)
                                .background(
                                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                                        .fill(Tokens.success.opacity(0.14))
                                )
                        }

                        if isCurrent {
                            Text("OPEN")
                                .font(.system(size: 8, weight: .bold))
                                .tracking(0.5)
                                .foregroundStyle(Tokens.accentText)
                                .padding(.horizontal, 4)
                                .padding(.vertical, 1)
                                .background(
                                    RoundedRectangle(cornerRadius: 3, style: .continuous)
                                        .fill(Tokens.accent.opacity(0.16))
                                )
                        }

                        Spacer(minLength: 6)

                        if let at = session.updatedAt {
                            Text(RelativeTime.stamp(at))
                                .font(TypeScale.font(Tokens.rosterMeta))
                                .foregroundStyle(Tokens.textDim)
                                .monospacedDigit()
                                .lineLimit(1)
                                .layoutPriority(1)
                                .accessibilityLabel("updated \(RelativeTime.detailed(at))")
                        }
                    }

                    if let preview = session.preview, !preview.isEmpty {
                        Text(preview)
                            .font(TypeScale.font(Tokens.rosterMeta))
                            .foregroundStyle(Tokens.textMuted)
                            .lineLimit(2)
                            .truncationMode(.tail)
                    }
                }

                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 7)
            .contentShape(Rectangle())
            .background(
                RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .fill(rowFill(selected: isCurrent, hovered: isHovered))
            )
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 4)
        .onHover { hovering(session.id, inside: $0) }
        .help(session.preview ?? session.displayTitle)
        .duneFocusQuiet()
    }

    /// The one rule for a row's fill: selected, hovered, or neither — in that order, in one place.
    /// Two rules drawing one row is how a list ends up looking like it has two selections.
    private func rowFill(selected: Bool, hovered: Bool) -> Color {
        if selected { return Tokens.controlActive }
        return hovered ? Tokens.controlHover : .clear
    }

    /// One row's pointer, said once for the sheet. Entering replaces whatever was lit, so a missing
    /// exit can never leave two rows bright.
    private func hovering(_ id: String, inside: Bool) {
        if inside { hoveredID = id }
        else if hoveredID == id { hoveredID = nil }
    }

    /// Drops the hover when the list moves without the pointer: a scroll, a resume, a new filter,
    /// or a window that is no longer key. None of those delivers `onHover(false)`.
    private func clearHover() {
        guard hoveredID != nil else { return }
        hoveredID = nil
    }

    private var loading: some View {
        VStack {
            Spacer()
            HStack(spacing: 8) {
                SpinningRing(color: Tokens.textDim, size: 12, lineWidth: 1.4)
                Text("Reading this bot's sessions…")
                    .font(TypeScale.font(Tokens.textSM))
                    .foregroundStyle(Tokens.textMuted)
            }
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// The phrase matched no conversation: one sentence, quoted, from `AppSearch` — the same words
    /// the panel and the phone print.
    private var noMatches: some View {
        VStack(spacing: 6) {
            Spacer()
            Text(AppSearch.emptyState(query: query) ?? "Nothing matches")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)
            Text("Searches conversation titles and their newest line, as you type.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 24)
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var empty: some View {
        VStack(spacing: 6) {
            Spacer()
            Text("No sessions on this host for \(bot.displayName).")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)
            Text("The conversation on screen is the bot's own chat; if the host does not list it either, the connection has not answered a session list yet.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 24)
            Spacer()
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

#if DEBUG
private struct BotSessionsSheetPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        BotSessionsSheet(model: store.model,
                         bot: store.model.orderedBots.first
                             ?? Bot(id: "assistant", displayName: "Assistant"),
                         onOpen: { _ in })
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

#Preview("All sessions") {
    BotSessionsSheetPreview()
}
#endif
