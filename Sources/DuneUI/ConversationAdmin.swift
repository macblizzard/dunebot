import DuneKit
import SwiftUI

// MARK: - Renaming a conversation

/// The conversation's own name, edited in place.
///
/// A rename is not a message: the host writes the title beside the conversation
/// (`PATCH /v1/bots/{bot}/conversation`), so the bot never reads its own name in its transcript. The
/// field therefore saves a *label*, and the button says **Save** rather than Send.
///
/// The draft is owned by the caller (a `@State` in the panel or the sheet), so one view can be used
/// by an inline row on the Mac and by a sheet on the phone without either owning the other's state.
/// An empty field is a deliberate **clear**, not a no-op — the route reads an explicit empty title
/// as "this conversation has no name".
public struct ConversationRenameField: View {
    @Binding private var draft: String
    private let isSaving: Bool
    private let onSave: () -> Void
    private let onCancel: () -> Void

    /// The host's ceiling for a title (`duned/src/conversation.rs`): 200 characters, trimmed.
    public static let titleLimit = 200

    public init(draft: Binding<String>,
                isSaving: Bool = false,
                onSave: @escaping () -> Void,
                onCancel: @escaping () -> Void) {
        self._draft = draft
        self.isSaving = isSaving
        self.onSave = onSave
        self.onCancel = onCancel
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            nameField
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(Tokens.textPrimary)
                .onSubmit(onSave)
                .accessibilityIdentifier("conversationRenameField")

            HStack(spacing: 8) {
                Text(draft.isEmpty
                     ? "An empty name clears it."
                     : "\(draft.count) of \(Self.titleLimit)")
                    .font(TypeScale.font(TypeScale.micro))
                    .monospacedDigit()
                    .foregroundStyle(draft.count > Self.titleLimit ? Tokens.danger : Tokens.textDim)

                Spacer(minLength: 8)

                Button("Cancel", action: onCancel)
                    .buttonStyle(.plain)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .duneFocusQuiet()

                Button(action: onSave) {
                    HStack(spacing: 6) {
                        if isSaving { ProgressView().controlSize(.mini).scaleEffect(0.7) }
                        Text("Save")
                            .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                    }
                    .padding(.horizontal, 12)
                    .frame(height: 26)
                    .background(Capsule().fill(Tokens.accentText.opacity(0.16)))
                    .foregroundStyle(Tokens.accentText)
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .disabled(isSaving || draft.count > Self.titleLimit)
                .duneFocusQuiet()
                .accessibilityIdentifier("conversationRenameSave")
            }
        }
        .padding(10)
        .background(Tokens.surface.opacity(0.7),
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous))
    }

    /// The field itself. Platforms differ on the border style and nothing else, so the choice is
    /// the one thing `#if` covers rather than a conditional modifier chain.
    @ViewBuilder
    private var nameField: some View {
        #if os(macOS)
        TextField("Name this conversation", text: $draft)
            .textFieldStyle(.roundedBorder)
        #else
        TextField("Name this conversation", text: $draft)
        #endif
    }
}

// MARK: - The archive

/// The conversations a reset or an archive put away, read-only.
///
/// Read-only is the whole point: the words are still on the host — `POST …/conversation/reset`
/// archives them, it never deletes a row — but the daemon pages only the **current** conversation
/// (`GET /v1/bots/{bot}/messages`), so there is no route that reads an archived one back. What this
/// sheet can honestly show is the record the archive route reports: the name, how many messages it
/// kept, when they were said, and when the conversation was put away. It draws no composer and
/// offers no verb, because a control that would have to invent history is worse than a sentence
/// saying where the history is.
public struct ArchivedConversationList: View {
    private let rows: [HostArchivedConversation]
    private let problem: String?
    private let isLoading: Bool
    private let onReload: () -> Void

    @State private var opened: HostArchivedConversation?

    public init(rows: [HostArchivedConversation],
                problem: String? = nil,
                isLoading: Bool = false,
                onReload: @escaping () -> Void = {}) {
        self.rows = rows
        self.problem = problem
        self.isLoading = isLoading
        self.onReload = onReload
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Image(systemName: "archivebox")
                    .foregroundStyle(Tokens.textSecondary)
                VStack(alignment: .leading, spacing: 1) {
                    Text("Previous conversations")
                        .font(TypeScale.font(TypeScale.md, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                    Text(rows.isEmpty
                         ? "Nothing has been put away yet"
                         : "\(rows.count) kept on the host")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                }
                Spacer(minLength: 8)
                Button(action: onReload) {
                    Image(systemName: "arrow.clockwise")
                        .foregroundStyle(Tokens.textSecondary)
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel("Reload the archive")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)

            Divider()

            if isLoading {
                ProgressView()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let problem {
                sentence(problem, symbol: "exclamationmark.triangle")
            } else if rows.isEmpty {
                sentence("Resetting or archiving this bot's conversation keeps every message here.",
                         symbol: "archivebox")
            } else {
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(rows) { row in
                            Button { opened = row } label: { rowLabel(row) }
                                .buttonStyle(.plain)
                                .duneFocusQuiet()
                            Divider().padding(.leading, 14)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Tokens.canvas)
        .sheet(item: $opened) { row in
            ArchivedConversationRecord(row: row)
        }
    }

    private func rowLabel(_ row: HostArchivedConversation) -> some View {
        HStack(spacing: 10) {
            Image(systemName: "text.bubble")
                .font(.system(size: 13))
                .foregroundStyle(Tokens.textSecondary)
                .frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                Text(row.displayTitle ?? "Untitled conversation")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                Text(ArchivedConversationRecord.subtitle(row))
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textDim)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Image(systemName: "lock")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Tokens.textDim)
        }
        .padding(.horizontal, 14)
        .frame(height: 46)
        .contentShape(Rectangle())
    }

    private func sentence(_ text: String, symbol: String) -> some View {
        VStack(spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 24, weight: .light))
                .foregroundStyle(Tokens.textDim)
            Text(text)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// One archived conversation's **record**: what the host says it kept, and nothing invented.
///
/// There is no transcript here on purpose — the daemon has no route that pages an archived
/// conversation — and the sheet says so rather than drawing an empty chat that would read as "this
/// conversation was empty".
public struct ArchivedConversationRecord: View {
    public let row: HostArchivedConversation
    @Environment(\.dismiss) private var dismiss

    public init(row: HostArchivedConversation) { self.row = row }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 8) {
                Image(systemName: "archivebox")
                    .foregroundStyle(Tokens.textSecondary)
                Text(row.displayTitle ?? "Untitled conversation")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(2)
                Spacer(minLength: 8)
                Button("Done") { dismiss() }
                    .buttonStyle(.plain)
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .foregroundStyle(Tokens.accentText)
                    .duneFocusQuiet()
            }

            VStack(alignment: .leading, spacing: 6) {
                detail("Messages", "\(row.messages)")
                if let first = row.firstAt { detail("First said", Self.stamp(first)) }
                if let last = row.lastAt { detail("Last said", Self.stamp(last)) }
                if let archived = row.archivedAt { detail("Archived", Self.stamp(archived)) }
            }

            Text("This conversation's words stay on the host. Its transcript is not readable from here — "
                 + "the host only pages the conversation it is currently having — so this is the record "
                 + "the archive keeps, not a reopened chat.")
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            Spacer(minLength: 0)
        }
        .padding(18)
        .frame(minWidth: 320, minHeight: 240, alignment: .topLeading)
        .background(Tokens.canvas)
        .accessibilityIdentifier("archivedConversationRecord")
    }

    private func detail(_ label: String, _ value: String) -> some View {
        HStack(spacing: 8) {
            Text(label)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textDim)
                .frame(width: 90, alignment: .leading)
            Text(value)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textPrimary)
            Spacer(minLength: 0)
        }
    }

    static func subtitle(_ row: HostArchivedConversation) -> String {
        var parts: [String] = []
        parts.append("\(row.messages) message\(row.messages == 1 ? "" : "s")")
        if let archived = row.archivedAt { parts.append("archived \(stamp(archived))") }
        return parts.joined(separator: " · ")
    }

    static func stamp(_ date: Date) -> String {
        let formatter = DateFormatter()
        formatter.dateStyle = .medium
        formatter.timeStyle = .short
        return formatter.string(from: date)
    }
}
