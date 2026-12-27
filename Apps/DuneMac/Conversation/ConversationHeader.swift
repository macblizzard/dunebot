import Foundation
import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The pill above the transcript: which bot this is, and the way into its panel.
///
/// the shell's anatomy, and the reason there is no header bar: the name is the control. The pill
/// floats at the centre of the pane, the transcript scrolls beneath it, and clicking it opens the
/// bot's own panel on the right edge — computer, workspace, skills, settings, compact, reset. The
/// chips beside it are only the facts the transcript cannot say about itself, and only while they
/// are true.
///
/// It names the **bot**, not a session: this app has one conversation per bot, so a title like
/// "Vault backup + docs audit" would describe a row the user never picked. The transcript beneath
/// is that bot's stored conversation, resumed wherever it was left.
struct ConversationHeader: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// Whether the pointer is on the pill.
    @State private var hovered = false

    private var title: String {
        // The bot's own name, never the host's: a header that borrowed the host name was the
        // placeholder the owner reported over a conversation with no bot listed.
        model.selectedBot?.displayName ?? "No bot"
    }

    private var presence: Avatar.Presence {
        if model.hasPendingRequests { return .needsYou }
        if model.isStreaming { return .running }
        return .idle
    }

    /// `deepseek-v4.1-flash` fits; a provider-qualified id does not, and the chip is `fixedSize`,
    /// so it is shortened here rather than pushing the header's controls out of the strip.
    private var modelChipLabel: String? {
        guard let raw = store.openModelLabel?.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.isEmpty else { return nil }
        let words = raw.split(separator: " ")
        let short = words.prefix(2).joined(separator: " ")
        guard !short.isEmpty else { return nil }
        return short.count <= 22 ? short : String(short.prefix(21)) + "…"
    }

    var body: some View {
        // The header's chips are fixed-size, so at `Geometry.conversationMin` (424 pt) the strip
        // used to push its own controls past the right edge. It now reads the pane width and drops
        // the optional chips first, keeping the title and the two controls.
        GeometryReader { proxy in
            header(width: proxy.size.width)
        }
        // Top-aligned: the pill's centre is set by the strip above it, not by the pane's height.
        .frame(height: Geometry.chatHeader, alignment: .top)
        // A few points clear of the window's top edge. Flush against it the capsule read as
        // clipped by the frame rather than floating in the pane (reported 2026-11-14).
        .padding(.top, 6)
        // No bar and no hairline: the pill is the header, and the pane's canvas is its background.
        .background(Color.clear)
        // Owned by the store: the menu, the toolbar's own button and the palette's verb all raise
        // this one dialog, so "reset" cannot be two different confirmations.
        .confirmationDialog("Reset this conversation?",
                            isPresented: $store.isResetConfirmationPresented,
                            titleVisibility: .visible) {
            Button("Reset conversation", role: .destructive) {
                Task { await model.resetConversation() }
            }
            .duneFocusQuiet()
            Button("Keep it", role: .cancel) {}
            .duneFocusQuiet()
        } message: {
            Text("Dunebot starts a fresh conversation with \(title). The current one stays on the host, but this app will not reopen it.")
        }
        // The conversation's own name and its archive — the daemon's routes (`PATCH
        // …/conversation`, `GET …/conversation/archived`), raised from the panel, the palette or the
        // header's menu, and deliberately one sheet each rather than one per door.
        .sheet(isPresented: $store.isRenamePresented) {
            MacConversationRenameSheet(model: model)
                .duneSheetChrome()
        }
        .sheet(isPresented: $store.isArchiveListPresented) {
            ArchivedConversationList(rows: model.archivedConversations,
                                     problem: model.archivedProblem) {
                Task { await model.loadArchivedConversations() }
            }
            .frame(width: 420, height: 460)
            .duneSheetChrome()
        }
    }

    /// Widths at which each optional chip stops fitting next to a one-line title and the two
    /// controls. Context is the first to go: it is the fact a compacted conversation explains.
    private enum ChipBreakpoint {
        /// Width below which the model chip goes: the pill and the live chips come first.
        static let model: CGFloat = 640
    }

    private func header(width: CGFloat) -> some View {
        ZStack {
            // the house shape, and the reason the header has no bar: the **name is the control**.
            // One pill at the centre of the pane — portrait, name, and the ⋯ inside the same
            // capsule — and clicking it slides the bot's own panel in from the right edge, where
            // every verb about this bot lives. A menu that drops down from the corner has to be
            // re-opened for every verb; a panel stays open beside the thing it acts on.
            pill(width: width)

            HStack(spacing: 8) {
                // The panel's toggle is **not** here. It used to be, only while the panel was
                // hidden, which moved one control from the window's floor to its top-left corner
                // the moment someone collapsed the panel (owner: "when sidebar is closed the
                // sidebar icon moves to the top of the sidebar, instead it should be placed near
                // the actual position when sidebar is shown"). The door is drawn on the floor
                // now — `SidebarFloorToggle`, on the panel's own bar line — so this row only ever
                // carries the header's own facts.
                Spacer(minLength: 12)

                if model.hasPendingRequests {
                    StatusChip("Needs approval", tone: .warning, showsDot: true, size: .small)
                } else if model.isStreaming {
                    StatusChip("Working", tone: .success, showsDot: true, size: .small)
                }

                // A result is not a state, so compaction remains a short-lived neutral notice.
                if let notice = model.compactionNotice {
                    StatusChip(notice, tone: .neutral, size: .small)
                }

                // Find is visible chrome, not only a menu shortcut: the same request the bot
                // panel row and ⌘F send, so every door opens one conversation search.
                DuneIconButton("magnifyingglass",
                               label: "Find in conversation (⌘F)",
                               size: .small) {
                    store.openFindInChat()
                }
                .accessibilityIdentifier("conversationFindButton")
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, Geometry.readingInset)
        // On the traffic lights' line: the capsule's centre is 21 pt down, the same line as the
        // sidebar's first row, and the rest of the header's height is the transcript's.
        .frame(width: width, height: Geometry.chatHeaderPill + 2)
    }

    /// The pill: portrait, name, and the ⋯ that opens the bot's panel. The whole capsule is the
    /// target, so a click anywhere on the name does what the dots do.
    private func pill(width: CGFloat) -> some View {
        Button {
            store.toggleBotPanel()
        } label: {
            HStack(spacing: 7) {
                if let bot = model.selectedBot {
                    BotActivityHost(store: model.botActivityStore, botID: bot.id) { activity, _ in
                        BotAvatarView(identity: bot.id,
                                      color: store.botFaces[bot.id]?.raw,
                                      activity: activity,
                                      size: Geometry.chatHeaderAvatar,
                                      animates: activity != .idle)
                    }
                } else {
                    Avatar(title, size: .small, presence: presence)
                }

                Text(title)
                    .font(TypeScale.font(Tokens.chatHeaderTitle, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)

                // No ⋯ inside the pill: the whole capsule opens the panel, so the dots were a
                // second, smaller door drawn on the first one.
            }
            .padding(.leading, 4)
            .padding(.trailing, 12)
            .padding(.vertical, 4)
            .frame(height: Geometry.chatHeaderPill)
            // The platform's glass, matching the phone's pill: real refraction over whatever
            // scrolls behind it instead of an opaque capsule. The shadow is what makes it read as
            // floating over the content rather than pasted onto it.
            .duneGlass(Capsule(), interactive: true)
            .shadow(color: .black.opacity(hovered ? 0.45 : 0.35),
                    radius: hovered ? 16 : 12, y: 4)
            .overlay(
                // The border is the hover signal now. The old one was a scale, which resized the
                // capsule *and its hit box* on a spring — a click that arrived while the shape was
                // still moving could land outside it, which read as "the pill ignores clicks"
                // (reported 2026-11-15).
                Capsule().strokeBorder(hovered || store.isBotPanelVisible
                                       ? Tokens.borderStrong : Tokens.border,
                                       lineWidth: 1)
            )
            // A rectangle, not the capsule: the rounded ends were dead to the pointer, so aiming
            // at the corner of the pill (the shape everyone sees) did nothing.
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .animation(reduceMotion ? nil : .easeOut(duration: Motion.Duration.micro), value: hovered)
        .onHover { inside in
            guard inside != hovered else { return }
            hovered = inside
        }
        .frame(maxWidth: max(180, width * 0.46))
        .accessibilityLabel("\(title), bot actions")
        .accessibilityIdentifier("botPanelButton")
        .help(store.isBotPanelVisible
              ? "Close the bot panel (⌘E)"
              : "Bot panel — computer, workspace, skills, settings (⌘E)")
        .duneFocusQuiet()
    }

    /// `200 000` reads as a number; `200k` fits in a chip next to the model name.
}

// MARK: - Previews

private struct ConversationHeaderPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        VStack(spacing: 0) {
            ConversationHeader(model: store.model, store: store)
            Hairline()
            Spacer()
        }
        .frame(width: Geometry.conversationMeasure + 200, height: 200)
        .background(Tokens.canvas)
        .task { await store.attachPreviewHost() }
        .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Conversation header") {
    ConversationHeaderPreview()
}
#endif


// MARK: - Renaming the conversation

/// The conversation's name, in a sheet, for the palette and the header menu.
///
/// The panel edits it inline; this is the same field for the places that open a sheet instead.
/// It opens with the host's current name in it (`hostConversationTitle`, from the last write or
/// the roster row), so pressing Save without typing cannot clear a name by accident — an empty
/// field is a deliberate clear.
private struct MacConversationRenameSheet: View {
    @ObservedObject var model: AppModel
    @Environment(\.dismiss) private var dismiss

    @State private var draft = ""
    @State private var isSaving = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Name this conversation")
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            ConversationRenameField(draft: $draft, isSaving: isSaving) {
                Task {
                    isSaving = true
                    let name = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                    await model.renameConversation(name.isEmpty ? nil : name)
                    isSaving = false
                    dismiss()
                }
            } onCancel: {
                dismiss()
            }

            Spacer(minLength: 0)
        }
        .padding(18)
        .frame(width: 380, height: 170)
        .background(Tokens.canvas)
        .onAppear { draft = model.hostConversationTitle ?? "" }
    }
}
