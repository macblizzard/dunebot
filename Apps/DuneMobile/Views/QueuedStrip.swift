import SwiftUI
import DuneKit
import DuneUI

/// Messages waiting behind the running turn, above the composer: one row per queued message with
/// Edit (put the words back in the draft), Send now (promote it and stop the current turn) and
/// Delete (cancel it before the model sees it).
struct QueuedStrip: View {
    let entries: [TranscriptEntry]
    let onEdit: (TranscriptEntry) -> Void
    let onSendNow: (TranscriptEntry) -> Void
    let onDelete: (TranscriptEntry) -> Void
    /// While a queue operation or reconcile is in flight, or the cache is offline, every remote
    /// queue control is disabled so a tap cannot double-remove or double-promote.
    var busy: Bool = false
    /// Queued rows painted from local cache; still readable, never a live claim.
    var cached: Bool = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: "clock.arrow.circlepath")
                    .font(.system(size: 11, weight: .semibold))
                Text(cached ? "CACHED QUEUE · \(entries.count)" : "QUEUED · \(entries.count)")
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                    .tracking(0.5)
                Spacer(minLength: 0)
                Text(cached ? "Reconnect to change" : (busy ? "Updating queue…" : "Waiting behind this turn"))
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
            }
            .foregroundStyle(Tokens.textSecondary)
            ForEach(entries) { entry in
                HStack(alignment: .center, spacing: 8) {
                    Text("#\(entry.queued ?? 1)")
                        .font(.system(size: 10, weight: .semibold, design: .monospaced))
                        .foregroundStyle(Tokens.accentText)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 2)
                        .background(Tokens.accentSoft, in: Capsule())
                    Text(entry.displayText.replacingOccurrences(of: "\n", with: " "))
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)
                    Spacer(minLength: 6)
                    Button {
                        onEdit(entry)
                    } label: {
                        Image(systemName: "pencil")
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .disabled(busy || cached)
                    .accessibilityLabel("Edit queued message")
                    Button {
                        onSendNow(entry)
                    } label: {
                        Image(systemName: "play.fill")
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .disabled(busy || cached)
                    .accessibilityLabel("Send queued message now")
                    Button {
                        onDelete(entry)
                    } label: {
                        Image(systemName: "trash")
                            .frame(width: 28, height: 28)
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .disabled(busy || cached)
                    .accessibilityLabel("Delete queued message")
                }
                .foregroundStyle(Tokens.textSecondary)
                .padding(.vertical, 5)
                .padding(.horizontal, 8)
                .background(Tokens.surface.opacity(0.65), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(Tokens.surface.opacity(0.94))
        .overlay(alignment: .top) { Rectangle().fill(Tokens.border.opacity(0.6)).frame(height: 0.5) }
        .accessibilityIdentifier("queuedStrip")
    }
}
