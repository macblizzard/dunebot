import SwiftUI
import UIKit
import DuneUI

/// One row of the transcript table: its identity, a fingerprint of everything that changes its
/// look, the ids a search/load anchor can name inside it, and the SwiftUI view the cell hosts.
struct TranscriptTableRow: Identifiable {
    let id: String
    let fingerprint: String
    /// Only changes that alter row geometry belong here. Visual-only state (highlight, activity,
    /// reaction, streaming flag) may rebuild the cell but must not trigger a new height pass.
    var layoutFingerprint: String? = nil
    let anchorIDs: [String]
    let view: AnyView

    func contains(_ anchor: String) -> Bool { id == anchor || anchorIDs.contains(anchor) }
}

enum TranscriptTableAnchor: Equatable { case top, center, bottom }

/// Commands from the conversation screen into the live table (scroll to bottom, scroll to a row).
final class TranscriptTableController {
    weak var coordinator: TranscriptTableCoordinator?

    var isAtBottomNow: Bool { coordinator?.isAtBottomNow ?? true }

    func scrollToBottom(animated: Bool) { coordinator?.scrollToBottom(animated: animated) }

    func scrollTo(id: String, anchor: TranscriptTableAnchor, animated: Bool) {
        coordinator?.scrollTo(id: id, anchor: anchor, animated: animated)
    }
}

/// The conversation transcript as a native, flipped `UITableView` — the same scrolling architecture
/// as HQ's chat: cell reuse and native pan/momentum, exact height updates through
/// `UIHostingConfiguration`, bottom pinning while following, and an anchor held while reading
/// history when new rows arrive. No SwiftUI `ScrollView`/`LazyVStack` and no SwiftUI drag gestures
/// sit in the scroll path.
struct TranscriptTableHost: UIViewRepresentable {
    let rows: [TranscriptTableRow]
    let controller: TranscriptTableController
    @Binding var followsStream: Bool
    @Binding var atBottom: Bool
    let bottomInset: CGFloat
    let topInset: CGFloat
    let onEdgeSwipe: () -> Void
    let onTap: (CGPoint) -> Void

    func makeCoordinator() -> TranscriptTableCoordinator {
        let coordinator = TranscriptTableCoordinator(parent: self)
        controller.coordinator = coordinator
        return coordinator
    }

    func makeUIView(context: Context) -> TranscriptContainerView {
        let container = TranscriptContainerView()
        let table = TranscriptTableView(frame: .zero, style: .plain)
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
        table.contentInset = UIEdgeInsets(top: bottomInset, left: 0, bottom: topInset, right: 0)
        table.register(TranscriptHostingCell.self, forCellReuseIdentifier: TranscriptHostingCell.reuse)
        table.dataSource = context.coordinator
        table.delegate = context.coordinator
        table.prefetchDataSource = context.coordinator
        container.install(table: table, topInset: topInset, bottomInset: bottomInset)
        context.coordinator.container = container
        container.onLayout = { [weak coordinator = context.coordinator] in
            coordinator?.containerDidLayout()
        }
        context.coordinator.attach(to: table)
        return container
    }

    func updateUIView(_ uiView: TranscriptContainerView, context: Context) {
        context.coordinator.parent = self
        context.coordinator.apply(rows: rows)
    }

    static func dismantleUIView(_ uiView: TranscriptContainerView, coordinator: TranscriptTableCoordinator) {
        coordinator.detach()
    }
}

/// The top-edge material stand-in for the chat header. It is masked to nothing at the foot, under
/// a light page-colour veil, without a bottom counterpart.
final class TranscriptEdgeStandIn: UIView {
    private let blur = UIVisualEffectView(effect: UIBlurEffect(style: .systemThinMaterial))
    private let blurHost = UIView()
    private let blurMask = CAGradientLayer()
    private let wash = CAGradientLayer()
    private var reduceToken: NSObjectProtocol?
    private var contrastToken: NSObjectProtocol?

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
        blurHost.isUserInteractionEnabled = false
        blurHost.backgroundColor = .clear
        blur.backgroundColor = .clear
        addSubview(blurHost)
        blurHost.addSubview(blur)
        // A real backdrop blur masked by a spatial fade: strongest under the status bar/Dynamic
        // Island, thinning smoothly through the floating header instead of ending in a painted
        // band. The material samples the live transcript underneath; the transcript itself is
        // never erased by a coloured gradient in the normal (transparent) path.
        blurMask.colors = [UIColor.black.cgColor, UIColor.black.cgColor,
                           UIColor.black.withAlphaComponent(0.45).cgColor, UIColor.clear.cgColor]
        blurMask.locations = [0, 0.42, 0.72, 1]
        blurHost.layer.mask = blurMask
        layer.addSublayer(wash)
        wash.locations = [0, 0.7, 1]
        updateColors()
        reduceToken = NotificationCenter.default.addObserver(
            forName: UIAccessibility.reduceTransparencyStatusDidChangeNotification,
            object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.updateColors() }
        }
        contrastToken = NotificationCenter.default.addObserver(
            forName: UIAccessibility.darkerSystemColorsStatusDidChangeNotification,
            object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.updateColors() }
        }
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    deinit {
        if let reduceToken { NotificationCenter.default.removeObserver(reduceToken) }
        if let contrastToken { NotificationCenter.default.removeObserver(contrastToken) }
    }

    private func updateColors() {
        // Reduce Transparency / Increase Contrast get an explicitly designed solid fallback.
        // Normal mode uses only the real blur so content visibly moves through the glass.
        let solid = UIAccessibility.isReduceTransparencyEnabled
            || UIAccessibility.isDarkerSystemColorsEnabled
        blur.isHidden = solid
        blurHost.layer.mask = solid ? nil : blurMask
        let page = UIColor(Tokens.canvas).resolvedColor(with: traitCollection)
        wash.isHidden = !solid
        wash.colors = [page.cgColor, page.withAlphaComponent(0.85).cgColor,
                       page.withAlphaComponent(0).cgColor]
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
        CATransaction.commit()
    }

    override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
        super.traitCollectionDidChange(previousTraitCollection)
        if traitCollection.userInterfaceStyle != previousTraitCollection?.userInterfaceStyle {
            updateColors()
        }
    }
}

/// The host around the flipped table, mirroring HQ's `edgeHost`: a still, unflipped scroll view
/// owns the table so the iOS 26 soft top edge effect can draw the glass fade behind the floating
/// header — a flipped table's own top edge sits at the screen's bottom, the wrong end.
final class TranscriptContainerView: UIView {
    let edgeHost = UIScrollView()
    let topEdgeElement = UIView()
    private let standIn = TranscriptEdgeStandIn()
    private(set) var table: TranscriptTableView?
    private var topContentInset: CGFloat = 0
    private var bottomContentInset: CGFloat = 0
    var onLayout: (() -> Void)?

    func install(table: TranscriptTableView, topInset: CGFloat, bottomInset: CGFloat) {
        self.table = table
        topContentInset = topInset
        bottomContentInset = bottomInset
        backgroundColor = .clear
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
        // HQ's iOS chat top: a soft blurred fade that stays whole behind the header and thins
        // through the glass controls to nothing at its foot. On iOS 26 the system's own top edge
        // is hidden in HQ's Native look (`updateMobileTopEdgeLook`) and this stand-in is the fade.
        addSubview(standIn)
        if #available(iOS 26.0, *) {
            table.topEdgeEffect.isHidden = true
            table.bottomEdgeEffect.isHidden = true
            edgeHost.topEdgeEffect.style = .soft
            edgeHost.topEdgeEffect.isHidden = true
            edgeHost.bottomEdgeEffect.isHidden = true
            let topEdge = UIScrollEdgeElementContainerInteraction()
            topEdge.scrollView = edgeHost
            topEdge.edge = .top
            topEdgeElement.addInteraction(topEdge)
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        edgeHost.frame = bounds
        table?.frame = edgeHost.bounds
        edgeHost.contentSize = bounds.size
        // The host now extends up behind the status bar, so both the fade and the visual top
        // content inset take the safe-area height the container itself sees.
        let safeTop = safeAreaInsets.top
        let safeBottom = safeAreaInsets.bottom
        if let table {
            var inset = table.contentInset
            let wantedTop = topContentInset + safeTop
            let wantedBottom = bottomContentInset + safeBottom
            if abs(inset.bottom - wantedTop) > 0.5 || abs(inset.top - wantedBottom) > 0.5 {
                inset.bottom = wantedTop
                inset.top = wantedBottom
                table.contentInset = inset
            }
        }
        topEdgeElement.frame = CGRect(x: 0, y: 0, width: bounds.width,
                                      height: min(safeTop, bounds.height))
        let headerBand = min(bounds.height, safeTop + 92)
        standIn.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)
        onLayout?()
    }
}

/// UITableView subclass with HQ's one touch rule: a drag starting on a control scrolls the chat.
final class TranscriptTableView: UITableView {
    override func touchesShouldCancel(in view: UIView) -> Bool { true }
}

/// Reports the row's true intrinsic height so an async card or expanded block can resize its
/// fixed-height cell. The row is vertically fixed-size, so the cell's proposed height never feeds
/// back into this value (no growth loop).
private struct TranscriptRowHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// Self-sizing cell: one host for any SwiftUI row view. The table is flipped, so the content
/// view is flipped back upright; the hosting configuration gives UIKit the height it reports.
final class TranscriptHostingCell: UITableViewCell {
    static let reuse = "TranscriptHostingCell"

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        contentView.backgroundColor = .clear
        selectionStyle = .none
        // UIHostingConfiguration insets its content by the cell's layout margins (8 pt top +
        // 8 pt bottom on a table cell) and defaults to a 44 pt minimum height; both made a
        // precomputed height disagree with the rendered content. Zero them so the cell height is
        // exactly the SwiftUI row's own intrinsic height (the row carries its .padding(.vertical, 8)).
        layoutMargins = .zero
        insetsLayoutMarginsFromSafeArea = false
        contentView.layoutMargins = .zero
        contentView.insetsLayoutMarginsFromSafeArea = false
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) has not been implemented") }

    func configure(_ row: TranscriptTableRow, onMeasuredHeight: ((CGFloat) -> Void)? = nil) {
        // The table is flipped; the hosted SwiftUI row carries the counter-flip. A sizing pass
        // uses the same content configuration but omits the preference observer.
        let fixed = row.view.fixedSize(horizontal: false, vertical: true)
        let measured: AnyView
        if let onMeasuredHeight {
            measured = AnyView(
                fixed.background(
                    GeometryReader { proxy in
                        Color.clear.preference(key: TranscriptRowHeightKey.self, value: proxy.size.height)
                    }
                )
                .onPreferenceChange(TranscriptRowHeightKey.self, perform: onMeasuredHeight)
            )
        } else {
            measured = AnyView(fixed)
        }
        contentConfiguration = UIHostingConfiguration {
            measured.scaleEffect(x: 1, y: -1)
        }
        .margins(.all, 0)
        .minSize(width: nil, height: 0)
        setNeedsLayout()
    }

    func fittingHeight(for row: TranscriptTableRow, width: CGFloat) -> CGFloat {
        configure(row)
        bounds = CGRect(x: 0, y: 0, width: width, height: 1)
        contentView.bounds = bounds
        setNeedsLayout()
        layoutIfNeeded()
        let fitting = systemLayoutSizeFitting(
            CGSize(width: width, height: UIView.layoutFittingCompressedSize.height),
            withHorizontalFittingPriority: .required,
            verticalFittingPriority: .fittingSizeLevel
        )
        return max(1, ceil(fitting.height))
    }
}

final class TranscriptTableCoordinator: NSObject, UITableViewDataSource, UITableViewDelegate,
    UITableViewDataSourcePrefetching, UIGestureRecognizerDelegate {
    var parent: TranscriptTableHost
    private weak var tableView: TranscriptTableView?
    weak var container: TranscriptContainerView?
    private var heightCache: [String: CGFloat] = [:]
    private var heightWidth: CGFloat = 0
    private var heightTraitKey = ""
    private var pendingHeights: [String: CGFloat] = [:]
    private lazy var sizingCell = TranscriptHostingCell(style: .default, reuseIdentifier: nil)
    private var rows: [TranscriptTableRow] = []
    private(set) var isAtBottomNow = true
    private var dragging = false
    private var wasFollowing = true
    private var edgeAttached = false
    private let edge = UIScreenEdgePanGestureRecognizer()
    private let tap = UITapGestureRecognizer()
    private weak var hostWindow: UIWindow?

    init(parent: TranscriptTableHost) {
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

    func attach(to table: TranscriptTableView) {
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

    // MARK: Rows & updates

    private func heightKey(_ row: TranscriptTableRow) -> String {
        "\(row.id)|\(row.layoutFingerprint ?? row.fingerprint)"
    }

    /// Measure rows with the same `UIHostingConfiguration` and UIKit fitting pass used by visible
    /// cells. A detached `UIHostingController.sizeThatFits` measures a different hierarchy and
    /// omitted the cell's environment/margins, producing short fixed rows and overlapping blocks.
    private func measureHeights(_ list: [TranscriptTableRow], in table: UITableView) {
        let width = table.bounds.width
        guard width > 10 else { return }
        let traitKey = "\(table.traitCollection.preferredContentSizeCategory.rawValue)|\(table.traitCollection.userInterfaceStyle.rawValue)|\(table.traitCollection.displayScale)"
        if abs(heightWidth - width) > 0.5 || heightTraitKey != traitKey {
            heightCache.removeAll(keepingCapacity: true)
            heightWidth = width
            heightTraitKey = traitKey
        }
        sizingCell.overrideUserInterfaceStyle = table.overrideUserInterfaceStyle
        var fresh: [String: CGFloat] = [:]
        fresh.reserveCapacity(list.count)
        for row in list {
            let key = heightKey(row)
            if let hit = heightCache[key] {
                fresh[key] = hit
                continue
            }
            fresh[key] = max(1, sizingCell.fittingHeight(for: row, width: width))
        }
        heightCache = fresh
    }

    /// A hosted row reports its true intrinsic height after a card arrives or a block expands.
    /// While a drag or deceleration is running the update is queued so the scroll is never touched
    /// mid-flight; afterwards the fixed cell height changes in place, holding the reading anchor.
    private func noteRenderedHeight(_ height: CGFloat, rowID: String, fingerprint: String) {
        let measured = max(1, ceil(height))
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            guard let index = self.rows.firstIndex(where: { $0.id == rowID && $0.fingerprint == fingerprint })
            else { return }
            let key = self.heightKey(self.rows[index])
            // The latest measurement supersedes a queued resize even when it matches the cache.
            self.pendingHeights.removeValue(forKey: key)
            guard abs((self.heightCache[key] ?? 0) - measured) > 1 else { return }
            if let table = self.tableView, table.isTracking || table.isDragging || table.isDecelerating {
                self.pendingHeights[key] = measured
                return
            }
            self.applyHeight(measured, key: key, index: index)
        }
    }

    private func applyHeight(_ measured: CGFloat, key: String, index: Int) {
        guard let table = tableView, index < rows.count, heightKey(rows[index]) == key else { return }
        let anchor = captureAnchor()
        heightCache[key] = measured
        UIView.performWithoutAnimation {
            table.beginUpdates()
            table.endUpdates()
        }
        restore(anchor)
    }

    private func flushPendingHeights() {
        guard !pendingHeights.isEmpty, let table = tableView,
              !table.isTracking, !table.isDragging, !table.isDecelerating else { return }
        let pending = pendingHeights
        pendingHeights.removeAll(keepingCapacity: true)
        for (key, height) in pending {
            guard let index = rows.firstIndex(where: { heightKey($0) == key }) else { continue }
            heightCache[key] = height
            _ = index
        }
        let anchor = captureAnchor()
        UIView.performWithoutAnimation {
            table.beginUpdates()
            table.endUpdates()
        }
        restore(anchor)
    }

    func tableView(_ tableView: UITableView, heightForRowAt indexPath: IndexPath) -> CGFloat {
        guard indexPath.row < rows.count else { return 0 }
        return heightCache[heightKey(rows[indexPath.row])] ?? 0
    }

    /// The representable can receive its first SwiftUI update before UIKit gives the table a
    /// nonzero width. Re-measure once the real container size exists; never substitute screen
    /// width for a split pane and cache short rows against it.
    func containerDidLayout() {
        guard let table = tableView, table.bounds.width > 10 else { return }
        let traitKey = "\(table.traitCollection.preferredContentSizeCategory.rawValue)|\(table.traitCollection.userInterfaceStyle.rawValue)|\(table.traitCollection.displayScale)"
        guard abs(heightWidth - table.bounds.width) > 0.5 || heightTraitKey != traitKey else { return }
        let anchor = captureAnchor()
        measureHeights(rows, in: table)
        guard !rows.isEmpty else { return }
        UIView.performWithoutAnimation {
            table.reloadData()
            table.layoutIfNeeded()
        }
        restore(anchor)
    }

    func apply(rows newRows: [TranscriptTableRow]) {
        guard let table = tableView else { return }
        measureHeights(newRows, in: table)
        attachWindowGestureIfNeeded()
        let safeTop = container?.safeAreaInsets.top ?? table.safeAreaInsets.top
        let safeBottom = container?.safeAreaInsets.bottom ?? table.safeAreaInsets.bottom
        let newBottomInset = parent.bottomInset + safeBottom
        let newTopInset = parent.topInset + safeTop
        let insetsChanged = abs(table.contentInset.top - newBottomInset) > 0.5
            || abs(table.contentInset.bottom - newTopInset) > 0.5
        if insetsChanged {
            let wasAtBottom = isAtBottomNow || parent.followsStream
            table.contentInset = UIEdgeInsets(top: newBottomInset, left: 0, bottom: newTopInset, right: 0)
            table.verticalScrollIndicatorInsets = UIEdgeInsets(top: newBottomInset, left: 0, bottom: newTopInset, right: 0)
            if wasAtBottom { scrollToBottom(animated: false) }
        }
        let old = rows
        let oldIDs = old.map(\.id)
        let newIDs = newRows.map(\.id)
        if oldIDs == newIDs {
            let changed = zip(old, newRows).enumerated().compactMap { index, pair in
                pair.0.fingerprint == pair.1.fingerprint ? nil : IndexPath(row: index, section: 0)
            }
            rows = newRows
            guard !changed.isEmpty else { return }
            let anchor = captureAnchor()
            UIView.performWithoutAnimation {
                table.reloadRows(at: changed, with: .none)
                table.layoutIfNeeded()
            }
            restore(anchor)
            return
        }
        if old.isEmpty {
            rows = newRows
            table.reloadData()
            table.layoutIfNeeded()
            scrollToBottom(animated: false)
            syncAtBottom()
            return
        }
        let anchor = captureAnchor()
        let oldSet = Set(oldIDs)
        let newSet = Set(newIDs)
        let oldCommon = oldIDs.filter { newSet.contains($0) }
        let newCommon = newIDs.filter { oldSet.contains($0) }
        rows = newRows
        guard oldCommon == newCommon else {
            UIView.performWithoutAnimation {
                table.reloadData()
                table.layoutIfNeeded()
            }
            restore(anchor)
            return
        }
        let deletes = oldIDs.enumerated().filter { !newSet.contains($0.element) }
            .map { IndexPath(row: $0.offset, section: 0) }
        let inserts = newIDs.enumerated().filter { !oldSet.contains($0.element) }
            .map { IndexPath(row: $0.offset, section: 0) }
        var oldIndexByID: [String: Int] = [:]
        for (index, id) in oldIDs.enumerated() { oldIndexByID[id] = index }
        let reloads = newRows.enumerated().compactMap { index, row -> IndexPath? in
            guard let oldIndex = oldIndexByID[row.id], oldIndex < old.count,
                  old[oldIndex].fingerprint != row.fingerprint else { return nil }
            return IndexPath(row: index, section: 0)
        }
        UIView.performWithoutAnimation {
            table.performBatchUpdates({
                if !deletes.isEmpty { table.deleteRows(at: deletes, with: .none) }
                if !inserts.isEmpty { table.insertRows(at: inserts, with: .none) }
                if !reloads.isEmpty { table.reloadRows(at: reloads, with: .none) }
            }, completion: { _ in
                table.layoutIfNeeded()
                self.restore(anchor)
            })
        }
    }

    private enum Anchor {
        case bottom
        case row(id: String, index: Int, top: CGFloat, fallbacks: [(String, Int, CGFloat)])
    }

    private func captureAnchor() -> Anchor {
        guard let table = tableView else { return .bottom }
        if parent.followsStream || rows.isEmpty { return .bottom }
        var visible = table.indexPathsForVisibleRows ?? []
        if visible.isEmpty {
            table.layoutIfNeeded()
            visible = table.indexPathsForVisibleRows ?? []
        }
        guard let topIndex = visible.map(\.row).max(), topIndex < rows.count else { return .bottom }
        let rect = table.rectForRow(at: IndexPath(row: topIndex, section: 0))
        let fallbacks = visible.filter { $0.row != topIndex && $0.row < rows.count }
            .sorted { $0.row > $1.row }.prefix(8).map { ip -> (String, Int, CGFloat) in
                (rows[ip.row].id, ip.row, table.rectForRow(at: ip).maxY - table.contentOffset.y)
            }
        return .row(id: rows[topIndex].id, index: topIndex,
                    top: rect.maxY - table.contentOffset.y, fallbacks: Array(fallbacks))
    }

    private func restore(_ anchor: Anchor) {
        guard let table = tableView else { return }
        if case .bottom = anchor {
            if parent.followsStream { scrollToBottom(animated: false) }
            return
        }
        guard case .row(let id, let guess, let top, let fallbacks) = anchor else { return }
        var found: (Int, CGFloat)?
        for ref in [(id, guess, top)] + fallbacks {
            if let index = findRow(ref.0, near: ref.1) {
                found = (index, ref.2)
                break
            }
        }
        guard let (index, heldTop) = found else {
            if parent.followsStream { scrollToBottom(animated: false) }
            syncAtBottom()
            return
        }
        let rect = table.rectForRow(at: IndexPath(row: index, section: 0))
        let minOffset = -table.contentInset.top
        let maxOffset = max(minOffset, table.contentSize.height + table.contentInset.bottom - table.bounds.height)
        table.contentOffset.y = min(maxOffset, max(minOffset, rect.maxY - heldTop))
        if parent.followsStream && !isAtBottomNow { parent.followsStream = false }
        syncAtBottom()
    }

    private func findRow(_ id: String, near guess: Int) -> Int? {
        guard !rows.isEmpty else { return nil }
        let start = min(max(0, guess), rows.count - 1)
        for delta in 0..<rows.count {
            let a = start + delta
            let b = start - delta
            if a < rows.count, rows[a].id == id { return a }
            if b >= 0, rows[b].id == id { return b }
            if a >= rows.count && b < 0 { break }
        }
        return nil
    }

    private func rowIndex(containing id: String) -> Int? {
        if let exact = rows.firstIndex(where: { $0.id == id }) { return exact }
        return rows.firstIndex(where: { $0.anchorIDs.contains(id) })
    }

    func scrollToBottom(animated: Bool) {
        guard let table = tableView else { return }
        let target = CGPoint(x: 0, y: -table.contentInset.top)
        if animated { table.setContentOffset(target, animated: true) }
        else { table.setContentOffset(target, animated: false) }
        syncAtBottom()
    }

    func scrollTo(id: String, anchor: TranscriptTableAnchor, animated: Bool) {
        guard let table = tableView, let index = rowIndex(containing: id) else { return }
        let indexPath = IndexPath(row: index, section: 0)
        table.layoutIfNeeded()
        let rect = table.rectForRow(at: indexPath)
        let minOffset = -table.contentInset.top
        let maxOffset = max(minOffset, table.contentSize.height + table.contentInset.bottom - table.bounds.height)
        let desired: CGFloat
        switch anchor {
        case .top: desired = rect.maxY - parent.topInset - 8
        case .center: desired = rect.midY - table.bounds.height / 2
        case .bottom: desired = rect.minY - table.bounds.height + parent.bottomInset + 8
        }
        let offset = CGPoint(x: 0, y: min(maxOffset, max(minOffset, desired)))
        table.setContentOffset(offset, animated: animated)
    }

    // MARK: Table data source

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { rows.count }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: TranscriptHostingCell.reuse, for: indexPath)
        guard let hosting = cell as? TranscriptHostingCell, indexPath.row < rows.count else { return cell }
        let row = rows[indexPath.row]
        hosting.configure(row) { [weak self] height in
            self?.noteRenderedHeight(height, rowID: row.id, fingerprint: row.fingerprint)
        }
        return hosting
    }

    func tableView(_ tableView: UITableView, prefetchRowsAt indexPaths: [IndexPath]) {}

    // MARK: Scrolling

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        dragging = true
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        let nowBottom = scrollView.contentOffset.y <= -scrollView.contentInset.top + 2
        if nowBottom != isAtBottomNow { isAtBottomNow = nowBottom }
        if scrollView.isTracking || scrollView.isDragging || scrollView.isDecelerating {
            let following = nowBottom
            if following != parent.followsStream { parent.followsStream = following }
            if nowBottom != parent.atBottom { parent.atBottom = nowBottom }
        }
    }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        dragging = false
        if !decelerate { syncAtBottom(); flushPendingHeights() }
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        syncAtBottom()
        flushPendingHeights()
    }

    private func syncAtBottom() {
        guard let table = tableView else { return }
        let nowBottom = table.contentOffset.y <= -table.contentInset.top + 2
        if nowBottom != isAtBottomNow { isAtBottomNow = nowBottom }
        if nowBottom != parent.atBottom { parent.atBottom = nowBottom }
        if !dragging, nowBottom != parent.followsStream { parent.followsStream = nowBottom }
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
