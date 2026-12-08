import DuneKit
import DuneUI
import SwiftUI

/// Sign in to a Dunebot host with a username and password — the only way in.
///
/// The host has had accounts since `duned/src/accounts.rs`: `POST /v1/account/login` answers a
/// session that is a bearer for the same routes a legacy paired device's access token opens. A
/// person who knows their password can be on their own host from anywhere, with no code minted on
/// the machine in front of them.
///
/// What this view owns is text and focus. The sign-in itself is `WorkspaceStore.signIn`, which
/// stores the session in the Keychain (or the `0600` file an unsigned build falls back to).
///
/// **The password never outlives the press.** It is a `@State` string in this view and an argument
/// to `signIn`; it is not written to `UserDefaults`, not included in the log line that records a
/// successful sign-in, and not part of the refusal sentence (which is the host's own `detail`).
struct AccountSignInSheet: View {
    @ObservedObject var store: WorkspaceStore
    @Environment(\.dismiss) private var dismiss

    @State private var host = ""
    @State private var username = ""
    @State private var password = ""
    @State private var errorText: String?
    /// This Mac's host: the "This Mac" half of the first question, installed on a press.
    @StateObject private var localHost = LocalHostInstaller()
    /// Where the host is. The choice is on screen, not inferred from an empty field.
    @State private var location: MacHostLocation = .anotherMachine
    @FocusState private var focus: Field?

    private enum Field: Hashable {
        case host
        case username
        case password
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            Hairline()
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if localHost.isInstallingDocker {
                        DockerInstallProgress(installer: localHost)
                    } else {
                        HostLocationChoice(location: $location)
                        if location == .thisMac {
                            LocalHostCard(installer: localHost)
                        } else {
                            rememberedHosts
                        }
                        fields
                        firstRunNote
                        if let message = errorText ?? store.signInNotice {
                            errorRow(message)
                        }
                    }
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 14)
            }
            Hairline()
            footer
        }
        .frame(width: 460)
        .background(Tokens.sheet)
        .onAppear {
            location = MacHostLocation.preferred(savedHosts: store.hostRows)
            if host.isEmpty {
                host = store.pairing?.displayHost
                    ?? store.knownHosts.hosts.first?.display
                    ?? ""
            }
            if username.isEmpty, let account = store.pairing?.account {
                username = account.username ?? ""
            }
            errorText = nil
            focus = firstField
        }
        .task { await loadLocalHost() }
        .preferredColorScheme(.dark)
    }

    // MARK: Header

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Sign in")
                .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text(location == .thisMac && localHost.firstRun == true
                 ? "No account exists on this host yet — the username and password below create it."
                 : "Use the username and password of an account on the host.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 18)
        .padding(.top, 18)
        .padding(.bottom, 14)
    }

    // MARK: Fields

    /// The hosts this Mac has signed in to before, one tap each. Names only: `KnownHosts` has no
    /// field a token could live in, and the credential is the record the store writes after a
    /// successful sign-in.
    @ViewBuilder
    private var rememberedHosts: some View {
        if !store.knownHosts.hosts.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                Text("Remembered hosts")
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textGroupedSecondary)
                HStack(spacing: 6) {
                    ForEach(store.knownHosts.hosts.prefix(4)) { known in
                        Button {
                            host = known.display
                            focus = .username
                        } label: {
                            Text(known.display)
                                .font(TypeScale.font(TypeScale.caption))
                                .lineLimit(1)
                                .padding(.horizontal, 8)
                                .padding(.vertical, 4)
                                .background(Tokens.sheetInset,
                                            in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                .foregroundStyle(Tokens.textPrimary)
                        }
                        .buttonStyle(.plain)
                        .duneFocusQuiet()
                        .accessibilityLabel("Use \(known.display)")
                    }
                    Spacer(minLength: 0)
                }
            }
        }
    }

    private var fields: some View {
        VStack(spacing: 1) {
            if location == .anotherMachine {
                insetField(title: "Host",
                           placeholder: "dune.example.ts.net",
                           text: $host,
                           field: .host,
                           secure: false)
                Hairline(color: Tokens.borderGrouped)
            }
            insetField(title: "Username",
                       placeholder: location == .thisMac
                           ? (localHost.firstRun == true
                              ? "the first account's name"
                              : "an account on this host")
                           : "the name `duned user add` created",
                       text: $username,
                       field: .username,
                       secure: false)
            Hairline(color: Tokens.borderGrouped)
            insetField(title: "Password",
                       placeholder: location == .thisMac && localHost.firstRun == true
                           ? "at least 8 characters — the first account's password"
                           : "never stored on this Mac",
                       text: $password,
                       field: .password,
                       secure: true)
        }
        .groupedSurface()
    }

    @ViewBuilder
    private var firstRunNote: some View {
        if location == .thisMac, localHost.firstRun == true {
            Text("This host has no account yet. The name and password above become its first account; Sign in creates it, with no setup page and no terminal.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func insetField(title: String,
                            placeholder: String,
                            text: Binding<String>,
                            field: Field,
                            secure: Bool) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textGroupedSecondary)

            Group {
                if secure {
                    SecureField("",
                                text: text,
                                prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                } else {
                    TextField("",
                              text: text,
                              prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                }
            }
            .textFieldStyle(.plain)
            .font(.system(size: 12, design: secure ? .default : .monospaced))
            .foregroundStyle(Tokens.textPrimary)
            .tint(Tokens.accent)
            .focused($focus, equals: field)
            .onSubmit {
                switch field {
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
    }

    // MARK: Footer

    private var footer: some View {
        HStack(spacing: 8) {
            Text("⌘↩ signs in")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textTertiary)

            Spacer(minLength: 0)

            DuneButton("Cancel", kind: .ghost) {
                dismiss()
            }

            DuneButton(accountTitle,
                       systemImage: "person.crop.circle",
                       kind: .primary,
                       isDisabled: !canSubmit,
                       isBusy: store.isSigningIn,
                       action: submit)
            .opacity(localHost.isInstallingDocker ? 0 : 1)
            .disabled(localHost.isInstallingDocker)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 14)
    }

    // MARK: Signing in

    /// Where a first keystroke belongs: the local choice has no address field, so it starts at the
    /// account name.
    private var firstField: Field {
        if location == .thisMac { return username.isEmpty ? .username : .password }
        return username.isEmpty ? .host : .username
    }

    /// A host already answering on this Mac — from an earlier install, or launched at login — is
    /// the answer the screen should start on when nothing else is remembered.
    private func loadLocalHost() async {
        await localHost.refresh()
        if localHost.isRunning, store.hostRows.isEmpty {
            location = .thisMac
            focus = firstField
        }
    }

    /// A local sign-in needs a host that answers; a remote one needs its address typed.
    private var canSubmit: Bool {
        if location == .thisMac, !localHost.isRunning { return false }
        return !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !password.isEmpty
    }

    /// On a local host with no account the same login route creates the first one; say so rather
    /// than letting a first-time owner think they must find `/setup` themselves.
    private var accountTitle: String {
        location == .thisMac && localHost.firstRun == true
            ? "Create account & sign in"
            : "Sign in"
    }

    private func submit() {
        guard !store.isSigningIn else { return }
        errorText = nil
        store.dismissSignInNotice()
        if location == .thisMac, !localHost.isRunning {
            errorText = "Install the host on this Mac first — the button above does it."
            return
        }
        let typedHost = location == .thisMac ? LocalHostInstaller.address : host
        let typedUser = username
        let typedPassword = password
        Task {
            let ok = await store.signIn(host: typedHost, username: typedUser, password: typedPassword)
            // Clear the field either way: a kept password in memory for a retry is the one thing
            // this view must not leave behind, and the store's notice explains a refusal.
            password = ""
            if ok {
                dismiss()
            } else {
                errorText = store.signInNotice
                focus = .password
            }
        }
    }
}

#if DEBUG
private struct AccountSignInSheetPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        AccountSignInSheet(store: store)
            .padding(30)
            .background(Tokens.canvas)
            .preferredColorScheme(.dark)
    }
}

#Preview("Sign in") {
    AccountSignInSheetPreview()
}
#endif
