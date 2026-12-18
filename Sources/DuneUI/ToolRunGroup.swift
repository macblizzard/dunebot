import SwiftUI
import DuneKit

/// What a run of tool calls says about itself.
///
/// The wording lives here rather than in each app so the Mac and the phone cannot disagree about
/// whether a run is "Running 12 commands…" or "Ran 12 commands", and so the plural is decided once.
public enum ToolRunSummary {
    public static func title(count: Int, isRunning: Bool, failures: Int = 0) -> String {
        var line: String
        if isRunning {
            line = count == 1 ? "Running a command…" : "Running \(count) commands…"
        } else {
            line = count == 1 ? "Ran 1 command" : "Ran \(count) commands"
        }
        if failures > 0 {
            line += " · \(failures) failed"
        }
        return line
    }

    /// A call whose result reported a non-zero exit or an error. Read from the result only: the
    /// arguments of a `bash` call are not a failure just because they mention one.
    ///
    /// Remembered per payload: this runs from the run's header, so it is evaluated on every body
    /// pass — and a run of thirty commands with long outputs meant thirty `JSONSerialization` passes
    /// per frame, on the main actor, to draw one line of text.
    public static func failures(in run: ToolRun) -> Int {
        run.entries.filter { ToolPayload.rememberedFailure($0.tool?.content) }.count
    }
}

/// One line for a run of tool calls, with the cards behind a disclosure.
///
/// A turn can make thirty calls, and thirty cards push the answer off the screen. The run is one
/// quiet row — how many, whether it is still going, how many failed — and opening it shows the
/// calls, each of which is still its own card with its own disclosure. The row keeps its state
/// while the run grows, because the run's id is its first call.
public struct ToolRunGroup<Row: View>: View {
    private let run: ToolRun
    private let row: (TranscriptEntry) -> Row
    /// The bot whose face stands in for the run's running dot, and the colours it wears.
    private let bot: String?
    private let color: String?
    private let activity: BotAvatarActivity

    @State private var expanded = false
    @State private var hovering = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(run: ToolRun,
                bot: String? = nil,
                color: String? = nil,
                activity: BotAvatarActivity = .working,
                @ViewBuilder row: @escaping (TranscriptEntry) -> Row) {
        self.run = run
        self.bot = bot
        self.color = color
        self.activity = activity
        self.row = row
    }

    /// What the call in flight is doing, in words: the newest call in the run, read the same way
    /// a single tool's status row reads it ("running npm test", "reading package.json").
    private var runningStep: String? {
        guard run.isRunning, let tool = run.entries.last?.tool else { return nil }
        let words = ToolPhrase.phrase(name: tool.name, input: tool.args ?? tool.context ?? "")
        return words.isEmpty ? nil : words
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            header
            if expanded {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(run.entries) { entry in
                        row(entry)
                    }
                }
                .padding(.leading, 2)
                .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
    }

    private var header: some View {
        let failures = ToolRunSummary.failures(in: run)
        let summary = ToolRunSummary.title(count: run.count, isRunning: run.isRunning,
                                           failures: failures)
        // While the run is going, the line says what the bot is doing this moment — the call in
        // flight in words — instead of only counting the commands.
        let step = runningStep
        let title = step.map { ToolPhrase.capitalized($0) + "\u{2026}" } ?? summary
        return Button {
            withAnimation(.easeOut(duration: 0.16)) { expanded.toggle() }
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 9, weight: .bold))
                    .rotationEffect(.degrees(expanded ? 90 : 0))
                    .foregroundStyle(Tokens.textTertiary)
                if run.isRunning, let bot, !bot.isEmpty {
                    // The bot's own face, moving with the run's activity, is the indicator — the
                    // same acting the roster and the status row use, never a spinner glyph.
                    BotAvatarView(identity: bot,
                                  color: color,
                                  activity: activity,
                                  size: WorkingStatus.avatarSide,
                                  animates: true,
                                  animatingFrom: 0)
                }
                runTitle(title)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(failures > 0 ? Tokens.warning : Tokens.textSecondary)
                    .lineLimit(1)
                if run.isRunning, bot == nil || bot?.isEmpty == true {
                    // No identity to draw a face from: the quiet fallback dot stays.
                    Circle()
                        .fill(Tokens.accent)
                        .frame(width: 5, height: 5)
                        .opacity(0.9)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .fill(Tokens.surface.opacity(hovering || expanded ? 0.85 : 0.5))
            )
            .contentShape(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(summary)
        .accessibilityHint(expanded ? "Hides the calls" : "Shows the calls")
        .accessibilityAddTraits(.isButton)
        .duneFocusQuiet()
    }

    /// The run's title; while a step is showing, one step reels up and the next comes in from
    /// below — 0.24 s, fast-out curve — the way the reference turns its activity line over.
    @ViewBuilder
    private func runTitle(_ title: String) -> some View {
        if reduceMotion {
            Text(title)
        } else {
            ZStack(alignment: .leading) {
                Text(title)
                    .id(title)
                    .transition(.asymmetric(insertion: .move(edge: .bottom),
                                            removal: .move(edge: .top)))
            }
            .clipped()
            .animation(.timingCurve(0.22, 1, 0.36, 1, duration: 0.24), value: title)
        }
    }
}
