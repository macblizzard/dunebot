import SwiftUI
import UIKit
import DuneKit
import DuneUI
import DuneAppKit

/// Stable identity for the tool details modal. Scoped to host origin, bot, conversation and the
/// exact transcript entry (plus the live call id when the entry is a running tool row), so a
/// reused cell or a same-named call in another chat can never be substituted.
struct ToolDetailsSelection: Identifiable, Equatable {
    struct Identity: Equatable {
        let origin: String
        let botID: String
        let sessionID: SessionID?
        let entryID: String
        let callID: String?
    }

    let identity: Identity
    let entry: TranscriptEntry

    var id: String {
        [identity.origin, identity.botID, identity.sessionID ?? "", identity.entryID, identity.callID ?? ""]
            .joined(separator: "|")
    }
}

/// Full tool-call details: complete invocation, complete result/output, copy actions and honest
/// missing-data states. Content is rebuilt only when the selected payload or running state changes.
struct ToolDetailsSheet: View {
    let entry: TranscriptEntry
    let isRunning: Bool
    let isStale: Bool
    let onDone: () -> Void

    @State private var content: ToolDetailsContent

    init(entry: TranscriptEntry, isRunning: Bool, isStale: Bool, onDone: @escaping () -> Void) {
        self.entry = entry
        self.isRunning = isRunning
        self.isStale = isStale
        self.onDone = onDone
        _content = State(initialValue: ToolDetailsContent.make(entry: entry, isRunning: isRunning))
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    header
                    if isStale { staleNote }
                    actions
                    invocationSection
                    outputSection
                    metadataSection
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .background(Tokens.canvas)
            .navigationTitle(content.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { onDone() }
                        .accessibilityIdentifier("toolDetailsDone")
                        .duneFocusQuiet()
                }
            }
        }
        .onChange(of: entry.tool) { _, _ in refresh() }
        .onChange(of: isRunning) { _, _ in refresh() }
        .onChange(of: entry.id) { _, _ in refresh() }
    }

    private func refresh() {
        content = ToolDetailsContent.make(entry: entry, isRunning: isRunning)
    }

    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(content.name)
                .font(.system(.headline, design: .monospaced))
                .foregroundStyle(Tokens.textPrimary)
                .textSelection(.enabled)
            Spacer(minLength: 8)
            statusPill
        }
    }

    private var statusPill: some View {
        Text(content.status.label)
            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
            .foregroundStyle(statusColor)
            .padding(.horizontal, 9)
            .padding(.vertical, 4)
            .background(Capsule().fill(Tokens.surfaceRaised))
            .accessibilityLabel("Status: \(content.status.label)")
    }

    private var statusColor: Color {
        switch content.status {
        case .running: return Tokens.accentText
        case .completed: return Tokens.textSecondary
        case .failed: return Tokens.danger
        case .cancelled: return Tokens.warning
        }
    }

    private var staleNote: some View {
        Text("Last known details — this call is no longer in the open transcript.")
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.textMuted)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .fill(Tokens.warningSoft))
    }

    private var actions: some View {
        HStack(spacing: 10) {
            Button {
                guard let text = content.copyInvocationText else { return }
                UIPasteboard.general.string = text
                Haptics.selection()
            } label: {
                Label("Copy invocation", systemImage: "doc.on.doc")
            }
            .disabled(content.copyInvocationText == nil)
            .duneFocusQuiet()
            .accessibilityIdentifier("toolDetailsCopyInvocation")

            Button {
                guard let text = content.copyOutputText else { return }
                UIPasteboard.general.string = text
                Haptics.selection()
            } label: {
                Label("Copy output", systemImage: "doc.on.doc")
            }
            .disabled(content.copyOutputText == nil)
            .duneFocusQuiet()
            .accessibilityIdentifier("toolDetailsCopyOutput")
        }
        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
        .buttonStyle(.bordered)
        .buttonBorderShape(.capsule)
        .controlSize(.small)
    }

    private var invocationSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionTitle("Invocation")
            if let invocation = content.invocation {
                monoBox(invocation)
            } else {
                Text(content.invocationPlaceholder ?? ToolDetailsContent.missingInvocation)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
                if let summary = content.summary, !summary.isEmpty {
                    Text("Summary only (not the full invocation)")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.textTertiary)
                    monoBox(summary)
                }
            }
        }
    }

    private var outputSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionTitle("Output")
            if let output = content.output {
                monoBox(output)
            } else if let placeholder = content.outputPlaceholder {
                Text(placeholder)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
            }
            if let raw = content.rawResult {
                Text("Raw result (JSON and error fields)")
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                    .foregroundStyle(Tokens.textTertiary)
                    .padding(.top, 4)
                monoBox(raw)
            }
        }
    }

    private var metadataSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let exit = content.exitCode {
                metadataRow("Exit code", "\(exit)")
            }
            if let duration = content.duration {
                metadataRow("Duration", duration)
            }
            if !content.notes.isEmpty {
                metadataRow("Notes", content.notes.joined(separator: " · "))
            }
            if !content.rowSummary.isEmpty {
                Text("Row summary (preview): \(content.rowSummary)")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
            .foregroundStyle(Tokens.textSecondary)
            .textCase(.uppercase)
    }

    private func metadataRow(_ label: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(label)
                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                .foregroundStyle(Tokens.textTertiary)
            Text(value)
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(Tokens.textSecondary)
                .textSelection(.enabled)
        }
    }

    private func monoBox(_ text: String) -> some View {
        Text(text)
            .font(.system(.footnote, design: .monospaced))
            .foregroundStyle(Tokens.textSecondary)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(10)
            .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .fill(Tokens.sheetInset))
            .overlay(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .strokeBorder(Tokens.border, lineWidth: 0.5))
    }
}
