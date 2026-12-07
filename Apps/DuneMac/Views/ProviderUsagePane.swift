import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The header's provider-usage pane: what each provider has left to spend right now.
///
/// One popover, drawn between the bell and the ＋ because that is where the question belongs: the
/// two buttons beside it are "what is waiting for me" and "what can I start", and this is "how much
/// is left before I start it". The numbers are the providers' own, read on the host
/// (`duned/src/provider_usage.rs`) and relayed by `GET /v1/providers/usage`; this view draws them
/// and decides nothing — no estimate, no local tally, no number the host did not send.
///
/// A provider that cannot answer is a card with the host's sentence, not a hidden row: "opencode is
/// not signed in to a plan" is information, and silence would read as zero left.
struct ProviderUsagePane: View {
    @ObservedObject var store: WorkspaceStore

    /// One number for the whole pane: how long a reset sentence may run before it is cut.
    private static let paneWidth: CGFloat = 322
    private static let cardRadius: CGFloat = 11
    private static let gauge: CGFloat = 34

    var body: some View {
        VStack(alignment: .leading, spacing: 11) {
            header

            if let failure = store.model.providerUsageFailure {
                failureCard(failure)
            } else if let usage = store.model.providerUsage, !usage.providers.isEmpty {
                ForEach(usage.providers) { provider in
                    providerCard(provider)
                }
                if !usage.hasNumbers {
                    Text(usage.providers.allSatisfy { $0.note == nil }
                         ? "Neither provider is reporting limits on this host yet."
                         : "Nothing left to show until a provider reports.")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else if store.model.providerUsageLoading {
                loadingCard
            } else {
                Text("Ask the host what is left")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textDim)
            }

            footer
        }
        .padding(13)
        .frame(width: Self.paneWidth, alignment: .leading)
        .background(Tokens.surface)
        // Read on open, never on a timer: the host starts an opencode server for the question, and
        // a popover nobody is looking at has no business doing that.
        .task { await store.model.loadProviderUsage() }
    }

    // MARK: Pieces

    private var header: some View {
        HStack(spacing: 6) {
            Text("USAGE")
                .font(.system(size: 10, weight: .semibold))
                .tracking(0.7)
                .foregroundStyle(Tokens.textMuted)
            Spacer(minLength: 0)
            Button {
                Task { await store.model.loadProviderUsage() }
            } label: {
                Image(systemName: "arrow.clockwise")
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(store.model.providerUsageLoading ? Tokens.textDim : Tokens.textSecondary)
                    .frame(width: 20, height: 20)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(store.model.providerUsageLoading)
            .help("Ask the host again")
            .duneFocusQuiet()
            .accessibilityIdentifier("usageRefresh")
        }
    }

    private func providerCard(_ provider: ProviderUsage.Provider) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 7) {
                Circle()
                    .fill(provider.available && !provider.windows.isEmpty ? Tokens.accent : Tokens.textDim)
                    .frame(width: 7, height: 7)
                Text(provider.label)
                    .font(TypeScale.font(Tokens.textSM, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer(minLength: 6)
                if provider.available, let observed = provider.observedAt {
                    Text("as of \(Self.clock(observed))")
                        .font(TypeScale.font(TypeScale.micro))
                        .foregroundStyle(Tokens.textDim)
                        .monospacedDigit()
                }
            }

            if provider.available && !provider.windows.isEmpty {
                ForEach(provider.windows) { window in
                    windowRow(window)
                }
            } else if let note = provider.note {
                Text(note)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text("No limits are reported for this provider.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: Self.cardRadius, style: .continuous)
                .fill(Tokens.canvas)
        )
        .overlay(
            RoundedRectangle(cornerRadius: Self.cardRadius, style: .continuous)
                .strokeBorder(Tokens.border, lineWidth: 1)
        )
    }

    /// One allowance: the ring says how much is left at a glance, the words say it exactly, and the
    /// second line is when the window turns over.
    private func windowRow(_ window: ProviderUsage.Window) -> some View {
        HStack(spacing: 10) {
            ring(window)
            VStack(alignment: .leading, spacing: 1) {
                Text(window.label)
                    .font(TypeScale.font(Tokens.textSM))
                    .foregroundStyle(Tokens.textPrimary)
                Text(resetLine(window))
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textDim)
                    .lineLimit(1)
            }
            Spacer(minLength: 6)
            Text(remainingLine(window))
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(tone(window))
                .monospacedDigit()
                .lineLimit(1)
        }
    }

    private func ring(_ window: ProviderUsage.Window) -> some View {
        let remaining = (window.remainingPercent ?? 0) / 100
        return ZStack {
            Circle()
                .strokeBorder(Tokens.borderStrong, lineWidth: 3)
            Circle()
                .trim(from: 0, to: max(0.001, min(1, remaining)))
                .stroke(tone(window), style: StrokeStyle(lineWidth: 3, lineCap: .round))
                .rotationEffect(.degrees(-90))
            Text(window.remainingPercent == nil ? "—" : "\(Int((window.remainingPercent ?? 0).rounded()))")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Tokens.textSecondary)
                .monospacedDigit()
        }
        .frame(width: Self.gauge, height: Self.gauge)
        .accessibilityHidden(true)
    }

    /// The colour of "how much is left": the accent while there is room, the warning when a window
    /// is nearly spent, the danger tone when it is gone. A number the eye can sort without reading.
    private func tone(_ window: ProviderUsage.Window) -> Color {
        guard let remaining = window.remainingPercent else { return Tokens.textDim }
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
        let phrase = formatter.localizedString(for: resets, relativeTo: Date())
        return "resets \(phrase)"
    }

    private var loadingCard: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Asking the host…")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 11)
        .padding(.vertical, 12)
    }

    private func failureCard(_ sentence: String) -> some View {
        Text(sentence)
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(Tokens.warning)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 11)
            .padding(.vertical, 10)
            .background(
                RoundedRectangle(cornerRadius: Self.cardRadius, style: .continuous)
                    .fill(Tokens.canvas)
            )
            .overlay(
                RoundedRectangle(cornerRadius: Self.cardRadius, style: .continuous)
                    .strokeBorder(Tokens.border, lineWidth: 1)
            )
    }

    private var footer: some View {
        HStack(spacing: 6) {
            Text(footerLine)
                .font(TypeScale.font(TypeScale.micro))
                .foregroundStyle(Tokens.textDim)
            Spacer(minLength: 0)
        }
    }

    private var footerLine: String {
        if let failure = store.model.providerUsageFailure, !failure.isEmpty {
            return "last check could not be answered"
        }
        if let checked = store.model.providerUsage?.checkedAt {
            return "checked \(Self.clock(checked))"
        }
        return store.model.providerUsageLoading ? "checking…" : "not checked yet"
    }

    private static func clock(_ date: Date) -> String {
        date.formatted(date: .omitted, time: .shortened)
    }
}
