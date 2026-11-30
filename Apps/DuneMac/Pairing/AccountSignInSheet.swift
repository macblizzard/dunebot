import DuneKit
import DuneUI
import SwiftUI

/// Sign in to a Dunebot host with a username and password, instead of redeeming a code.
///
/// The host has had accounts since `duned/src/accounts.rs`: `POST /v1/account/login` answers a
/// session that is a bearer for the same routes a paired device's access token opens, so a person
/// who knows their password can be on their own host from anywhere without a code minted on the
/// machine in front of them. The pairing sheet stays the front door for a LAN host and a first
/// contact (`PairHostSheet`); this is the second door, and both write the same record.
///
/// What this view owns is text and focus. The sign-in itself is `WorkspaceStore.signIn`, which
/// stores the session exactly as `PairHostSheet` stores a pairing (Keychain, or the `0600` file an
/// unsigned build falls back to).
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
                    rememberedHosts
                    fields
                    Text(footnote)
                    if let message = errorText ?? store.signInNotice {
                        errorRow(message)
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
            if host.isEmpty {
                host = store.pairing?.displayHost
                    ?? store.knownHosts.hosts.first?.display
                    ?? ""
            }
            if username.isEmpty, let account = store.pairing?.account {
                username = account.username ?? ""
            }
            errorText = nil
            focus = username.isEmpty ? .host : .username
        }
        .preferredColorScheme(.dark)
    }

    // MARK: Header

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Sign in")
                .font(TypeScale.font(Tokens.textXL, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)

            Text("Use the username and password of an account on the host. No pairing code is needed — this works from anywhere the host is reachable.")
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
            insetField(title: "Host",
                       placeholder: "dune.example.ts.net",
                       text: $host,
                       field: .host,
                       secure: false)
            Hairline(color: Tokens.borderGrouped)
            insetField(title: "Username",
                       placeholder: "the name `duned user add` created",
                       text: $username,
                       field: .username,
                       secure: false)
            Hairline(color: Tokens.borderGrouped)
            insetField(title: "Password",
                       placeholder: "never stored on this Mac",
                       text: $password,
                       field: .password,
                       secure: true)
        }
        .groupedSurface()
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

    private var footnote: String {
        "The host answers with its own refusal — a wrong password and a throttled window each get their own sentence, shown as written."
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
                .foregroundStyle(Tokens.textDim)

            Spacer(minLength: 0)

            // The other door, one press away: a host with a code on screen is still paired, not
            // signed in to, and this does not replace that.
            TextButton("Pair with a code instead") {
                dismiss()
                store.isPairSheetPresented = true
            }

            DuneButton("Cancel", kind: .ghost) {
                dismiss()
            }

            DuneButton("Sign in",
                       systemImage: "person.crop.circle",
                       kind: .primary,
                       isBusy: store.isSigningIn,
                       action: submit)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 14)
    }

    // MARK: Signing in

    private func submit() {
        guard !store.isSigningIn else { return }
        errorText = nil
        store.dismissSignInNotice()
        let typedHost = host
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
