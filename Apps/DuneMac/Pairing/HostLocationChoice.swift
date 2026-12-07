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
    @Environment(\.openURL) private var openURL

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

            if case .installing(let step) = installer.phase {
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

    /// The requirements are shown wherever a press is the next move, so nobody starts a 1.1 GB
    /// download only to learn Docker has 1 GB of memory or the disk is full.
    private var showsRequirements: Bool {
        switch installer.phase {
        case .absent, .dockerMissing, .dockerProblem: return true
        case .installing, .running, .stopped, .unknown: return false
        }
    }

    private var requirements: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text("What it needs")
                .font(TypeScale.font(TypeScale.label, weight: .medium))
                .foregroundStyle(Tokens.textGroupedSecondary)
            ForEach([
                "Docker Desktop, running, with Linux containers",
                "At least 2 GB of memory for Docker (4 GB if you run more than one bot)",
                "About 3 GB of free disk — the image is 1.1 GB and the host's data lives beside it",
                "Port 127.0.0.1:8788 free on this Mac",
            ], id: \.self) { line in
                HStack(alignment: .top, spacing: 5) {
                    Text("·")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textDim)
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
        case .installing, .unknown: return Tokens.textDim
        }
    }

    private var headline: String {
        switch installer.phase {
        case .running: return "The host is running on this Mac"
        case .installing: return "Installing the host"
        case .stopped: return "The host container is installed, but not running"
        case .absent: return "The full host is not on this Mac yet"
        case .dockerMissing: return "Docker Desktop is needed"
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
            return "Start it, then sign in with an account on this host. Docker Desktop has to be "
                + "running."
        case .unknown:
            return "One moment — nothing is installed or started without your press."
        case .dockerMissing:
            return "The host is one container — duned, opencode/omp/codex/dsh, the bot desktop and "
                + "the browser. Install Docker Desktop (free for personal use), open it once, then "
                + "check again. No administrator password is needed for the host itself."
        case .dockerProblem:
            return "Docker is here, but the host cannot start in it as it is. The reason is below; "
                + "fix it, then check again."
        case .absent, .installing:
            return "One container with everything inside: duned, four harnesses, the bot desktop and "
                + "the bot browser. About 1.1 GB, published on this Mac's loopback only."
        }
    }

    @ViewBuilder
    private var action: some View {
        switch installer.phase {
        case .dockerMissing:
            HStack(spacing: 8) {
                DuneButton("Get Docker Desktop",
                           systemImage: "arrow.up.right.square",
                           kind: .primary) {
                    openURL(LocalHostInstaller.dockerDownload)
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
        case .installing, .running, .unknown:
            EmptyView()
        }
    }
}
