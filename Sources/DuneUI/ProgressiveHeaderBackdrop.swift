#if os(iOS)
import SwiftUI
import UIKit
import DuneKit

/// Live frosted-glass backdrop for the floating chat header.
///
/// The gradient is installed as `UIVisualEffectView.mask` — UIKit's direct mask API — never as a
/// layer mask on an ancestor of the effect view. Every ancestor is clear and fully opaque (alpha
/// 1) with no clipping/rasterisation/compositing-group isolation, so the effect samples the live
/// transcript underneath. The view is upright, noninteractive and decorative only.
public final class ProgressiveHeaderBackdropView: UIView {
    public let effectView: UIVisualEffectView
    private let fadeMask = HeaderFadeMaskView(frame: .zero)
    private let wash = CAGradientLayer()
    private let material: UIBlurEffect.Style
    private var reduceToken: NSObjectProtocol?
    private var contrastToken: NSObjectProtocol?
    private var lastMaskSize: CGSize = .zero
    private var lastMode: HeaderBackdropMode?

    public init(frame: CGRect = .zero, material: UIBlurEffect.Style = .systemThinMaterial) {
        self.material = material
        self.effectView = UIVisualEffectView(effect: UIBlurEffect(style: material))
        super.init(frame: frame)
        isUserInteractionEnabled = false
        isAccessibilityElement = false
        accessibilityElementsHidden = true
        backgroundColor = .clear
        alpha = 1
        clipsToBounds = false
        effectView.backgroundColor = .clear
        effectView.alpha = 1
        effectView.isUserInteractionEnabled = false
        effectView.clipsToBounds = false
        addSubview(effectView)
        layer.addSublayer(wash)
        wash.locations = [0, 0.65, 1]
        wash.isHidden = true
        updateAppearance()
        reduceToken = NotificationCenter.default.addObserver(
            forName: UIAccessibility.reduceTransparencyStatusDidChangeNotification,
            object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.updateAppearance() }
        }
        contrastToken = NotificationCenter.default.addObserver(
            forName: UIAccessibility.darkerSystemColorsStatusDidChangeNotification,
            object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.updateAppearance() }
        }
    }

    public required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    deinit {
        if let reduceToken { NotificationCenter.default.removeObserver(reduceToken) }
        if let contrastToken { NotificationCenter.default.removeObserver(contrastToken) }
    }

    /// Re-evaluates the supported accessibility treatments. The effect view's direct mask is
    /// reapplied whenever the mode changes so UIKit rebuilds the masked effect surfaces.
    /// Reduce Transparency needs a readable surface. Increase Contrast alone keeps the real blur
    /// and adds only a subordinate page-colour veil; normal mode is pure live blur.
    public func updateAppearance() {
        let mode = ChatChromeGeometry.headerBackdropMode(
            reduceTransparency: UIAccessibility.isReduceTransparencyEnabled,
            increaseContrast: UIAccessibility.isDarkerSystemColorsEnabled)
        let page = UIColor(Tokens.canvas).resolvedColor(with: traitCollection)
        switch mode {
        case .blur:
            effectView.isHidden = false
            wash.isHidden = true
        case .blurWithContrastVeil:
            effectView.isHidden = false
            wash.isHidden = false
            wash.colors = [page.withAlphaComponent(0.24).cgColor,
                           page.withAlphaComponent(0.10).cgColor,
                           page.withAlphaComponent(0).cgColor]
        case .solidFallback:
            // Reduce Transparency needs a readable surface rather than an absent/clear band.
            effectView.isHidden = true
            wash.isHidden = false
            wash.colors = [page.cgColor, page.withAlphaComponent(0.92).cgColor,
                           page.withAlphaComponent(0).cgColor]
        }
        let changed = lastMode != mode
        lastMode = mode
        if changed { applyDirectMask(force: true) }
        setNeedsLayout()
    }

    private func applyDirectMask(force: Bool = false) {
        let size = effectView.bounds.size
        guard bounds.width > 0, bounds.height > 0, size.width > 0, size.height > 0 else { return }
        guard force || lastMaskSize != size else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        fadeMask.frame = effectView.bounds
        // Direct UIKit mask on the UIVisualEffectView itself. Setting nil first and reassigning
        // makes UIKit rebuild any internal masked effect surfaces after a size/mode change.
        effectView.mask = nil
        if lastMode != .solidFallback { effectView.mask = fadeMask }
        CATransaction.commit()
        lastMaskSize = size
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        effectView.frame = bounds
        wash.frame = bounds
        CATransaction.commit()
        applyDirectMask()
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil {
            lastMaskSize = .zero
            applyDirectMask(force: true)
        }
    }

    public override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection)
        if traitCollection.userInterfaceStyle != previousTraitCollection?.userInterfaceStyle
            || traitCollection.accessibilityContrast != previousTraitCollection?.accessibilityContrast {
            updateAppearance()
        }
    }
}

/// Gradient-backed UIView used as the direct mask. Alpha taper, not a variable-radius blur: the
/// bytes underneath are genuinely defocused and merely fade in strength toward the foot.
final class HeaderFadeMaskView: UIView {
    override class var layerClass: AnyClass { CAGradientLayer.self }
    private var gradient: CAGradientLayer { layer as! CAGradientLayer }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        isAccessibilityElement = false
        backgroundColor = .clear
        gradient.startPoint = CGPoint(x: 0.5, y: 0)
        gradient.endPoint = CGPoint(x: 0.5, y: 1)
        gradient.colors = [
            UIColor.black.cgColor,
            UIColor.black.cgColor,
            UIColor.black.withAlphaComponent(0.45).cgColor,
            UIColor.clear.cgColor,
        ]
        gradient.locations = [0, 0.42, 0.72, 1]
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }
}

/// SwiftUI wrapper for screens whose transcript is a SwiftUI ScrollView (group rooms).
public struct ProgressiveHeaderBackdrop: UIViewRepresentable {
    public var material: UIBlurEffect.Style

    public init(material: UIBlurEffect.Style = .systemThinMaterial) {
        self.material = material
    }

    public func makeUIView(context: Context) -> ProgressiveHeaderBackdropView {
        let view = ProgressiveHeaderBackdropView(material: material)
        view.setContentHuggingPriority(.defaultLow, for: .vertical)
        return view
    }

    public func updateUIView(_ view: ProgressiveHeaderBackdropView, context: Context) {
        view.updateAppearance()
    }
}
#endif
