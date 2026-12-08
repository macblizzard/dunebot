import DuneKit
import DuneUI
import SwiftUI
import UIKit

/// The two pages a fresh install opens on: **set up your host**, then **connect**.
///
/// A phone has nowhere to put a shell behind an onboarding sheet — the list would be an empty
/// screen with a modal over it — so the two steps *are* the app until a host is saved. They are two
/// pages, moved between with a paged slide: **Continue to connect** pushes forward, **Back** in the bar pulls
/// the first page back, and the direction of the motion says which way the owner is going.
///
/// Page one is instructions with copy-able commands and a link to the host's own `/setup` page —
/// that page is where the first username and password are created, and the app says so rather than
/// pretending it can create them. Page two is one address, one username, one password and
/// **Connect**, which posts them to the host's account login route and, on success, drops straight
/// into the list.
///
/// The same view with `OnboardingFlow.anotherHost` is what Settings → Connection → **Add a host**
/// presents: page two only, because that host is installed already.
struct OnboardingScreen: View {
    @EnvironmentObject private var app: AppEnvironment
    @Environment(\.dismiss) private var dismiss

    let flow: OnboardingFlow

    @State private var current: OnboardingStep
    @State private var host = ""
    @State private var username = ""
    @State private var password = ""
    /// A refusal that is not the store's: the address rule's own sentence, before anything is sent.
    @State private var fieldNote: String?
    @State private var copied: String?
    @FocusState private var focus: Field?

    private enum Field: Hashable {
        case host
        case username
        case password
    }

    init(flow: OnboardingFlow = .freshInstall) {
        self.flow = flow
        _current = State(initialValue: flow.step)
    }

    var body: some View {
        NavigationStack {
            ZStack {
                Tokens.canvas.ignoresSafeArea()

                ScrollView {
                    ZStack(alignment: .top) {
                        switch current {
                        case .setUpHost:
                            setUpPage
                                // Forward: the first page leaves to the leading edge, the second
                                // arrives from the trailing one.
                                .transition(.asymmetric(insertion: .move(edge: .leading),
                                                        removal: .move(edge: .leading)))
                        case .connect:
                            connectPage
                                .transition(.asymmetric(insertion: .move(edge: .trailing),
                                                        removal: .move(edge: .trailing)))
                        }
                    }
                    .padding(.horizontal, 18)
                    .padding(.top, 14)
                    .padding(.bottom, 30)
                }
                .scrollDismissesKeyboard(.interactively)
            }
            .navigationTitle(current.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if flow.canGoBack {
                    ToolbarItem(placement: .topBarLeading) {
                        Button {
                            withAnimation(OnboardingMotion.page) { current = .setUpHost }
                            fieldNote = nil
                        } label: {
                            HStack(spacing: 2) {
                                Image(systemName: "chevron.left")
                                    .font(.system(size: 13, weight: .semibold))
                                Text("Back")
                                    .font(TypeScale.font(TypeScale.md))
                            }
                            .foregroundStyle(Tokens.accentText)
                        }
                        .duneFocusQuiet()
                        .accessibilityLabel("Back to setting up your host")
                    }
                }
                if flow.connectsOnly && !app.needsOnboarding && !app.needsSignedOutConnectStep {
                    // Cancel belongs to the sheet. On a full-screen connect page there is nothing
                    // behind it to cancel back to.
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Cancel") { dismiss() }
                            .foregroundStyle(Tokens.textMuted)
                            .duneFocusQuiet()
                    }
                }
            }
        }
        .tint(Tokens.accent)
        .onAppear(perform: prefill)
    }

    // MARK: - Page one: the host

    private var setUpPage: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(OnboardingStep.setUpHost.subtitle)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            Text(OnboardingGuide.installExplainer)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            MobileSetupCommandRow(command: OnboardingGuide.composeCommand,
                                  caption: "Requires Docker.",
                                  copied: $copied)

            Text(OnboardingGuide.firstOpenNote)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            MobileSetupCommandRow(command: OnboardingGuide.setupURL,
                                  caption: "On the host itself — from another machine, your address plus `/setup`.",
                                  copied: $copied)

            // The tailnet option, one line: optional, and the LAN path above works without it.
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "network")
                    .font(.system(size: 11))
                    .foregroundStyle(Tokens.textTertiary)
                    .padding(.top, 2)
                Text(OnboardingGuide.tailnetNote)
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Text("Already have a host? Continue here to connect it.")
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            DuneButton("Continue to connect", systemImage: "arrow.right", kind: .primary) {
                withAnimation(OnboardingMotion.page) { current = .connect }
                fieldNote = nil
                focus = .host
            }
            .padding(.top, 2)
        }
    }

    // MARK: - Page two: the address and the account

    private var connectPage: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(OnboardingStep.connect.subtitle)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            if !app.savedRows.isEmpty {
                rememberedHosts
            }

            VStack(alignment: .leading, spacing: 10) {
                SectionCaption("HOST", color: Tokens.textGroupedSecondary)
                textField(text: $host,
                          placeholder: "dune.example.ts.net, or 127.0.0.1:8788",
                          identity: .host,
                          keyboard: .URL,
                          contentType: .URL,
                          secure: false)

                SectionCaption("USERNAME", color: Tokens.textGroupedSecondary)
                textField(text: $username,
                          placeholder: "the name you created on /setup",
                          identity: .username,
                          keyboard: .default,
                          contentType: .username,
                          secure: false)

                SectionCaption("PASSWORD", color: Tokens.textGroupedSecondary)
                textField(text: $password,
                          placeholder: "sent once, never stored",
                          identity: .password,
                          keyboard: .default,
                          contentType: .password,
                          secure: true)
            }

            if let origin = typedOrigin, let setup = OnboardingGuide.setupURL(for: origin) {
                Link(destination: setup) {
                    HStack(spacing: 5) {
                        Image(systemName: "arrow.up.right.square")
                            .font(.system(size: 11))
                        Text("Open \(setup.absoluteString)")
                            .font(TypeScale.font(TypeScale.label))
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                    .foregroundStyle(Tokens.accentText)
                }
                .duneFocusQuiet()
            }

            if let message = fieldNote ?? app.signInNotice {
                errorRow(message)
            }

            DuneButton("Connect",
                       systemImage: "bolt.horizontal",
                       kind: .primary,
                       isDisabled: !canConnect || app.isSigningIn,
                       isBusy: app.isSigningIn,
                       action: submit)

            Text(OnboardingGuide.reachabilityNote)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textTertiary)
                .fixedSize(horizontal: false, vertical: true)

            if flow.connectsOnly {
                // Settings is the only place these instructions are reachable later, so the sheet
                // it opens carries the same note as page one.
                Text(OnboardingGuide.firstOpenNote)
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textTertiary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// Addresses this phone already knows, one tap each. A signed-out row says so and fills the
    /// form — it never looks like it will connect.
    private var rememberedHosts: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("SAVED HOSTS", color: Tokens.textGroupedSecondary)
            VStack(spacing: 0) {
                ForEach(app.savedRows) { row in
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
                            Text(row.reach.label)
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textMuted)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                    .accessibilityLabel("Use \(row.display), \(row.address), \(row.statusLine)")
                }
            }
            .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                .fill(Tokens.control))
        }
    }

    private func textField(text: Binding<String>,
                           placeholder: String,
                           identity: Field,
                           keyboard: UIKeyboardType,
                           contentType: UITextContentType?,
                           secure: Bool) -> some View {
        Group {
            if secure {
                SecureField("", text: text,
                            prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                    .textContentType(.password)
                    .focused($focus, equals: identity)
            } else {
                TextField("", text: text,
                          prompt: Text(placeholder).foregroundColor(Tokens.textPlaceholder))
                    .keyboardType(keyboard)
                    .textContentType(contentType)
                    .focused($focus, equals: identity)
            }
        }
        .font(TypeScale.font(identity == .host ? TypeScale.lg : TypeScale.md))
        .textInputAutocapitalization(.never)
        .autocorrectionDisabled()
        .onSubmit {
            switch identity {
            case .host: focus = .username
            case .username: focus = .password
            case .password: submit()
            }
        }
        .foregroundStyle(Tokens.textPrimary)
        .tint(Tokens.accent)
        .padding(.horizontal, 12)
        .frame(height: 46)
        .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
            .fill(Tokens.control))
        .overlay(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
            .strokeBorder(Tokens.borderStrong, lineWidth: 1))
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
        .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
            .fill(Tokens.dangerSoft))
    }

    // MARK: - Acting

    private var typedOrigin: URL? {
        guard case .success(let origin) = HostAddress.origin(from: host) else { return nil }
        return origin
    }

    private var canConnect: Bool {
        !host.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !username.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && !password.isEmpty
    }

    private func prefill() {
        if host.isEmpty, let prefill = app.connectPrefill {
            host = prefill.address
            username = prefill.username ?? ""
        }
        focus = host.isEmpty ? .host : (username.isEmpty ? .username : .password)
        app.dismissSignInNotice()
    }

    private func submit() {
        guard canConnect, !app.isSigningIn else { return }
        fieldNote = nil
        if case .failure(let refusal) = HostAddress.origin(from: host) {
            fieldNote = refusal.sentence
            focus = .host
            return
        }
        let typedHost = host
        let typedUser = username
        let typedPassword = password
        Task {
            let ok = await app.signIn(host: typedHost, username: typedUser, password: typedPassword)
            // Never kept: a password held for a retry is the one thing this page must not leave
            // behind, and `signInNotice` explains a refusal.
            password = ""
            if ok {
                app.connectPrefill = nil
                dismiss()
            } else {
                fieldNote = app.signInNotice
                focus = .password
            }
        }
    }
}

/// The paged slide between the two pages: 260 ms, the same ease the rest of the app moves on.
enum OnboardingMotion {
    static let page = Animation.easeInOut(duration: 0.26)
}

/// One command with a **Copy** button — the phone's version of the Mac's row.
///
/// A command the owner would otherwise retype from a screenshot on a small screen is exactly the
/// one that needs copying, and both the clone-and-compose line and the setup URL are long.
struct MobileSetupCommandRow: View {
    let command: String
    let caption: String?
    @Binding var copied: String?

    @State private var didCopy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(alignment: .top, spacing: 8) {
                Text(command)
                    .font(.system(size: 12, design: .monospaced))
                    .foregroundStyle(Tokens.textPrimary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)

                Button(action: copy) {
                    HStack(spacing: 4) {
                        Image(systemName: didCopy ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 10))
                        Text(didCopy ? "Copied" : "Copy")
                            .font(TypeScale.font(TypeScale.label, weight: .semibold))
                    }
                    .foregroundStyle(didCopy ? Tokens.accentText : Tokens.textMuted)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 6)
                    .background(RoundedRectangle(cornerRadius: 7, style: .continuous)
                        .fill(Tokens.sheetInset))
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
        .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
            .fill(Tokens.sheetInset))
    }

    private func copy() {
        UIPasteboard.general.string = command
        copied = command
        withAnimation(Motion.press) { didCopy = true }
        Haptics.selection()
        Task {
            try? await Task.sleep(nanoseconds: 1_600_000_000)
            withAnimation(Motion.press) { didCopy = false }
        }
    }
}
