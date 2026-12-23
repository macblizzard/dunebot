import SwiftUI
import UIKit
import DuneKit
import DuneUI

/// The soft material backdrops behind the floating header and the floating composer.
enum ChatFadeEdge {
    case top
    case bottom
}

/// A UIKit material blur masked by a gradient, with a light page wash over it. It extends to the
/// screen edge behind the status bar or home indicator and feathers out before reaching content.
final class ChatFadeUIView: UIView {
    private let blur = UIVisualEffectView(effect: UIBlurEffect(style: .systemThinMaterial))
    private let blurHost = UIView()
    private let blurMask = CAGradientLayer()
    private let wash = CAGradientLayer()
    private var reduceToken: NSObjectProtocol?

    var edge: ChatFadeEdge = .top {
        didSet { updateColors(); setNeedsLayout() }
    }
    /// The distance over which the material thins to clear.
    var feather: CGFloat = ChatLayout.topFadeFeather
    /// For the bottom edge, how far from the top the material takes to become solid.
    var bottomFadeStart: CGFloat = ChatLayout.bottomFadeHeight

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        blurHost.isUserInteractionEnabled = false
        addSubview(blurHost)
        blurHost.addSubview(blur)
        blurHost.layer.mask = blurMask
        layer.addSublayer(wash)
        updateColors()
        reduceToken = NotificationCenter.default.addObserver(
            forName: UIAccessibility.reduceTransparencyStatusDidChangeNotification,
            object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.updateColors() }
        }
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    deinit {
        if let reduceToken { NotificationCenter.default.removeObserver(reduceToken) }
    }

    private func updateColors() {
        let solid = UIAccessibility.isReduceTransparencyEnabled
        blur.isHidden = solid
        blurHost.layer.mask = solid ? nil : blurMask
        let page = UIColor(Tokens.canvas).resolvedColor(with: traitCollection)
        switch edge {
        case .top:
            wash.colors = solid
                ? [page.cgColor, page.cgColor, page.withAlphaComponent(0).cgColor]
                : [page.withAlphaComponent(0.18).cgColor,
                   page.withAlphaComponent(0.08).cgColor,
                   page.withAlphaComponent(0).cgColor]
        case .bottom:
            wash.colors = solid
                ? [page.withAlphaComponent(0).cgColor, page.cgColor, page.cgColor]
                : [page.withAlphaComponent(0).cgColor,
                   page.withAlphaComponent(0.42).cgColor,
                   page.withAlphaComponent(0.68).cgColor]
        }
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        blurHost.frame = bounds
        blur.frame = bounds
        blurMask.frame = bounds
        wash.frame = bounds
        let h = max(1, bounds.height)
        switch edge {
        case .top:
            let hold = max(0, min(1, (h - max(0, feather)) / h))
            if UIAccessibility.isReduceTransparencyEnabled {
                blurMask.locations = [0, NSNumber(value: Double(hold)), 1]
                wash.locations = [0, NSNumber(value: Double(hold)), 1]
            } else {
                blurMask.colors = [UIColor.black.cgColor, UIColor.black.cgColor,
                                   UIColor.clear.cgColor]
                blurMask.locations = [0, NSNumber(value: Double(hold)), 1]
                wash.locations = [0, NSNumber(value: Double(max(0, hold * 0.9))), 1]
            }
        case .bottom:
            let start = max(0, min(0.95, bottomFadeStart / h))
            blurMask.colors = [UIColor.clear.cgColor, UIColor.black.cgColor,
                               UIColor.black.cgColor]
            blurMask.locations = [0, NSNumber(value: Double(start)), 1]
            wash.locations = [0, NSNumber(value: Double(start)), 1]
        }
        CATransaction.commit()
    }

    override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection)
        if traitCollection.userInterfaceStyle != previousTraitCollection?.userInterfaceStyle {
            updateColors()
        }
    }
}

struct ChatFadeBackdrop: UIViewRepresentable {
    let edge: ChatFadeEdge
    var feather: CGFloat = ChatLayout.topFadeFeather
    var bottomFadeStart: CGFloat = ChatLayout.bottomFadeHeight

    func makeUIView(context: Context) -> ChatFadeUIView {
        let view = ChatFadeUIView()
        view.edge = edge
        view.feather = feather
        view.bottomFadeStart = bottomFadeStart
        return view
    }

    func updateUIView(_ uiView: ChatFadeUIView, context: Context) {
        if uiView.edge != edge {
            uiView.edge = edge
        }
        if abs(uiView.feather - feather) > 0.5 {
            uiView.feather = feather
        }
        if abs(uiView.bottomFadeStart - bottomFadeStart) > 0.5 {
            uiView.bottomFadeStart = bottomFadeStart
        }
    }
}

/// The header layer: the screen-edge-to-header soft material fade sits behind the floating
/// controls, never a flat dark strip or a hard cutoff.
struct ChatHeaderChrome<Content: View>: View {
    private let content: Content
    @State private var contentHeight: CGFloat = 64

    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    var body: some View {
        content
            .background(
                GeometryReader { geo in
                    Color.clear
                        .onAppear { contentHeight = geo.size.height }
                        .onChange(of: geo.size.height) { _, value in contentHeight = value }
                }
            )
            .background(alignment: .top) {
                ChatFadeBackdrop(edge: .top, feather: ChatLayout.topFadeFeather)
                    .frame(height: contentHeight + 220 + ChatLayout.topFadeFeather)
                    .offset(y: -220)
                    .allowsHitTesting(false)
            }
    }
}

/// The composer's own floating fade and height probe. The fade reaches below the home indicator;
/// its height is reported upward so the transcript's bottom inset clears it exactly.
struct ChatComposerChrome<Content: View>: View {
    private let content: Content
    let onHeightChange: (CGFloat) -> Void
    @State private var contentHeight: CGFloat = 80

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
                        .onAppear {
                            contentHeight = geo.size.height
                            onHeightChange(geo.size.height)
                        }
                        .onChange(of: geo.size.height) { _, value in
                            contentHeight = value
                            onHeightChange(value)
                        }
                }
            )
            .background(alignment: .bottom) {
                ChatFadeBackdrop(edge: .bottom,
                                 bottomFadeStart: ChatLayout.bottomFadeHeight)
                    .frame(height: contentHeight + ChatLayout.bottomFadeHeight + 120)
                    .offset(y: 120)
                    .allowsHitTesting(false)
            }
    }
}

/// The clear band the jump-to-latest control lives in when the reader is away from the bottom.
/// The band masks the rows behind it with the page colour and the button is centred inside it.
struct ChatJumpBand: View {
    let action: () -> Void

    var body: some View {
        ZStack(alignment: .bottom) {
            LinearGradient(colors: [Tokens.canvas.opacity(0),
                                    Tokens.canvas.opacity(0.94),
                                    Tokens.canvas],
                           startPoint: .top, endPoint: .bottom)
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
