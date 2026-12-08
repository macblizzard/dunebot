import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// What each provider has left, on the phone.
///
/// The Mac's header gauge asks `GET /v1/providers/usage`; this is the phone's door to the same
/// route, behind the gauge beside the bell. One press, one answer: the host caches the opencode
/// half for a minute, and nothing here polls. A provider that cannot answer is a row with the
/// host's sentence, never a zero — silence would read as "nothing left".
struct ProviderUsageSheet: View {
    @ObservedObject var model: AppModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                if let failure = model.providerUsageFailure {
                    Section {
                        Text(failure)
                            .font(.system(size: TypeScale.sm))
                            .foregroundStyle(Tokens.warning)
                    }
                }

                if let usage = model.providerUsage, !usage.providers.isEmpty {
                    ForEach(usage.providers) { provider in
                        Section {
                            if provider.available, !provider.windows.isEmpty {
                                ForEach(provider.windows) { window in
                                    windowRow(window)
                                }
                            } else {
                                Text(provider.note ?? "No limits are reported for this provider.")
                                    .font(.system(size: TypeScale.sm))
                                    .foregroundStyle(Tokens.textMuted)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        } header: {
                            HStack(spacing: 6) {
                                Circle()
                                    .fill(provider.available && !provider.windows.isEmpty
                                          ? Tokens.accent : Tokens.textTertiary)
                                    .frame(width: 6, height: 6)
                                Text(provider.label)
                                Spacer(minLength: 0)
                                if provider.available, let observed = provider.observedAt {
                                    Text("as of \(Self.clock(observed))")
                                        .font(.system(size: TypeScale.label))
                                        .foregroundStyle(Tokens.textTertiary)
                                        .textCase(nil)
                                }
                            }
                        }
                    }
                    if !usage.hasNumbers {
                        Section {
                            Text(usage.providers.allSatisfy { $0.note == nil }
                                 ? "Neither provider is reporting limits on this host yet."
                                 : "Nothing left to show until a provider reports.")
                                .font(.system(size: TypeScale.sm))
                                .foregroundStyle(Tokens.textTertiary)
                        }
                    }
                } else if model.providerUsageLoading {
                    Section {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Asking the host…")
                                .font(.system(size: TypeScale.sm))
                                .foregroundStyle(Tokens.textMuted)
                        }
                    }
                } else if model.providerUsageFailure == nil {
                    Section {
                        Text("Ask the host what is left")
                            .font(.system(size: TypeScale.sm))
                            .foregroundStyle(Tokens.textTertiary)
                    }
                }
            }
            .navigationTitle("Usage")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button("Done") { dismiss() }
                        .duneFocusQuiet()
                }
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        Task { await model.loadProviderUsage() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .disabled(model.providerUsageLoading)
                    .accessibilityLabel("Ask the host again")
                    .duneFocusQuiet()
                }
            }
            .safeAreaInset(edge: .bottom) {
                Text(footerLine)
                    .font(.system(size: TypeScale.label))
                    .foregroundStyle(Tokens.textTertiary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 20)
                    .padding(.vertical, 8)
            }
        }
        // Read on open, never on a timer: the host starts an opencode server for the question.
        .task { await model.loadProviderUsage() }
    }

    private func windowRow(_ window: ProviderUsage.Window) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(window.label)
                    .font(.system(size: TypeScale.sm))
                    .foregroundStyle(Tokens.textPrimary)
                Text(resetLine(window))
                    .font(.system(size: TypeScale.label))
                    .foregroundStyle(Tokens.textTertiary)
            }
            Spacer(minLength: 8)
            Text(remainingLine(window))
                .font(.system(size: TypeScale.sm, weight: .medium))
                .foregroundStyle(tone(window))
                .monospacedDigit()
        }
    }

    private func tone(_ window: ProviderUsage.Window) -> Color {
        guard let remaining = window.remainingPercent else { return Tokens.textTertiary }
        if remaining <= 2 { return Tokens.danger }
        if remaining <= 20 { return Tokens.warning }
        return Tokens.accentText
    }

    private func remainingLine(_ window: ProviderUsage.Window) -> String {
        guard let remaining = window.remainingPercent else { return "—" }
        return "\(Int(remaining.rounded()))% left"
    }

    private func resetLine(_ window: ProviderUsage.Window) -> String {
        guard let resets = window.resetsAt else { return "no reset time given" }
        let formatter = RelativeDateTimeFormatter()
        formatter.unitsStyle = .abbreviated
        return "resets \(formatter.localizedString(for: resets, relativeTo: Date()))"
    }

    private var footerLine: String {
        if let failure = model.providerUsageFailure, !failure.isEmpty {
            return "last check could not be answered"
        }
        if let checked = model.providerUsage?.checkedAt {
            return "checked \(Self.clock(checked))"
        }
        return model.providerUsageLoading ? "checking…" : "not checked yet"
    }

    private static func clock(_ date: Date) -> String {
        date.formatted(date: .omitted, time: .shortened)
    }
}
