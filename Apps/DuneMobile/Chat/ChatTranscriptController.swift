import SwiftUI
import UIKit
import CoreImage
import CoreImage.CIFilterBuiltins
import DuneKit
import DuneUI

/// One fixed-height table row: the stable id, the combined visual/layout fingerprint, the
/// precomputed height and the view hosted in the cell.
struct ChatTableRow: Identifiable {
    let id: String
    let fingerprint: String
    let layoutFingerprint: String
    let height: CGFloat
    /// Visual content height below the row's top gap; Find compares this with ToolCardLayout.
    let contentHeight: CGFloat
    let anchorIDs: [String]
    let view: AnyView

    func contains(_ anchor: String) -> Bool {
        id == anchor || anchorIDs.contains(anchor)
    }
}

/// Direct-chat-only diagnostics. Release builds keep the existing masked effect.
enum ChatBackdropMode: String, CaseIterable, Identifiable, Hashable {
    case legacy, unmaskedUIKit, swiftUIMaterial, swiftUITaper, nativeBottom, nativeTop, variableRadius

    var id: String { rawValue }
    var title: String {
        switch self {
        case .legacy: return "860 baseline"
        case .unmaskedUIKit: return "UIKit plain"
        case .swiftUIMaterial: return "SwiftUI material"
        case .swiftUITaper: return "SwiftUI taper"
        case .nativeBottom: return "Native bottom"
        case .nativeTop: return "Native top"
        case .variableRadius: return "Variable radius"
        }
    }
    var usesSwiftUIOverlay: Bool { self == .swiftUIMaterial || self == .swiftUITaper }
}

enum ChatTableAnchor: Equatable {
    case top
    case center
    case bottom
}

/// Commands from the conversation screen into the live table.
final class ChatTranscriptController {
    weak var coordinator: ChatTranscriptCoordinator?

    var isAtBottomNow: Bool { coordinator?.isAtBottomNow ?? true }

    func scrollToBottom(animated: Bool) {
        coordinator?.scrollToBottom(animated: animated)
    }

    func scrollTo(id: String, anchor: ChatTableAnchor, animated: Bool,
                  memberCenterFromTop: CGFloat? = nil) {
        coordinator?.scrollTo(id: id, anchor: anchor, animated: animated,
                              memberCenterFromTop: memberCenterFromTop)
    }

    /// The height of the row containing `anchor` once the table has committed the last applied
    /// batch, or nil while a batch is pending/deferred. Find uses it to wait for a real layout
    /// commit instead of guessing that one `Task.yield()` was enough.
    func committedHeight(containing anchor: String) -> CGFloat? {
        coordinator?.committedHeight(containing: anchor)
    }

    func noteUserBeganDragging() {
        coordinator?.noteUserBeganDragging()
    }

    func noteUserEndedDragging() {
        coordinator?.noteUserEndedDragging()
    }
}

/// A native flipped table whose rows are fixed-height cells. Row heights are computed by the row
/// model before `apply(rows:)`; nothing in the cell measures itself, and no preference feeds a
/// proposed height back into the table.
struct ChatTranscriptHost: UIViewRepresentable {
    let rows: [ChatTableRow]
    let controller: ChatTranscriptController
    @Binding var followsStream: Bool
    @Binding var atBottom: Bool
    let bottomInset: CGFloat
    let topInset: CGFloat
    /// Measured height of the floating SwiftUI header controls (no safe area); drives only the
    /// backdrop taper, never content insets.
    let headerHeight: CGFloat
    var backdropMode: ChatBackdropMode = .legacy
    let onEdgeSwipe: () -> Void
    let onTap: (CGPoint) -> Void

    func makeCoordinator() -> ChatTranscriptCoordinator {
        let coordinator = ChatTranscriptCoordinator(parent: self)
        controller.coordinator = coordinator
        return coordinator
    }

    func makeUIView(context: Context) -> ChatTranscriptContainerView {
        let container = ChatTranscriptContainerView()
        let table = ChatTranscriptTableView(frame: .zero, style: .plain)
        table.transform = CGAffineTransform(scaleX: 1, y: -1)
        table.backgroundColor = .clear
        table.layoutMargins = .zero
        table.separatorStyle = .none
        table.estimatedRowHeight = 0
        table.estimatedSectionHeaderHeight = 0
        table.estimatedSectionFooterHeight = 0
        table.sectionHeaderTopPadding = 0
        table.rowHeight = 0
        table.contentInsetAdjustmentBehavior = .never
        table.keyboardDismissMode = .interactive
        table.showsVerticalScrollIndicator = false
        table.showsHorizontalScrollIndicator = false
        table.automaticallyAdjustsScrollIndicatorInsets = false
        table.allowsSelection = false
        table.delaysContentTouches = false
        table.scrollsToTop = false
        table.register(ChatTranscriptCell.self, forCellReuseIdentifier: ChatTranscriptCell.reuse)
        table.dataSource = context.coordinator
        table.delegate = context.coordinator
        table.prefetchDataSource = context.coordinator
        container.install(table: table)
        container.updateHeaderHeight(headerHeight)
        container.updateBackdropMode(backdropMode)
        container.onLayout = { [weak coordinator = context.coordinator] in
            coordinator?.containerDidLayout()
        }
        context.coordinator.attach(to: table)
        return container
    }

    func updateUIView(_ uiView: ChatTranscriptContainerView, context: Context) {
        context.coordinator.parent = self
        uiView.updateHeaderHeight(headerHeight)
        uiView.updateBackdropMode(backdropMode)
        context.coordinator.apply(rows: rows)
        uiView.invalidateVariableBackdrop()
    }

    static func dismantleUIView(_ uiView: ChatTranscriptContainerView, coordinator: ChatTranscriptCoordinator) {
        uiView.stopVariableBackdrop()
        coordinator.detach()
    }
}

/// Hosts the flipped table at the full bounds of the representable so it extends behind the status
/// bar and home indicator, with the single top-edge material stand-in behind the floating header.
final class ChatTranscriptContainerView: UIView {
    let edgeHost = UIScrollView()
    let topEdgeElement = UIView()
    private let standIn = TranscriptEdgeStandIn()
    // Independent, unmasked probe; never shares the suspect gradient layer.
    private let plainBlur = UIVisualEffectView(effect: UIBlurEffect(style: .systemMaterial))
    private let variableBackdrop = VariableRadiusBackdropView()
    private var backdropMode: ChatBackdropMode = .legacy
    private(set) var table: ChatTranscriptTableView?
    var onLayout: (() -> Void)?
    private var lastSize: CGSize = .zero
    private var headerContentHeight: CGFloat = 48

    func updateHeaderHeight(_ height: CGFloat) {
        let clamped = min(max(height, 0), 180)
        guard abs(headerContentHeight - clamped) > 0.5 else { return }
        headerContentHeight = clamped
        setNeedsLayout()
    }

    func install(table: ChatTranscriptTableView) {
        self.table = table
        backgroundColor = .clear
        clipsToBounds = false
        edgeHost.backgroundColor = .clear
        edgeHost.isScrollEnabled = false
        edgeHost.contentInsetAdjustmentBehavior = .never
        edgeHost.showsVerticalScrollIndicator = false
        edgeHost.showsHorizontalScrollIndicator = false
        edgeHost.scrollsToTop = false
        edgeHost.clipsToBounds = false
        addSubview(edgeHost)
        edgeHost.addSubview(table)
        topEdgeElement.isUserInteractionEnabled = false
        topEdgeElement.backgroundColor = .clear
        addSubview(topEdgeElement)
        addSubview(standIn)
        plainBlur.backgroundColor = .clear
        plainBlur.alpha = 1
        plainBlur.isUserInteractionEnabled = false
        plainBlur.accessibilityElementsHidden = true
        plainBlur.isHidden = true
        addSubview(plainBlur)
        variableBackdrop.source = edgeHost
        variableBackdrop.scrollView = table
        variableBackdrop.isHidden = true
        addSubview(variableBackdrop)
        configureBackdropMode()
    }

    func updateBackdropMode(_ mode: ChatBackdropMode) {
        guard mode != backdropMode else { return }
        backdropMode = mode
        configureBackdropMode()
        setNeedsLayout()
    }

    private var resolvedMode: ChatBackdropMode {
        if #available(iOS 26.0, *) { return backdropMode }
        if backdropMode == .nativeBottom || backdropMode == .nativeTop { return .unmaskedUIKit }
        return backdropMode
    }

    private func configureBackdropMode() {
        let mode = resolvedMode
        standIn.isHidden = mode != .legacy
        plainBlur.isHidden = mode != .unmaskedUIKit
        variableBackdrop.isHidden = mode != .variableRadius
        variableBackdrop.setActive(mode == .variableRadius)
        if #available(iOS 26.0, *), let table {
            // The wrapper never scrolls. Only the real table gets an edge effect.
            edgeHost.topEdgeEffect.isHidden = true
            edgeHost.bottomEdgeEffect.isHidden = true
            table.topEdgeEffect.style = .soft
            table.bottomEdgeEffect.style = .soft
            table.topEdgeEffect.isHidden = mode != .nativeTop
            table.bottomEdgeEffect.isHidden = mode != .nativeBottom
            for interaction in topEdgeElement.interactions {
                topEdgeElement.removeInteraction(interaction)
            }
            if mode == .nativeBottom || mode == .nativeTop {
                let interaction = UIScrollEdgeElementContainerInteraction()
                interaction.scrollView = table
                interaction.edge = mode == .nativeBottom ? .bottom : .top
                topEdgeElement.addInteraction(interaction)
            }
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        edgeHost.frame = bounds
        table?.frame = edgeHost.bounds
        edgeHost.contentSize = bounds.size
        // Physical screen top + real safe area (window values when the representable itself
        // reports zero in an edge-to-edge layout) + measured floating controls + short tail.
        let safeTop = max(safeAreaInsets.top, window?.safeAreaInsets.top ?? 0)
        let headerBand = min(bounds.height,
                             ChatChromeGeometry.headerBackdropHeight(safeTop: safeTop,
                                                                     headerHeight: headerContentHeight))
        // Upright marker covers the physical header, even though the table is flipped.
        topEdgeElement.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)
        standIn.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)
        plainBlur.frame = standIn.frame
        variableBackdrop.frame = standIn.frame
        variableBackdrop.invalidateFrame()
        switch resolvedMode {
        case .legacy:
            standIn.isHidden = false
            plainBlur.isHidden = true
            bringSubviewToFront(standIn)
            standIn.setNeedsLayout()
        case .unmaskedUIKit:
            standIn.isHidden = true
            plainBlur.isHidden = false
            bringSubviewToFront(plainBlur)
        case .variableRadius:
            standIn.isHidden = true
            plainBlur.isHidden = true
            bringSubviewToFront(variableBackdrop)
        default:
            standIn.isHidden = true
            plainBlur.isHidden = true
        }
        if bounds.size != lastSize {
            lastSize = bounds.size
            onLayout?()
        }
    }
    func invalidateVariableBackdrop() { variableBackdrop.invalidateFrame() }
    func stopVariableBackdrop() { variableBackdrop.setActive(false) }
}


/** Debug-only selectable rendering experiment using the public Core Image variable-radius filter.
    Unlike alpha masking a UIVisualEffectView, this replaces the sharp pixels throughout the band.
    Captures only the transcript subtree, never the header, composer or window. No image is stored
    or sent; the current frame lives in memory only. Capture cost and scrolling must be measured
    on a physical device before promoting this approach. */
@MainActor
private final class VariableRadiusBackdropView: UIView {
    weak var source: UIView?
    weak var scrollView: UIScrollView?
    private let imageView = UIImageView()
    private let fallback = UIVisualEffectView(effect: UIBlurEffect(style: .systemThinMaterial))
    private lazy var context = CIContext(options: [.cacheIntermediates: false])
    private var displayLink: CADisplayLink?
    private var active = false
    private var dirty = true
    private var previousOffset: CGPoint?
    private var previousSize: CGSize = .zero

    override init(frame: CGRect = .zero) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        accessibilityElementsHidden = true
        backgroundColor = .clear
        fallback.isUserInteractionEnabled = false
        addSubview(fallback)
        imageView.contentMode = .scaleToFill
        imageView.isUserInteractionEnabled = false
        addSubview(imageView)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    func setActive(_ active: Bool) {
        self.active = active
        dirty = true
        updateLink()
    }

    func invalidateFrame() { if active { dirty = true } }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        updateLink()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        imageView.frame = bounds
        fallback.frame = bounds
        if previousSize != bounds.size { dirty = true }
    }

    private func updateLink() {
        if active && window != nil {
            guard displayLink == nil else { return }
            let target = VariableBackdropTick(owner: self)
            let link = CADisplayLink(target: target, selector: #selector(VariableBackdropTick.tick))
            // This experiment intentionally caps captures; never render the entire transcript
            // at 120 Hz. Native material remains the preferred production solution if it works.
            link.preferredFramesPerSecond = 30
            link.add(to: .main, forMode: .common)
            displayLink = link
            dirty = true
        } else {
            displayLink?.invalidate()
            displayLink = nil
            imageView.image = nil
            previousOffset = nil
            previousSize = .zero
        }
    }

    fileprivate func renderFrame() {
        guard active, window != nil, let source, let scrollView,
              bounds.width > 1, bounds.height > 1 else { return }
        if UIAccessibility.isReduceTransparencyEnabled {
            imageView.image = nil
            fallback.isHidden = false
            return
        }
        let offset = scrollView.contentOffset
        guard dirty || previousOffset != offset || previousSize != bounds.size
                    || imageView.image == nil else { return }
        let width = bounds.width
        let band = min(bounds.height, source.bounds.height)
        // Padding beneath the last visible blur pixel keeps the kernel from hitting a cropped
        // source boundary. The radius reaches zero before the image's lower edge.
        let sampleHeight = min(source.bounds.height, band + 30)
        guard width > 1, band > 1 else { return }
        let format = UIGraphicsImageRendererFormat()
        format.scale = min(window?.screen.scale ?? 2, 2)
        format.opaque = true
        var drew = false
        let image = UIGraphicsImageRenderer(size: CGSize(width: width, height: sampleHeight),
                                            format: format).image { renderer in
            UIColor(Tokens.canvas).setFill()
            renderer.fill(CGRect(x: 0, y: 0, width: width, height: sampleHeight))
            drew = source.drawHierarchy(in: CGRect(origin: .zero, size: source.bounds.size),
                                       afterScreenUpdates: false)
        }
        guard drew, let cg = image.cgImage else {
            imageView.image = nil
            fallback.isHidden = false
            return
        }

        let input = CIImage(cgImage: cg)
        let extent = input.extent
        let bandPixels = min(extent.height, (band * format.scale).rounded())
        let lowerY = extent.maxY - bandPixels
        let mask = CIFilter.smoothLinearGradient()
        // Core Image coordinates start at the bottom. Black = zero blur, white = maximum.
        mask.point0 = CGPoint(x: 0, y: lowerY + bandPixels * 0.06)
        mask.point1 = CGPoint(x: 0, y: lowerY + bandPixels * 0.67)
        mask.color0 = CIColor.black
        mask.color1 = CIColor.white
        let filter = CIFilter.maskedVariableBlur()
        filter.inputImage = input.clampedToExtent()
        filter.mask = mask.outputImage
        filter.radius = Float(21 * format.scale)
        let crop = CGRect(x: extent.minX, y: lowerY, width: extent.width, height: bandPixels)
        guard let output = filter.outputImage, let result = context.createCGImage(output, from: crop) else {
            imageView.image = nil
            fallback.isHidden = false
            return
        }
        imageView.image = UIImage(cgImage: result, scale: format.scale, orientation: .up)
        fallback.isHidden = true
        previousOffset = offset
        previousSize = bounds.size
        dirty = false
    }
}

@MainActor
private final class VariableBackdropTick: NSObject {
    weak var owner: VariableRadiusBackdropView?
    init(owner: VariableRadiusBackdropView) { self.owner = owner }
    @objc func tick() { owner?.renderFrame() }
}

final class ChatTranscriptTableView: UITableView {
    override func touchesShouldCancel(in view: UIView) -> Bool { true }
}

/// A fixed-height hosting cell. It hosts SwiftUI row content but never measures it and never
/// reports a height; the table's `heightForRowAt` is the only source of geometry.
final class ChatTranscriptCell: UITableViewCell {
    static let reuse = "ChatTranscriptCell"

    private var host: UIHostingController<ChatCellRoot>?
    private var hostingView: UIView?

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        contentView.backgroundColor = .clear
        // Keep hosted SwiftUI pixels inside the actual committed UITableView row, even during
        // mixed-height updates and reuse. The row projection still owns the height.
        clipsToBounds = true
        contentView.clipsToBounds = true
        selectionStyle = .none
        layoutMargins = .zero
        insetsLayoutMarginsFromSafeArea = false
        contentView.layoutMargins = .zero
        contentView.insetsLayoutMarginsFromSafeArea = false
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    func configure(row: ChatTableRow) {
        let root = ChatCellRoot(view: AnyView(row.view.id(row.id)))
        if let host {
            host.rootView = root
            host.view.invalidateIntrinsicContentSize()
            host.view.setNeedsLayout()
            contentView.setNeedsLayout()
        } else {
            let controller = UIHostingController(rootView: root)
            controller.view.backgroundColor = .clear
            controller.view.clipsToBounds = true
            controller.view.translatesAutoresizingMaskIntoConstraints = false
            contentView.addSubview(controller.view)
            NSLayoutConstraint.activate([
                controller.view.leadingAnchor.constraint(equalTo: contentView.leadingAnchor),
                controller.view.trailingAnchor.constraint(equalTo: contentView.trailingAnchor),
                controller.view.topAnchor.constraint(equalTo: contentView.topAnchor),
                controller.view.bottomAnchor.constraint(equalTo: contentView.bottomAnchor),
            ])
            host = controller
            hostingView = controller.view
        }
    }
}

/// The table is flipped, so the hosted SwiftUI content counter-flips to read upright.
struct ChatCellRoot: View {
    let view: AnyView

    var body: some View {
        view
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .scaleEffect(x: 1, y: -1)
    }
}

final class ChatTranscriptCoordinator: NSObject, UITableViewDataSource, UITableViewDelegate,
    UITableViewDataSourcePrefetching, UIGestureRecognizerDelegate {
    var parent: ChatTranscriptHost
    private weak var tableView: ChatTranscriptTableView?
    private var rows: [ChatTableRow] = []
    private var heightTable = ChatFixedHeightTable()
    private var pendingRows: [ChatTableRow]?
    private var follower = ChatStreamingFollower(followsEnd: true)
    private var isApplying = false
    private(set) var isAtBottomNow = true
    private var dragging = false
    private var applyingInset = false
    private var edgeAttached = false
    private let edge = UIScreenEdgePanGestureRecognizer()
    private let tap = UITapGestureRecognizer()
    private weak var hostWindow: UIWindow?

    init(parent: ChatTranscriptHost) {
        self.parent = parent
        super.init()
        edge.edges = .right
        edge.delegate = self
        edge.addTarget(self, action: #selector(edgeChanged(_:)))
        tap.cancelsTouchesInView = false
        tap.delaysTouchesBegan = false
        tap.delaysTouchesEnded = false
        tap.delegate = self
        tap.addTarget(self, action: #selector(handleTap(_:)))
    }

    func attach(to table: ChatTranscriptTableView) {
        tableView = table
        table.addGestureRecognizer(tap)
        attachWindowGestureIfNeeded()
    }

    private func attachWindowGestureIfNeeded() {
        guard !edgeAttached, let window = tableView?.window else { return }
        edgeAttached = true
        hostWindow = window
        window.addGestureRecognizer(edge)
    }

    func detach() {
        if let table = tableView { table.removeGestureRecognizer(tap) }
        if edgeAttached { hostWindow?.removeGestureRecognizer(edge) }
        edgeAttached = false
    }

    // MARK: Insets and layout

    private func effectiveInsets() -> (top: CGFloat, bottom: CGFloat) {
        guard let table = tableView else { return (0, 0) }
        let safeTop = table.window?.safeAreaInsets.top ?? table.safeAreaInsets.top
        let safeBottom = table.window?.safeAreaInsets.bottom ?? table.safeAreaInsets.bottom
        return (parent.bottomInset + safeBottom, parent.topInset + safeTop)
    }

    func containerDidLayout() {
        guard let table = tableView else { return }
        applyInsetsIfNeeded()
        table.layoutIfNeeded()
    }

    private func applyInsetsIfNeeded() {
        guard let table = tableView, !applyingInset else { return }
        let insets = effectiveInsets()
        let currentTop = table.contentInset.top
        let currentBottom = table.contentInset.bottom
        guard abs(currentTop - insets.top) > 0.5 || abs(currentBottom - insets.bottom) > 0.5 else {
            return
        }
        applyingInset = true
        defer { applyingInset = false }
        let wasAtEnd = isAtBottomNow || parent.followsStream
        table.contentInset = UIEdgeInsets(top: insets.top, left: 0, bottom: insets.bottom, right: 0)
        table.verticalScrollIndicatorInsets = UIEdgeInsets(top: insets.top, left: 0,
                                                          bottom: insets.bottom, right: 0)
        if wasAtEnd && !rows.isEmpty {
            table.setContentOffset(CGPoint(x: 0, y: -insets.top), animated: false)
            isAtBottomNow = true
            if !parent.atBottom { parent.atBottom = true }
            if !parent.followsStream { parent.followsStream = true }
        }
    }

    // MARK: Row updates

    private func updateHeightCache(_ list: [ChatTableRow]) {
        var byID: [String: ChatTableRow] = [:]
        for row in list { byID[row.id] = row }
        let measured = list.map {
            ChatMeasuredRow(id: $0.id, layoutFingerprint: $0.layoutFingerprint, height: $0.height)
        }
        _ = heightTable.ensure(measured) { entry in
            byID[entry.id]?.height ?? entry.height
        }
    }

    func apply(rows newRows: [ChatTableRow]) {
        guard let table = tableView else { return }
        // While a drag or deceleration is active, keep the current table until it settles so a card
        // load or a new chunk never yanks the finger. The pending batch is applied on settle.
        if table.isTracking || table.isDragging || table.isDecelerating {
            let unchanged = rows.count == newRows.count && zip(rows, newRows).allSatisfy { pair in
                pair.0.id == pair.1.id
                    && pair.0.fingerprint == pair.1.fingerprint
                    && pair.0.layoutFingerprint == pair.1.layoutFingerprint
                    && abs(pair.0.height - pair.1.height) <= 0.5
            }
            if unchanged { return }
            pendingRows = newRows
            return
        }
        if isApplying {
            pendingRows = newRows
            return
        }
        applyInsetsIfNeeded()
        attachWindowGestureIfNeeded()
        let old = rows
        let new = newRows
        if old.isEmpty && new.isEmpty {
            rows = new
            updateHeightCache(newRows)
            return
        }
        let wasAtBottom = isAtBottomNow
        let following = parent.followsStream || wasAtBottom
        // Capture the OLD committed geometry and viewport BEFORE mutating the height table or the
        // row list. Restoring afterwards uses the NEW committed heights; mixing them was what
        // made a collapsing tall tool run jump to much older rows.
        let priorAnchor = following ? nil : captureAnchor()
        updateHeightCache(newRows)
        let oldContentHeight = old.reduce(0) { $0 + $1.height }
        let newContentHeight = new.reduce(0) { $0 + $1.height }

        if old.isEmpty {
            rows = new
            table.reloadData()
            table.layoutIfNeeded()
            scrollToBottom(animated: false)
            follower = ChatStreamingFollower(followsEnd: true)
            follower.followLanded(at: newContentHeight)
            syncAtBottom()
            return
        }

        let oldIDs = old.map(\.id)
        let newIDs = new.map(\.id)
        let growth = newContentHeight - oldContentHeight

        if oldIDs == newIDs {
            let changed = zip(old, new).enumerated().compactMap { index, pair -> IndexPath? in
                let fingerprintChanged = pair.0.fingerprint != pair.1.fingerprint
                let layoutChanged = pair.0.layoutFingerprint != pair.1.layoutFingerprint
                let heightChanged = abs(pair.0.height - pair.1.height) > 0.5
                return (fingerprintChanged || layoutChanged || heightChanged)
                    ? IndexPath(row: index, section: 0) : nil
            }
            rows = new
            guard !changed.isEmpty else { return }
            let anchor = following ? nil : priorAnchor
            isApplying = true
            UIView.performWithoutAnimation {
                table.reloadRows(at: changed, with: .none)
                table.layoutIfNeeded()
            }
            isApplying = false
            if following {
                carryLiveEnd(growth: growth, contentHeight: newContentHeight)
            } else {
                restore(anchor)
            }
            finishApply()
            return
        }

        let anchor = following ? nil : priorAnchor
        let oldSet = Set(oldIDs)
        let newSet = Set(newIDs)
        let oldCommon = oldIDs.filter { newSet.contains($0) }
        let newCommon = newIDs.filter { oldSet.contains($0) }
        rows = new
        isApplying = true

        // UIKit applies reloads/deletes against the pre-batch index space and inserts against the
        // post-delete one, so a reload index computed from the new array can point at a shifted or
        // nonexistent row when ids differ. If the common rows reordered, or any common row changed,
        // reload everything from the new rows instead of mixing reloads with insert/delete.
        let commonChanged: Bool
        if oldCommon != newCommon {
            commonChanged = true
        } else {
            var oldByID: [String: ChatTableRow] = [:]
            for row in old { oldByID[row.id] = row }
            var newByID: [String: ChatTableRow] = [:]
            for row in new { newByID[row.id] = row }
            commonChanged = newCommon.contains { id in
                guard let before = oldByID[id], let after = newByID[id] else { return true }
                return before.fingerprint != after.fingerprint
                    || before.layoutFingerprint != after.layoutFingerprint
                    || abs(before.height - after.height) > 0.5
            }
        }
        if commonChanged {
            UIView.performWithoutAnimation {
                table.reloadData()
                table.layoutIfNeeded()
            }
            isApplying = false
            if following {
                carryLiveEnd(growth: growth, contentHeight: newContentHeight)
            } else {
                restore(anchor)
            }
            finishApply()
            return
        }

        let deletes = oldIDs.enumerated().filter { !newSet.contains($0.element) }
            .map { IndexPath(row: $0.offset, section: 0) }
        let inserts = newIDs.enumerated().filter { !oldSet.contains($0.element) }
            .map { IndexPath(row: $0.offset, section: 0) }
        if deletes.isEmpty && inserts.isEmpty {
            isApplying = false
            if following {
                carryLiveEnd(growth: growth, contentHeight: newContentHeight)
            } else {
                restore(anchor)
            }
            finishApply()
            return
        }
        UIView.performWithoutAnimation {
            table.performBatchUpdates({
                if !deletes.isEmpty { table.deleteRows(at: deletes, with: .none) }
                if !inserts.isEmpty { table.insertRows(at: inserts, with: .none) }
            }, completion: { _ in
                table.layoutIfNeeded()
                if following {
                    self.carryLiveEnd(growth: growth, contentHeight: newContentHeight)
                } else {
                    self.restore(anchor)
                }
                self.isApplying = false
                self.finishApply()
            })
        }
    }

    /// The committed height of the row containing `anchor`, or nil while a batch is deferred.
    func committedHeight(containing anchor: String) -> CGFloat? {
        guard pendingRows == nil, !isApplying,
              let table = tableView, !table.isTracking, !table.isDragging, !table.isDecelerating,
              let index = rowIndex(containing: anchor) else { return nil }
        // Find's ToolCardLayout height is the visual content height, not `gap + contentHeight`.
        // Comparing the table's full row height to it made the exact-member wait never satisfy.
        return rows[index].contentHeight
    }

    private func finishApply() {
        syncAtBottom()
        if let pending = pendingRows, !isApplying,
           let table = tableView, !table.isTracking, !table.isDragging, !table.isDecelerating {
            pendingRows = nil
            apply(rows: pending)
        }
    }

    /// Carry growth at the live end without starting a new scroll animation or glide.
    private func carryLiveEnd(growth: CGFloat, contentHeight: CGFloat) {
        guard let table = tableView else { return }
        let target = CGPoint(x: 0, y: -table.contentInset.top)
        follower.setFollowsEnd(true)
        let decision = follower.contentChanged(contentHeight: contentHeight,
                                               contentOffset: table.contentOffset.y,
                                               topInset: table.contentInset.top,
                                               userInteracting: false)
        switch decision {
        case .carry(let offset, _):
            // The offset is already the live end. Growth is reflected by contentSize; setting the
            // same offset again would interrupt an in-flight glide.
            if abs(table.contentOffset.y - offset) > 0.5 {
                table.setContentOffset(CGPoint(x: 0, y: offset), animated: false)
            }
            follower.followLanded(at: contentHeight)
            if !isAtBottomNow { isAtBottomNow = true }
            if !parent.atBottom { parent.atBottom = true }
            if !parent.followsStream { parent.followsStream = true }
        case .follow(let offset):
            table.setContentOffset(CGPoint(x: 0, y: offset), animated: false)
            follower.followLanded(at: contentHeight)
            syncAtBottom()
        case .none, .hold:
            _ = target
        }
        _ = growth
    }

    // MARK: Anchors

    private func currentHeights() -> [ChatRowHeight] {
        rows.map { ChatRowHeight(id: $0.id, height: heightTable[$0.id] ?? $0.height) }
    }

    private func captureAnchor() -> ChatAnchor? {
        guard let table = tableView, !rows.isEmpty else { return nil }
        var visible = table.indexPathsForVisibleRows ?? []
        if visible.isEmpty {
            table.layoutIfNeeded()
            visible = table.indexPathsForVisibleRows ?? []
        }
        let ordered = visible.map(\.row).sorted(by: >).filter { $0 >= 0 && $0 < rows.count }
        guard !ordered.isEmpty else { return nil }
        let visibleIDs = ordered.map { rows[$0].id }
        return ChatTranscriptAnchorKeeper.capture(rows: currentHeights(),
                                                  visibleRowIDs: visibleIDs,
                                                  contentOffsetY: table.contentOffset.y)
    }

    private func restore(_ anchor: ChatAnchor?) {
        guard let table = tableView, let anchor else { return }
        let heights = currentHeights()
        guard let target = ChatTranscriptAnchorKeeper.restore(
            anchor,
            rows: heights,
            topInset: table.contentInset.top,
            bottomInset: table.contentInset.bottom,
            viewportHeight: table.bounds.height
        ) else {
            if parent.followsStream { scrollToBottom(animated: false) }
            syncAtBottom()
            return
        }
        if abs(table.contentOffset.y - target) > 0.5 {
            table.setContentOffset(CGPoint(x: 0, y: target), animated: false)
        }
        syncAtBottom()
    }

    private func rowIndex(containing id: String) -> Int? {
        if let exact = rows.firstIndex(where: { $0.id == id }) { return exact }
        return rows.firstIndex(where: { $0.anchorIDs.contains(id) })
    }

    // MARK: Commands

    func scrollToBottom(animated: Bool) {
        guard let table = tableView else { return }
        let target = CGPoint(x: 0, y: -table.contentInset.top)
        follower.setFollowsEnd(true)
        if animated { table.setContentOffset(target, animated: true) }
        else { table.setContentOffset(target, animated: false) }
        let height = rows.reduce(0) { $0 + (heightTable[$1.id] ?? $1.height) }
        follower.followLanded(at: height)
        isAtBottomNow = true
        if !parent.atBottom { parent.atBottom = true }
        if !parent.followsStream { parent.followsStream = true }
    }

    func scrollTo(id: String, anchor: ChatTableAnchor, animated: Bool,
                  memberCenterFromTop: CGFloat? = nil) {
        guard let table = tableView, let index = rowIndex(containing: id) else { return }
        let indexPath = IndexPath(row: index, section: 0)
        table.layoutIfNeeded()
        let rect = table.rectForRow(at: indexPath)
        let minOffset = -table.contentInset.top
        let maxOffset = max(minOffset,
                            table.contentSize.height + table.contentInset.bottom - table.bounds.height)
        let desired: CGFloat
        switch anchor {
        case .top: desired = rect.maxY - parent.topInset - 8
        case .center:
            // The table is flipped, so the visual top of a row is rect.maxY. Offsetting the focus
            // point by the premeasured card center lets a tall run land on the selected member.
            let focusY = rect.maxY - (memberCenterFromTop ?? rect.height / 2)
            desired = focusY - table.bounds.height / 2
        case .bottom: desired = rect.minY - table.bounds.height + parent.bottomInset + 8
        }
        let offset = CGPoint(x: 0, y: min(maxOffset, max(minOffset, desired)))
        table.setContentOffset(offset, animated: animated)
    }

    // MARK: Table data source

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        rows.count
    }

    func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat {
        guard indexPath.row < rows.count else { return 0 }
        let row = rows[indexPath.row]
        return heightTable[row.id] ?? row.height
    }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: ChatTranscriptCell.reuse,
                                                 for: indexPath)
        guard let hosting = cell as? ChatTranscriptCell,
              indexPath.row < rows.count else { return cell }
        hosting.configure(row: rows[indexPath.row])
        return hosting
    }

    func tableView(_ tableView: UITableView, prefetchRowsAt indexPaths: [IndexPath]) {}

    // MARK: Scrolling

    func noteUserBeganDragging() {
        dragging = true
    }

    func noteUserEndedDragging() {
        dragging = false
        if let pending = pendingRows {
            pendingRows = nil
            apply(rows: pending)
        }
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        dragging = true
        follower.setFollowsEnd(false)
        if parent.followsStream { parent.followsStream = false }
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        let nowBottom = scrollView.contentOffset.y <= -scrollView.contentInset.top + 6
        if nowBottom != isAtBottomNow { isAtBottomNow = nowBottom }
        if scrollView.isTracking || scrollView.isDragging || scrollView.isDecelerating {
            let following = nowBottom
            follower.userScrolled(atBottom: following)
            if following != parent.followsStream { parent.followsStream = following }
            if nowBottom != parent.atBottom { parent.atBottom = nowBottom }
        }
    }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        dragging = false
        if !decelerate {
            syncAtBottom()
            if let pending = pendingRows {
                pendingRows = nil
                apply(rows: pending)
            }
        }
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        syncAtBottom()
        if let pending = pendingRows {
            pendingRows = nil
            apply(rows: pending)
        }
    }

    private func syncAtBottom() {
        guard let table = tableView else { return }
        let nowBottom = table.contentOffset.y <= -table.contentInset.top + 6
        if nowBottom != isAtBottomNow { isAtBottomNow = nowBottom }
        if nowBottom != parent.atBottom { parent.atBottom = nowBottom }
        if !dragging, !table.isDragging, !table.isDecelerating,
           nowBottom != parent.followsStream {
            parent.followsStream = nowBottom
        }
    }

    // MARK: Edge swipe + tap outside the composer

    @objc private func edgeChanged(_ gesture: UIScreenEdgePanGestureRecognizer) {
        guard gesture.state == .ended else { return }
        parent.onEdgeSwipe()
    }

    @objc private func handleTap(_ gesture: UITapGestureRecognizer) {
        guard gesture.state == .ended else { return }
        parent.onTap(gesture.location(in: nil))
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                           shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        true
    }
}
