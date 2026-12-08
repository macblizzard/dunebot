import AppKit
import DuneKit
import DuneUI
import SwiftUI

/// The one screen a fresh install opens on: **connect**.
///
/// This is the window's whole content until a host is saved — not a sheet over an empty shell. A
/// person who has just dragged the app into Applications has nothing to look at behind a sheet, so
/// the first question is the one that has an answer on this Mac: is the host here, or somewhere
/// else?
///
/// **This Mac** installs and starts the full host container on a press, right in the card that lists
/// what it needs. Nothing about that path needs a terminal, a shell command or the host's own
/// `/setup` page: once the container answers, the username and password typed below create the first
/// account through the host's account login route — the local container sets `DUNED_ACCOUNT_BOOTSTRAP=1`
/// for exactly that reason. **Another machine** keeps the address form, and the link to that host's
/// own `/setup` page is beside the field.
///
/// The same view, with `OnboardingFlow.anotherHost`, is what Settings → Connection → **Add a host**
/// puts in a sheet: the same screen, because there is only one.
struct OnboardingView: View {
    @ObservedObject var store: WorkspaceStore
    let flow: OnboardingFlow

    @Environment(\.dismiss) private var dismiss

    @State private var host = ""
    @State private var username = ""
    @State private var password = ""
    /// A refusal that is not the store's: the address field's own sentence, before anything is
    /// sent. Shown in the same row as the host's answer, so there is one place to look.
    @State private var fieldNote: String?
    /// Which command was just copied, for the two seconds the row says "Copied".
    @State private var copied: String?
    /// The other machine's own installation, folded away: that host needs a command once, but a
    /// screen for connecting to a host should not lead with one.
    @State private var showsRemoteSetup = false
    /// This Mac's host: the "This Mac" half of the first question, installed on a press.
    @StateObject private var localHost = LocalHostInstaller()
    /// The first question on the connect screen: the host is this Mac, or another machine.
    @State private var location: MacHostLocation
    @FocusState private var focus: Field?

    private enum Field: Hashable {
        case host
        case username
        case password
    }

    init(store: WorkspaceStore, flow: OnboardingFlow = .freshInstall) {
        self.store = store
        self.flow = flow
        _location = State(initialValue: MacHostLocation.preferred(savedHosts: store.hostRows))
    }

    var body: some View {
        ZStack {
            Tokens.canvas.ignoresSafeArea()

            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    if localHost.isInstallingDocker {
                        dockerInstallStep
                    } else {
                        header
                        connectStep
                            .padding(.top, 18)
                        footer
                    }
                }
                .frame(maxWidth: 560, alignment: .leading)
                .padding(.horizontal, 30)
                .padding(.top, 40)
                .padding(.bottom, 30)
                .frame(maxWidth: .infinity)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .preferredColorScheme(.dark)
        .onAppear(perform: prefill)
        .task { await loadLocalHost() }
        .onChange(of: localHost.phase) { _, phase in
            // The install button ends in a state where the next move is the account fields. Move the
            // caret there so the setup stays one press, not press plus hunt.
            if case .running = phase, location == .thisMac {
                focus = username.isEmpty ? .username : .password
            }
        }
    }

    // MARK: Installing Docker

    /// While a runtime is being installed there is exactly one thing to read and nothing to press:
    /// the form and the location tiles are gone until Docker answers.
    private var dockerInstallStep: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Docker is being installed and set up")
                .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("Dunebot is preparing the runtime the host runs in. This takes a few minutes and runs in the background.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            DockerInstallProgress(installer: localHost)
        }
    }

    // MARK: Header

    private var header: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(OnboardingStep.connect.title)
                .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("Choose where your host runs and sign in. On this Mac the app installs the whole host and creates the first account — no terminal.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: The address and the account

    private var connectStep: some View {
        VStack(alignment: .leading, spacing: 14) {
            HostLocationChoice(location: $location)

            if location == .thisMac {
                LocalHostCard(installer: localHost)
            } else if !store.hostRows.isEmpty {
                savedHosts
            }

            VStack(spacing: 1) {
                if location == .anotherMachine {
                    field(title: "Host",
                          placeholder: "dune.example.ts.net, or 127.0.0.1:8788",
                          text: $host,
                          secure: false,
                          identity: .host)
                    Hairline(color: Tokens.borderGrouped)
                }
                field(title: "Username",
                      placeholder: location == .thisMac
                          ? (localHost.firstRun == true
                             ? "the first account's name"
                             : "an account on this host")
                          : "the name you created on /setup",
                      text: $username,
                      secure: false,
                      identity: .username)
                Hairline(color: Tokens.borderGrouped)
                field(title: "Password",
                      placeholder: location == .thisMac && localHost.firstRun == true
                          ? "at least 8 characters — the first account's password"
                          : "sent once, never stored",
                      text: $password,
                      secure: true,
                      identity: .password)
            }
            .groupedSurface()

            if location == .thisMac, localHost.firstRun == true {
                Text("This host has no account yet. The name and password above become its first account: the button below creates it and signs you in, with no setup page and no terminal.")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if location == .anotherMachine,
               let origin = typedOrigin,
               let setup = OnboardingGuide.setupURL(for: origin) {
                VStack(alignment: .leading, spacing: 4) {
                    // The same address, plus `/setup`. A new host creates its first account there;
                    // this screen cannot do that over the network.
                    Link(destination: setup) {
                        HStack(spacing: 5) {
                            Image(systemName: "arrow.up.right.square")
                                .font(.system(size: 9))
                            Text("Open \(setup.absoluteString)")
                                .font(TypeScale.font(TypeScale.caption))
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        .foregroundStyle(Tokens.accentText)
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()

                    Text("A host with no account yet asks for the first one on that page. Then sign in here.")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textTertiary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            if let message = fieldNote ?? store.signInNotice {
                errorRow(message)
            }

            HStack(spacing: 8) {
                Spacer(minLength: 0)
                DuneButton(connectTitle,
                           systemImage: "bolt.horizontal",
                           kind: .primary,
                           isDisabled: !canConnect || store.isSigningIn,
                           isBusy: store.isSigningIn,
                           action: submit)
            }
            .padding(.top, 2)

            Text(OnboardingGuide.reachabilityNote)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textTertiary)
                .fixedSize(horizontal: false, vertical: true)

            // Another machine still needs the host installed somewhere. That is not a step of this
            // screen, so it is a disclosure rather than a page: the Mac's own path is the press above.
            if location == .anotherMachine {
                DisclosureGroup("Setting up a host on that machine", isExpanded: $showsRemoteSetup) {
                    VStack(alignment: .leading, spacing: 10) {
                        Text(OnboardingGuide.installExplainer)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                        SetupCommandRow(command: OnboardingGuide.composeCommand,
                                        caption: "Requires Docker on that machine.",
                                        copied: $copied)
                        Text(OnboardingGuide.remoteSetupNote)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(OnboardingGuide.tailnetNote)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(.top, 6)
                }
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)
            }
        }
    }

    private var footer: some View {
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            // Cancel belongs to the sheet (Settings → Add a host). On a fresh install, or on the
            // signed-out host's own screen, this view *is* the window and there is nothing behind it.
            if flow.connectsOnly && !store.showsPreShell {
                TextButton("Cancel", tone: Tokens.textMuted) { dismiss() }
            }
        }
        .padding(.top, 10)
    }

    // MARK: Saved hosts

    /// The addresses this Mac already knows, so a second host is a click rather than a retyped
    /// tailnet name. A row with no credential says so and opens the form filled in — tapping it
    /// never pretends to connect.
    private var savedHosts: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Saved hosts")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            VStack(spacing: 0) {
                ForEach(store.hostRows) { row in
                    Button {
                        host = row.address
                        username = row.username ?? ""
                        fieldNote = nil
                        focus = .password
                    } label: {
                        HStack(spacing: 8) {
                            VStack(alignment: .leading, spacing: 1) {
                                Text(row.display)
                                    .font(TypeScale.font(TypeScale.sm))
                                    .foregroundStyle(Tokens.textPrimary)
                                Text("\(row.address) · \(row.statusLine)")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(row.signedIn ? Tokens.textMuted : Tokens.textTertiary)
                                    .lineLimit(1)
                            }
                            Spacer(minLength: 6)
                            HostBadge(reach: row.reach)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 8)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .accessibilityLabel("Use \(row.display), \(row.address), \(row.statusLine)")
                }
            }
            .groupedSurface()
        }
    }

    // MARK: Fields

    private func field(title: String,
                       placeholder: String,
                       text: Binding<String>,
                       secure: Bool,
                       identity: Field) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            Group {
                if secure {
                    SecureField("", text: text,
                                prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                } else {
                    TextField("", text: text,
                              prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                }
            }
            .textFieldStyle(.plain)
            .font(.system(size: 12, design: secure || identity == .username ? .default : .monospaced))
            .foregroundStyle(Tokens.textPrimary)
            .tint(Tokens.accent)
            .focused($focus, equals: identity)
            .onSubmit {
                switch identity {
                case .host: focus = .username
                case .username: focus = .password
                case .password: submit()
                }
            }
            .accessibilityLabel(title)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func errorRow(_ message: String) -> some View {
        HStack(alignment: .top, spacing: 6) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 10))
                .foregroundStyle(Tokens.danger)
            Text(message)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.danger)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.dangerSoft, in: RoundedRectangle(cornerRadius: Tokens.radiusControl,
                                                            style: .continuous))
    }

    // MARK: Acting

    /// The address as the field's rule reads it: the local host while **This Mac** is chosen, the
    /// typed address otherwise. Nil while the typed one is not an address.
    private var typedOrigin: URL? {
        if location == .thisMac { return LocalHostInstaller.origin }
        guard case .success(let origin) = HostAddress.origin(from: host) else { return nil }
        return origin
    }

    /// Where a first keystroke belongs: the local choice has no address field, so it starts at the
    /// account name.
    private var firstField: Field {
        if location == .thisMac { return username.isEmpty ? .username : .password }
        return host.isEmpty ? .host : (username.isEmpty ? .username : .password)
    }

    private var canConnect: Bool {
        let hostReady = location == .thisMac ? localHost.isRunning : !host
            .trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return hostReady
            && !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !password.isEmpty
    }

    /// What the press will do. On a local host with no account the same route creates it — the
    /// button says so instead of leaving the owner to discover it, or to open `/setup` in a browser.
    private var connectTitle: String {
        location == .thisMac && localHost.firstRun == true
            ? "Create account & connect"
            : "Connect"
    }

    /// What the first visit finds: a host already answering on this Mac — from an earlier install,
    /// or launched at login — is the answer the screen should start on.
    private func loadLocalHost() async {
        await localHost.refresh()
        if localHost.isRunning, store.hostRows.isEmpty {
            location = .thisMac
        }
    }

    /// Prefill from the row that opened this sheet. Never a password: only the address and the
    /// account name are remembered anywhere.
    private func prefill() {
        if host.isEmpty, let prefill = store.connectPrefill {
            host = prefill.address
            username = prefill.username ?? ""
        }
        focus = firstField
    }

    /// Check the address here, then hand it to `WorkspaceStore.signIn` — the one route both doors
    /// take, so the password travels exactly one way and the host's own refusal is what comes back.
    private func submit() {
        guard canConnect, !store.isSigningIn else { return }
        fieldNote = nil
        if location == .anotherMachine,
           case .failure(let refusal) = HostAddress.origin(from: host) {
            fieldNote = refusal.sentence
            focus = .host
            return
        }
        let typedHost = location == .thisMac ? LocalHostInstaller.address : host
        let typedUser = username
        let typedPassword = password
        Task {
            let ok = await store.signIn(host: typedHost, username: typedUser, password: typedPassword)
            // Cleared either way: a password kept for a retry is the one thing this view must not
            // leave behind, and the store's notice explains a refusal.
            password = ""
            if ok {
                store.connectPrefill = nil
                dismiss()
            } else {
                fieldNote = store.signInNotice
                focus = .password
            }
        }
    }
}

// MARK: - A command with a Copy button

/// One line of shell, monospaced on its own inset row, with **Copy** beside it.
///
/// Copy is the point: a command a person has to retype from a screenshot is a command they will get
/// wrong, and the long clone-and-compose line is exactly the one nobody should be typing by hand.
struct SetupCommandRow: View {
    let command: String
    let caption: String?
    @Binding var copied: String?

    @State private var didCopy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 8) {
                Text(command)
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(Tokens.textPrimary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)

                Button(action: copy) {
                    HStack(spacing: 4) {
                        Image(systemName: didCopy ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 9))
                        Text(didCopy ? "Copied" : "Copy")
                            .font(TypeScale.font(TypeScale.caption))
                    }
                    .foregroundStyle(didCopy ? Tokens.accentText : Tokens.textMuted)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(Tokens.sheetInset,
                                in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel(didCopy ? "Copied" : "Copy command")
            }

            if let caption {
                Text(caption)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Tokens.sheetInset,
                    in: RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous))
    }

    private func copy() {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(command, forType: .string)
        copied = command
        withAnimation(Motion.press) { didCopy = true }
        Task {
            try? await Task.sleep(nanoseconds: 1_600_000_000)
            withAnimation(Motion.press) { didCopy = false }
        }
    }
}

/// The Tailscale / LAN / this-machine pill beside a saved host.
struct HostBadge: View {
    let reach: HostReach

    var body: some View {
        Text(reach.label)
            .font(TypeScale.font(TypeScale.caption))
            .foregroundStyle(reach == .tailnet ? Tokens.accentText : Tokens.textMuted)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(Tokens.sheetInset,
                        in: Capsule(style: .continuous))
            .accessibilityLabel("\(reach.label) address")
    }
}
