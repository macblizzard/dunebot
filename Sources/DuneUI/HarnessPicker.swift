#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif
import DuneKit
import SwiftUI

/// One harness as a picker needs it: the id every route takes, the name a row prints, whether the
/// CLI is on the host, and whether it already holds a login.
///
/// Three facts and no more. A picker must be able to say *why* a row cannot be chosen — an
/// uninstalled harness is disabled with the reason, and an installed one that has never been signed
/// in is still choosable and says so — and it must never be able to say anything about a credential,
/// which is why there is no field here for one.
public struct HarnessOption: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let installed: Bool
    public let signedIn: Bool
    /// The account the login belongs to, when the host named one. Never a key.
    public let account: String?
    /// The harness's own version, when it printed one — a second line on the Agent runtimes row, not here.
    public let version: String?

    public init(id: String, label: String? = nil, installed: Bool, signedIn: Bool,
                account: String? = nil, version: String? = nil) {
        self.id = id
        self.label = (label?.isEmpty == false ? label : nil) ?? id
        self.installed = installed
        self.signedIn = signedIn
        self.account = (account?.isEmpty == false ? account : nil)
        self.version = (version?.isEmpty == false ? version : nil)
    }

    /// The host's drivers, as picker options, in the host's own order.
    public static func options(from drivers: [ProviderDriver]) -> [HarnessOption] {
        drivers.map { driver in
            HarnessOption(id: driver.driver,
                          label: driver.displayName,
                          installed: driver.installed,
                          signedIn: driver.hasLogin,
                          account: driver.login.account,
                          version: driver.version)
        }
    }

    /// At most one sentence: why this row cannot be picked, or how far its login has got.
    ///
    /// An uninstalled harness is the only one a picker may refuse, and the sentence names the fix
    /// ("on the host"). A signed-out harness is **selectable** — a bot pinned to it is a bot that
    /// will tell you to sign in, which is what the owner asked for — so its sentence says where.
    public var note: String {
        if !installed { return "not installed on this host" }
        if !signedIn { return "not signed in — Sign in in Providers" }
        if let account { return "signed in as \(account)" }
        return "signed in"
    }

    /// Whether a picker may select this row. Only an uninstalled harness is refused.
    public var isSelectable: Bool { installed }
}

/// The Harness picker: three rows, one chosen, the reason under any row that cannot be chosen.
///
/// Written once for both apps and both doors (the Add bot sheet and a bot's settings), because the
/// rule is one rule: **an installed harness is selectable whether or not it is signed in** — the row
/// says "not signed in — Sign in in Providers" rather than greying out and leaving the owner to
/// guess why — and an **uninstalled** one is disabled with its reason on the row. A picker that
/// disabled an unsigned harness would make the one thing the owner was asked to do impossible to do
/// from here.
///
/// `nil` for `selection` is "the host decides": a fresh host picks its first installed driver when a
/// bot names none, and the sheet says so instead of inventing a choice.
public struct HarnessPicker: View {
    private let options: [HarnessOption]
    @Binding private var selection: String?
    private let isEnabled: Bool
    private let emptySentence: String

    public init(options: [HarnessOption],
                selection: Binding<String?>,
                isEnabled: Bool = true,
                emptySentence: String = "Reading the host's harnesses…") {
        self.options = options
        self._selection = selection
        self.isEnabled = isEnabled
        self.emptySentence = emptySentence
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if options.isEmpty {
                Text(emptySentence)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.vertical, 6)
            } else {
                ForEach(options) { option in
                    row(option)
                }
            }
        }
    }

    private func row(_ option: HarnessOption) -> some View {
        let chosen = selection == option.id
        return Button {
            selection = option.id
        } label: {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(option.label)
                        .font(TypeScale.font(TypeScale.sm, weight: chosen ? .semibold : .regular))
                        .foregroundStyle(option.isSelectable ? Tokens.textPrimary : Tokens.textTertiary)
                        .lineLimit(1)
                    Text(option.note)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(option.isSelectable ? Tokens.textMuted : Tokens.textTertiary)
                        .lineLimit(1)
                }
                Spacer(minLength: 6)
                if chosen {
                    Image(systemName: "checkmark")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(
            RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                .fill(chosen ? Tokens.controlActive : .clear))
        .disabled(!option.isSelectable || !isEnabled)
        // The row's own sentence is its accessibility value too, so a disabled row explains itself
        // to a screen reader without a credential ever being part of the sentence.
        .accessibilityValue(option.note)
        .accessibilityIdentifier("harness.\(option.id)")
        .duneFocusQuiet()
    }
}

/// A value the owner has to carry somewhere else — a URL to open, a code to type there — with the
/// one verb that makes carrying it possible.
///
/// Both apps draw the same line while a harness waits for its owner, so the *pending* row and the
/// pending sheet say the same thing in the same shape. Nothing here is secret: a login URL and a
/// one-time code are for the person, and neither is a credential this app stores.
public struct HarnessSetupLine: View {
    private let label: String
    private let value: String
    private let monospaced: Bool

    @State private var copied = false

    public init(label: String, value: String, monospaced: Bool = false) {
        self.label = label
        self.value = value
        self.monospaced = monospaced
    }

    public var body: some View {
        HStack(spacing: 6) {
            Text(label)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .lineLimit(1)
            Text(value)
                .font(monospaced
                      ? .system(.caption, design: .monospaced)
                      : TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textSecondary)
                .lineLimit(1)
                .truncationMode(.middle)
            Button(copied ? "Copied" : "Copy") {
                HarnessSetupLine.copy(value)
                copied = true
            }
            .buttonStyle(.borderless)
            .controlSize(.small)
            .duneFocusQuiet()
            .accessibilityLabel("Copy \(label)")
        }
    }

    /// One implementation on both platforms, so a copy behaves the same on a Mac and on a phone.
    static func copy(_ text: String) {
        #if canImport(UIKit)
        UIPasteboard.general.string = text
        #elseif canImport(AppKit)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
    }
}
