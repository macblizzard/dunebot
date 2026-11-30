import DuneKit
import DuneUI
import SwiftUI
import UIKit

/// Sign in with a username and password, instead of redeeming a pairing code.
///
/// The host has had accounts since `duned/src/accounts.rs`: `POST /v1/account/login` answers a
/// session that is a bearer for the same `/v1` routes a paired device's access token opens, so a
/// phone can sign in from anywhere the host is reachable — no code minted on the machine in front
/// of it. `PairingSheet` stays the front door for a LAN host and a first contact; this is the second
/// door, and `AppEnvironment.signIn` writes the same `PairedHost` record either way.
///
/// The password is a `@State` string in this view and an argument to `signIn`. It is cleared as soon
/// as the call returns, never written to `UserDefaults`, never part of a log line, and never part of
/// the error shown — which is the host's own `detail` (`"incorrect username or password"`, or a
/// throttle with `retry_after`), shown verbatim.
struct AccountSignInSheet: View {
    @EnvironmentObject private var app: AppEnvironment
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
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    rememberedHosts
                    fields
                    if let message = errorText ?? app.signInNotice {
                        errorRow(message)
                    }
                    actions
                    footnote
                }
                .padding(16)
            }
            .background(Tokens.canvas)
            .navigationTitle("Sign in")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                        .foregroundStyle(Tokens.textMuted)
                        .duneFocusQuiet()
                }
            }
        }
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .onAppear {
            if host.isEmpty {
                host = app.store.host?.host ?? ""
            }
            if username.isEmpty, let account = app.store.host?.account {
                username = account.username ?? ""
            }
            app.dismissSignInNotice()
            focus = username.isEmpty ? .host : .username
        }
    }

    // MARK: Remembered hosts

    @ViewBuilder
    private var rememberedHosts: some View {
        let known = app.knownHosts.hosts
        if !known.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                SectionCaption("REMEMBERED HOSTS", color: Tokens.textGroupedSecondary)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(known) { host in
                            Button {
                                self.host = host.display
                                focus = .username
                            } label: {
                                Text(host.display)
                                    .font(TypeScale.font(TypeScale.label))
                                    .lineLimit(1)
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 7)
                                    .background(
                                        RoundedRectangle(cornerRadius: Tokens.radiusControl,
                                                         style: .continuous)
                                            .fill(Tokens.control)
                                    )
                                    .foregroundStyle(Tokens.textPrimary)
                            }
                            .buttonStyle(.plain)
                            .duneFocusQuiet()
                            .accessibilityLabel("Use \(host.display)")
                        }
                    }
                }
            }
        }
    }

    // MARK: Fields

    private var fields: some View {
        VStack(alignment: .leading, spacing: 10) {
            SectionCaption("HOST", color: Tokens.textGroupedSecondary)
            field(text: $host,
                  placeholder: "dune.example.ts.net",
                  field: .host,
                  keyboard: .URL,
                  contentType: .URL)

            SectionCaption("USERNAME", color: Tokens.textGroupedSecondary)
            field(text: $username,
                  placeholder: "the name `duned user add` created",
                  field: .username,
                  keyboard: .default,
                  contentType: .username)

            SectionCaption("PASSWORD", color: Tokens.textGroupedSecondary)
            SecureField("", text: $password, prompt: Text("never stored on this phone")
                .foregroundColor(Tokens.textPlaceholder))
                .textContentType(.password)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .focused($focus, equals: .password)
                .onSubmit(submit)
                .accessibilityLabel("Password")
                .foregroundStyle(Tokens.textPrimary)
                .tint(Tokens.accent)
                .padding(.horizontal, 12)
                .frame(height: 46)
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                        .fill(Tokens.control)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                        .strokeBorder(Tokens.borderStrong, lineWidth: 1)
                )
        }
    }

    private func field(text: Binding<String>,
                       placeholder: String,
                       field: Field,
                       keyboard: UIKeyboardType,
                       contentType: UITextContentType?) -> some View {
        TextField("", text: text, prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
            .font(field == .host ? TypeScale.font(TypeScale.lg) : TypeScale.font(TypeScale.md))
            .keyboardType(keyboard)
            .textContentType(contentType)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .focused($focus, equals: field)
            .onSubmit {
                switch field {
                case .host: focus = .username
                case .username: focus = .password
                case .password: submit()
                }
            }
            .foregroundStyle(Tokens.textPrimary)
            .tint(Tokens.accent)
            .padding(.horizontal, 12)
            .frame(height: 46)
            .background(
                RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .fill(Tokens.control)
            )
            .overlay(
                RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .strokeBorder(Tokens.borderStrong, lineWidth: 1)
            )
            .accessibilityLabel(placeholder)
    }

    private func errorRow(_ message: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 11))
                .foregroundStyle(Tokens.danger)
            Text(message)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .fill(Tokens.dangerSoft)
        )
    }

    private var actions: some View {
        VStack(spacing: 10) {
            DuneButton("Sign in",
                       systemImage: "person.crop.circle",
                       kind: .primary,
                       isDisabled: !canSignIn || app.isSigningIn,
                       isBusy: app.isSigningIn) {
                submit()
            }
            // The other door, from this one: a host with a code on screen is paired, not signed in
            // to, and this does not replace that. Pop when this was pushed from `PairingSheet`, or
            // close the sheet when it was opened from a phone with no host — the unpaired screen
            // carries the pair button either way.
            Button("Pair with a code instead") {
                dismiss()
            }
            .font(TypeScale.font(TypeScale.label))
            .foregroundStyle(Tokens.textMuted)
            .buttonStyle(.plain)
            .duneFocusQuiet()
        }
    }

    private var footnote: some View {
        Text("Your password is sent to the host once and never stored on this phone. The host answers with a session, kept in the Keychain, which appears in its device list and can be revoked there.")
            .font(TypeScale.font(TypeScale.label))
            .foregroundStyle(Tokens.textDim)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var canSignIn: Bool {
        !host.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !password.isEmpty
    }

    private func submit() {
        guard canSignIn else { return }
        errorText = nil
        let typedHost = host
        let typedUser = username
        let typedPassword = password
        Task {
            let ok = await app.signIn(host: typedHost, username: typedUser, password: typedPassword)
            // Clear it either way: a password kept around for a retry is the one thing this sheet
            // must not leave behind, and `app.signInNotice` explains a refusal.
            password = ""
            if ok {
                dismiss()
            } else {
                errorText = app.signInNotice
                focus = .password
            }
        }
    }
}

#if DEBUG
#Preview("Sign in") {
    let environment = AppEnvironment.preview(paired: false)
    Tokens.canvas
        .sheet(isPresented: .constant(true)) {
            AccountSignInSheet()
                .environmentObject(environment)
                .duneSheetChrome()
        }
        .preferredColorScheme(.dark)
}
#endif
