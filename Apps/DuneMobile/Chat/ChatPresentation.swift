import SwiftUI
import UIKit
import DuneKit
import DuneUI

/// The composer's measured height probe. There is no fade around the composer; the height is
/// reported upward so the transcript's bottom inset and reserved jump band clear it exactly.
struct ChatComposerChrome<Content: View>: View {
    private let content: Content
    let onHeightChange: (CGFloat) -> Void

    init(onHeightChange: @escaping (CGFloat) -> Void,
         @ViewBuilder content: () -> Content) {
        self.onHeightChange = onHeightChange
        self.content = content()
    }

    var body: some View {
        content
            .background(
                GeometryReader { geo in
                    Color.clear
                        .onAppear { onHeightChange(geo.size.height) }
                        .onChange(of: geo.size.height) { _, value in
                            onHeightChange(value)
                        }
                }
            )
    }
}

/// The transparent band the jump-to-latest control lives in when the reader is away from the
/// bottom. Its height is reserved in the transcript inset so the button never overlaps content.
struct ChatJumpBand: View {
    let action: () -> Void

    var body: some View {
        ZStack(alignment: .bottom) {
            Color.clear
                .allowsHitTesting(false)
            Button(action: action) {
                Image(systemName: "chevron.down")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(Tokens.textSecondary)
                    .frame(width: ChatLayout.jumpButtonDiameter,
                           height: ChatLayout.jumpButtonDiameter)
                    .duneGlass(Circle(), interactive: true)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .padding(.bottom, ChatLayout.jumpBandPadding)
            .accessibilityIdentifier("conversationScrollToBottom")
            .accessibilityLabel("Scroll to latest message")
            .duneFocusQuiet()
        }
        .frame(height: ChatLayout.jumpBandHeight)
    }
}
