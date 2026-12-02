import SwiftUI
import DuneKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

/// Settings ▸ Desktop, for both apps: what the host has, and the one command that changes it.
///
/// The section exists because the two facts it reports were invisible in the worst way: a person
/// with "Not in this image" and a person with the agent desktop off saw the same missing button,
/// and neither could tell whether the fix was an upgrade or one command. So the section reports
/// the host's own answer (`GET /v1/desktop`) and prints the host's own command under it.
///
/// Why a `Section` and not a pane: the Mac draws it inside a `Form`, the phone inside a `List`, and
/// both already have a header-and-footer idiom for exactly this shape. The view owns its read, so
/// neither app can wire the rows to a fetch that never happens — and the client's 12-second timeout
/// is what keeps the loading row from being a spinner that never ends.
public struct DesktopSettingsSection: View {
    /// Where the report comes from. A closure rather than a client so a preview or a test can draw
    /// the section without a host, and so neither app has to expose its pairing to this file.
    public typealias Load = () async throws -> DesktopReport

    private let load: Load

    @State private var phase: Phase = .loading
    /// The command last copied, so the tick appears on the block that was pressed and not on both.
    @State private var copied: String?
    @State private var resetTask: Task<Void, Never>?

    private enum Phase: Equatable {
        case loading
        case loaded(DesktopReport)
        /// The failure text exactly as it arrived — the pane never paraphrases an error.
        case failed(String)
    }

    public init(load: @escaping Load) {
        self.load = load
    }

    public var body: some View {
        Section {
            content
                // Inside the section, not on it: a task hung off a `Section` is a modifier on the
                // section wrapper, and a `List` is entitled to drop that half of it.
                .task {
                    guard case .loading = phase else { return }
                    await read()
                }
        } header: {
            Text("Desktop")
        } footer: {
            Text("The command is run on the host, in a shell — not in this app. This app only reports what the host says about itself.")
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: The three states

    @ViewBuilder
    private var content: some View {
        switch phase {
        case .loading:
            HStack(spacing: 8) {
                ProgressView()
                    .controlSize(.small)
                Text("Reading the host's desktop…")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textMuted)
                Spacer(minLength: 0)
            }
            .accessibilityIdentifier("desktopReportLoading")

        case .failed(let message):
            VStack(alignment: .leading, spacing: 6) {
                Text("The host's desktop could not be read.")
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                // Verbatim, and selectable: the sentence that failed is the one to quote when
                // asking why.
                Text(message)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.danger)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Try again") {
                    Task { await read() }
                }
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.accentText)
                .buttonStyle(.plain)
                .duneFocusQuiet()
            }
            .accessibilityIdentifier("desktopReportError")

        case .loaded(let report):
            botComputerRow(report.botComputer)
            agentDesktopRow(report.agentDesktop)
            commandBlock(for: report)
            if !report.botComputer.installed, !report.commands.upgrade.isEmpty {
                // Without the image there is nothing for the sidecar to sit beside, so the upgrade
                // line is the only command that would change anything.
                Text("On the host, to bring the image up to one with a screen:")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                commandLine(report.commands.upgrade)
            }
        }
    }

    // MARK: Rows

    private func botComputerRow(_ computer: DesktopReport.BotComputer) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("Bot computer")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer(minLength: 8)
                Text(computer.installed ? "Installed" : "Not in this image")
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(computer.installed ? Tokens.success : Tokens.warning)
            }
            Text(botComputerDetail(computer))
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 2)
    }

    private func agentDesktopRow(_ desktop: DesktopReport.AgentDesktop) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text("Agent desktop")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer(minLength: 8)
                Text(desktop.enabled ? "On" : "Off")
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .foregroundStyle(desktop.enabled ? Tokens.success : Tokens.textMuted)
            }
            // What it buys, in the one sentence that separates the two ways a bot can press
            // something: a name it can ask for, or a place on a picture.
            Text("A bot can drive native apps by element instead of by pixel.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if desktop.enabled, let address = desktop.address {
                Text(address)
                    .font(TypeScale.mono(TypeScale.caption))
                    .foregroundStyle(Tokens.textDim)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 2)
    }

    // MARK: The command

    @ViewBuilder
    private func commandBlock(for report: DesktopReport) -> some View {
        let command = report.flipCommand
        if command.isEmpty {
            // A host that sent no command is reported, not papered over with one the app made up.
            Text("The host sent no command for this.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
        } else {
            VStack(alignment: .leading, spacing: 6) {
                Text(report.agentDesktop.enabled
                     ? "To turn it off, run this on the host:"
                     : "To turn it on, run this on the host:")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                commandLine(command)
            }
            .padding(.vertical, 2)
        }
    }

    /// One command, monospaced and wrapping, with its Copy button. The text wraps rather than
    /// truncates: the tail of an install command is the part that says what it will do.
    private func commandLine(_ command: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Text(command)
                .font(TypeScale.mono(TypeScale.sm))
                .foregroundStyle(Tokens.textPrimary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)

            copyButton(command)
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
            .fill(Tokens.sheetInset))
    }

    private func copyButton(_ command: String) -> some View {
        let didCopy = copied == command
        return Button {
            copy(command)
        } label: {
            HStack(spacing: 4) {
                Image(systemName: didCopy ? "checkmark" : "doc.on.doc")
                    .font(.system(size: 9))
                Text(didCopy ? "Copied" : "Copy")
                    .font(TypeScale.font(TypeScale.caption))
            }
            .foregroundStyle(didCopy ? Tokens.accentText : Tokens.textMuted)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .background(Tokens.control, in: RoundedRectangle(cornerRadius: 6, style: .continuous))
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
        .accessibilityLabel(didCopy ? "Copied" : "Copy command")
    }

    // MARK: Copying

    /// The command to the platform's clipboard, in the platform's own API — the only thing in this
    /// file that differs between the two shells, which is why the section can be shared at all.
    private func copy(_ command: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(command, forType: .string)
        #else
        UIPasteboard.general.string = command
        #endif

        copied = command
        resetTask?.cancel()
        resetTask = Task { @MainActor in
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            guard !Task.isCancelled else { return }
            copied = nil
        }
    }

    // MARK: Reading

    private func read() async {
        phase = .loading
        do {
            phase = .loaded(try await load())
        } catch {
            // `localizedDescription`, so the row prints the host's refusal or the transport's own
            // sentence and never a generic one written here.
            phase = .failed(error.localizedDescription)
        }
    }

    // MARK: Words

    private func botComputerDetail(_ computer: DesktopReport.BotComputer) -> String {
        if !computer.installed {
            return "This host's image has no screen. Xvfb, x11vnc and Chromium are installed by the image, not by a bot."
        }
        let missing = computer.missingComponents
        guard !missing.isEmpty else {
            return "Xvfb, x11vnc and Chromium are in this image."
        }
        return "Missing from this image: \(Self.list(missing))."
    }

    /// "A", "A and B", "A, B and C" — one short line, with no Oxford comma to argue about.
    private static func list(_ names: [String]) -> String {
        switch names.count {
        case 0: return ""
        case 1: return names[0]
        case 2: return "\(names[0]) and \(names[1])"
        default:
            return names.dropLast().joined(separator: ", ") + " and " + (names.last ?? "")
        }
    }
}
