import DuneKit
import SwiftUI

/// Three plain action rows on an empty chat. A row fills the composer draft for editing — it never
/// sends. Shared by the phone's empty chat and the Mac transcript so both shells offer the same
/// first turn.
public struct ChatStarterList: View {
    public let starters: [ChatStarter]
    public let onPick: (ChatStarter) -> Void

    private let currentDraft: () -> String
    @State private var pendingStarter: ChatStarter?

    public init(starters: [ChatStarter], currentDraft: @escaping () -> String = { "" },
                onPick: @escaping (ChatStarter) -> Void) {
        self.starters = starters
        self.currentDraft = currentDraft
        self.onPick = onPick
    }

    public var body: some View {
        VStack(spacing: 8) {
            ForEach(starters) { starter in
                Button {
                    let draft = currentDraft()
                    if draft.isEmpty || draft == starter.draft {
                        onPick(starter)
                    } else {
                        pendingStarter = starter
                    }
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: starter.symbol)
                            .font(.system(size: TypeScale.md, weight: .medium))
                            .foregroundStyle(Tokens.accent)
                            .frame(width: 22, alignment: .center)
                        Text(starter.title)
                            .font(TypeScale.font(TypeScale.md, weight: .medium))
                            .foregroundStyle(Tokens.textPrimary)
                            .multilineTextAlignment(.leading)
                        Spacer(minLength: 8)
                        Image(systemName: "arrow.up.right")
                            .font(.system(size: TypeScale.label, weight: .medium))
                            .foregroundStyle(Tokens.textMuted)
                    }
                    .padding(.horizontal, 14)
                    .frame(minHeight: 46)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .fill(Tokens.surface.opacity(0.58))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .strokeBorder(Tokens.border.opacity(0.55), lineWidth: 0.5)
                    )
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel(starter.title)
                .accessibilityHint("Fills the message box for you to edit.")
            }
        }
        .confirmationDialog("Replace your current draft?", isPresented: Binding(
            get: { pendingStarter != nil },
            set: { if !$0 { pendingStarter = nil } }
        ), titleVisibility: .visible, presenting: pendingStarter) { starter in
            Button("Replace draft") { onPick(starter) }
                .duneFocusQuiet()
            Button("Keep editing", role: .cancel) {}
                .duneFocusQuiet()
        } message: { _ in
            Text("The starter will replace the unsent text in the composer.")
        }
    }
}
