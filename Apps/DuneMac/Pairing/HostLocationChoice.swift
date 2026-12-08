import DuneKit
import DuneUI
import SwiftUI

/// The one question the Mac's sign-in screens ask first: is the host this Mac, or another machine?
///
/// It is a choice, not a hidden default. A person who has just installed the app can put the host
/// on the Mac in front of them, and a person with a host on a Linux box or a tailnet keeps the
/// address form. Saying which one is the difference between "the app wants something I do not have"
/// and "the app can make it".
enum MacHostLocation: String, CaseIterable, Identifiable {
    case thisMac
    case anotherMachine

    var id: String { rawValue }

    var title: String {
        switch self {
        case .thisMac: return "This Mac"
        case .anotherMachine: return "Another machine"
        }
    }

    var detail: String {
        switch self {
        case .thisMac: return "Install the host here"
        case .anotherMachine: return "Use a host you already run"
        }
    }

    var symbol: String {
        switch self {
        case .thisMac: return "desktopcomputer"
        case .anotherMachine: return "network"
        }
    }

    /// Which way a screen opens when it has not been told. A Mac that already knows a loopback host
    /// — or knows none at all — starts on **This Mac**; a Mac with a tailnet or LAN host saved
    /// starts on the form, because typing an address it already has would be the app forgetting.
    static func preferred(savedHosts: [SavedHostRow]) -> MacHostLocation {
        if savedHosts.contains(where: { $0.reach == .loopback }) { return .thisMac }
        return savedHosts.isEmpty ? .thisMac : .anotherMachine
    }
}

/// Two tiles, side by side, one selected. The whole tile is the target, and the selected one is a
/// filled surface with the accent border — the same press language as the rest of the window.
struct HostLocationChoice: View {
    @Binding var location: MacHostLocation

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Where is the host?")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            HStack(spacing: 8) {
                ForEach(MacHostLocation.allCases) { candidate in
                    tile(candidate)
                }
            }
        }
    }

    private func tile(_ candidate: MacHostLocation) -> some View {
        let selected = candidate == location
        return Button {
            location = candidate
        } label: {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: candidate.symbol)
                    .font(.system(size: 11))
                    .foregroundStyle(selected ? Tokens.accentText : Tokens.textMuted)
                    .padding(.top, 1)

                VStack(alignment: .leading, spacing: 2) {
                    Text(candidate.title)
                        .font(TypeScale.font(TypeScale.sm, weight: .medium))
                        .foregroundStyle(Tokens.textPrimary)
                    Text(candidate.detail)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer(minLength: 0)

                Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 11))
                    .foregroundStyle(selected ? Tokens.accent : Tokens.borderStrong)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? Tokens.sheetInset : Color.clear,
                        in: RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .stroke(selected ? Tokens.accent : Tokens.borderGrouped, lineWidth: 1)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
        .accessibilityLabel("\(candidate.title), \(candidate.detail)")
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }
}

/// The state of the host on this Mac: not here, installing, stopped, or running — with the one
/// button that changes it. The install is a press, never a side effect of opening the screen.
struct LocalHostCard: View {
    @ObservedObject var installer: LocalHostInstaller

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 7) {
                Circle()
                    .fill(dot)
                    .frame(width: 6, height: 6)
                Text(headline)
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer(minLength: 0)
            }

            if let install = installer.dockerInstall {
                VStack(alignment: .leading, spacing: 7) {
                    HStack(spacing: 7) {
                        ProgressView()
                            .controlSize(.small)
                        Text(install.step.words(for: install.runtime))
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textPrimary)
                    }
                    Text("This runs in the background. macOS may ask for your password once — "
                         + "leave this window open.")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } else if case .installing(let step) = installer.phase {
                HStack(spacing: 7) {
                    ProgressView()
                        .controlSize(.small)
                    Text(step.words)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            } else {
                Text(caption)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if let message = installer.failureMessage {
                Text(message)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.danger)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }

            if showsRequirements { requirements }

            action
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.sheetInset,
                    in: RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
    }

    /// Only actual blockers bring this list back: during a runtime install the screen is one
    /// progress sentence, not a checklist.
    private var showsRequirements: Bool {
        switch installer.phase {
        case .absent, .dockerMissing, .dockerProblem: return true
        case .installing, .installingDocker, .running, .stopped, .unknown: return false
        }
    }

    private var requirements: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text("Good to know")
                .font(TypeScale.font(TypeScale.label, weight: .medium))
                .foregroundStyle(Tokens.textGroupedSecondary)
            ForEach([
                "Docker (Docker Desktop, Colima or OrbStack), running, with Linux containers",
                "2 GB of memory for Docker is recommended — less still starts, it may just be slower",
                "About 3 GB of free disk — the image is 1.1 GB and the host's data lives beside it",
                "Port 127.0.0.1:8788 free on this Mac",
            ], id: \.self) { line in
                HStack(alignment: .top, spacing: 5) {
                    Text("·")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textTertiary)
                    Text(line)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(.top, 2)
    }

    private var dot: Color {
        switch installer.phase {
        case .running: return Tokens.accent
        case .absent: return Tokens.borderStrong
        case .stopped, .dockerMissing, .dockerProblem: return Tokens.warning
        case .installing, .installingDocker, .unknown: return Tokens.textTertiary
        }
    }

    private var headline: String {
        switch installer.phase {
        case .running: return "The host is running on this Mac"
        case .installing: return "Installing the host"
        case .installingDocker(let runtime, _): return "Installing \(runtime.title)"
        case .stopped: return "The host container is installed, but not running"
        case .absent: return "The full host is not on this Mac yet"
        case .dockerMissing: return "Docker is not on this Mac yet"
        case .dockerProblem: return "Docker cannot run the host yet"
        case .unknown: return "Checking for a host on this Mac…"
        }
    }

    private var caption: String {
        switch installer.phase {
        case .running(let version):
            let build = version.map { "duned \($0) at " } ?? ""
            return "\(build)\(LocalHostInstaller.address) — four harnesses, the bot desktop and "
                + "the bot browser are inside it. First time on this host? The name and password "
                + "you enter below create its first account."
        case .stopped:
            return "Start it, then sign in with an account on this host. The Docker runtime has to "
                + "be running."
        case .unknown:
            return "One moment — nothing is installed or started without your press."
        case .dockerMissing:
            return "The host runs in Docker. Pick Docker Desktop, Colima or OrbStack below: the app "
                + "downloads, installs and starts it, then sets up the host. Nothing needs Terminal."
        case .dockerProblem:
            return "Docker is here, but the host cannot start in it as it is. The reason is below; "
                + "fix it, then check again."
        case .installingDocker(let runtime, let step):
            return step.words(for: runtime)
        case .absent, .installing:
            return "One container with everything inside: duned, four harnesses, the bot desktop and "
                + "the bot browser. About 1.1 GB, published on this Mac's loopback only."
        }
    }

    @ViewBuilder
    private var action: some View {
        switch installer.phase {
        case .dockerMissing:
            VStack(alignment: .leading, spacing: 7) {
                Text("Install a Docker runtime")
                    .font(TypeScale.font(TypeScale.label, weight: .medium))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                ForEach(LocalHostInstaller.Runtime.allCases) { runtime in
                    runtimeRow(runtime)
                }
                TextButton("Check again") {
                    Task { await installer.refresh() }
                }
            }
        case .absent:
            HStack(spacing: 8) {
                DuneButton("Set up this Mac",
                           systemImage: "arrow.down.circle",
                           kind: .primary,
                           isBusy: installer.isBusy) {
                    Task { await installer.install() }
                }
                TextButton("Check again") {
                    Task { await installer.refresh() }
                }
            }
        case .dockerProblem:
            HStack(spacing: 8) {
                if installer.canOpenDockerApp {
                    DuneButton("Open Docker Desktop",
                               systemImage: "arrow.up.forward.app",
                               kind: .primary) {
                        installer.openDocker()
                    }
                }
                TextButton("Check again") {
                    Task { await installer.refresh() }
                }
            }
        case .stopped:
            HStack(spacing: 8) {
                DuneButton("Start the host",
                           systemImage: "play.fill",
                           kind: .primary,
                           isBusy: installer.isBusy) {
                    Task { await installer.start() }
                }
                TextButton("Check again") {
                    Task { await installer.refresh() }
                }
            }
        case .installing, .installingDocker, .running, .unknown:
            EmptyView()
        }
    }

    /// One runtime, as a whole-row target: the press is the confirmation, and the sentence under
    /// the name is the whole difference between the three ways to run Linux containers here.
    private func runtimeRow(_ runtime: LocalHostInstaller.Runtime) -> some View {
        Button {
            Task { await installer.installDocker(runtime) }
        } label: {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: runtime.symbol)
                    .font(.system(size: 11))
                    .foregroundStyle(Tokens.accentText)
                    .frame(width: 14)
                    .padding(.top, 1)
                VStack(alignment: .leading, spacing: 1) {
                    Text(runtime.title)
                        .font(TypeScale.font(TypeScale.sm, weight: .medium))
                        .foregroundStyle(Tokens.textPrimary)
                    Text(runtime.detail)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                Image(systemName: "arrow.down.circle")
                    .font(.system(size: 11))
                    .foregroundStyle(Tokens.accentText)
                    .padding(.top, 1)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Tokens.canvas,
                        in: RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .stroke(Tokens.borderGrouped, lineWidth: 1)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
        .accessibilityLabel("Install \(runtime.title). \(runtime.detail)")
    }
}

/// The one screen an owner sees while a Docker runtime is being installed and started. The card
/// carries the same sentence; this is the full-window version so the form behind it does not look
/// like something to fill in while nothing is listening yet.
struct DockerInstallProgress: View {
    @ObservedObject var installer: LocalHostInstaller

    var body: some View {
        if let install = installer.dockerInstall {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 9) {
                    ProgressView()
                        .controlSize(.regular)
                    Text("Installing \(install.runtime.title)…")
                        .font(TypeScale.font(TypeScale.md, weight: .medium))
                        .foregroundStyle(Tokens.textPrimary)
                }
                Text(install.step.words(for: install.runtime))
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
                Text("Dunebot is downloading, installing and starting it in the background. macOS may "
                     + "ask for your password once. You do not need Terminal or a browser.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Tokens.sheetInset,
                        in: RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
        }
    }
}
