import SwiftUI
import UIKit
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

/// A native upright table, with fixed measured heights and one real hosted header container.
/// The scroll view and its interactive header share a UIKit hierarchy so iOS can render the
/// native soft scroll-edge effect directly, without frame capture or transparency masking.
struct ChatTranscriptHost: UIViewControllerRepresentable {
    let rows: [ChatTableRow]
    let controller: ChatTranscriptController
    @Binding var followsStream: Bool
    @Binding var atBottom: Bool
    let bottomInset: CGFloat
    let topInset: CGFloat
    let header: AnyView
    let headerLayoutKey: String
    let onEdgeSwipe: () -> Void
    let onTap: (CGPoint) -> Void

    func makeCoordinator() -> ChatTranscriptCoordinator {
        let coordinator = ChatTranscriptCoordinator(parent: self)
        controller.coordinator = coordinator
        return coordinator
    }

    func makeUIViewController(context: Context) -> ChatTranscriptContainerController {
        let container = ChatTranscriptContainerController(header: header, layoutKey: headerLayoutKey)
        let table = ChatTranscriptTableView(frame: .zero, style: .plain)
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
        container.loadViewIfNeeded()
        container.transcript.install(table: table, header: container.headerHost.view)
        container.transcript.onLayout = { [weak coordinator = context.coordinator] in
            coordinator?.containerDidLayout()
        }
        context.coordinator.attach(to: table, container: container.transcript)
        return container
    }

    func updateUIViewController(_ uiViewController: ChatTranscriptContainerController, context: Context) {
        context.coordinator.parent = self
        uiViewController.updateHeader(header, layoutKey: headerLayoutKey)
        context.coordinator.apply(rows: rows)
    }

    static func dismantleUIViewController(_ uiViewController: ChatTranscriptContainerController,
                                           coordinator: ChatTranscriptCoordinator) {
        coordinator.detach()
    }
}

/// A true child controller manages the SwiftUI header lifecycle and environment. Its view contains
/// the actual Back, bot title, Find, actions and optional unread/search controls (not a marker).
final class ChatTranscriptContainerController: UIViewController {
    let transcript = ChatTranscriptContainerView()
    let headerHost: UIHostingController<AnyView>

    private var headerLayoutKey: String

    init(header: AnyView, layoutKey: String) {
        headerLayoutKey = layoutKey
        headerHost = UIHostingController(rootView: header)
        super.init(nibName: nil, bundle: nil)
        headerHost.safeAreaRegions = []
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func loadView() {
        view = transcript
        addChild(headerHost)
        headerHost.view.backgroundColor = .clear
        transcript.headerContainer.addSubview(headerHost.view)
        headerHost.didMove(toParent: self)
        transcript.measureHeader = { [weak self] width in
            guard let self else { return 48 }
            return ceil(self.headerHost.sizeThatFits(in: CGSize(width: width, height: 500)).height)
        }
    }

    func updateHeader(_ header: AnyView, layoutKey: String) {
        headerHost.rootView = header
        if headerLayoutKey != layoutKey {
            headerLayoutKey = layoutKey
            transcript.invalidateHeaderMeasurement()
        }
    }
}

/// Full-viewport upright scroll view and real interactive header above it. Use public UIKit
/// soft edge effects on iOS 26+, leaving the old material only as an earlier-OS fallback.
final class ChatTranscriptContainerView: UIView {
    let headerContainer = ChatHeaderContainer()
    private let standIn = TranscriptEdgeStandIn()
    private(set) var table: ChatTranscriptTableView?
    private weak var headerView: UIView?
    var measureHeader: ((CGFloat) -> CGFloat)?
    var onLayout: (() -> Void)?
    private var needsHeaderMeasurement = true
    private var lastSize: CGSize = .zero
    private var lastSafeInsets: UIEdgeInsets = .zero
    private(set) var headerContentHeight: CGFloat = 48
    var physicalSafeTop: CGFloat { max(safeAreaInsets.top, window?.safeAreaInsets.top ?? 0) }
    var physicalSafeBottom: CGFloat { max(safeAreaInsets.bottom, window?.safeAreaInsets.bottom ?? 0) }

    func install(table: ChatTranscriptTableView, header: UIView) {
        self.table = table
        headerView = header
        backgroundColor = .clear
        clipsToBounds = false
        addSubview(table)
        addSubview(standIn)
        addSubview(headerContainer)
        headerContainer.backgroundColor = .clear
        if #available(iOS 26.0, *) {
            standIn.isHidden = true
            table.topEdgeEffect.style = .soft
            table.topEdgeEffect.isHidden = false
            table.bottomEdgeEffect.isHidden = true
            let interaction = UIScrollEdgeElementContainerInteraction()
            interaction.scrollView = table
            interaction.edge = .top
            headerContainer.addInteraction(interaction)
        } else {
            standIn.isHidden = false
        }
    }

    func invalidateHeaderMeasurement() {
        needsHeaderMeasurement = true
        setNeedsLayout()
    }

    override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        setNeedsLayout()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        table?.frame = bounds
        let safeTop = physicalSafeTop
        let safeBottom = physicalSafeBottom
        let oldHeight = headerContentHeight
        if bounds.width > 1, let measureHeader,
           needsHeaderMeasurement || bounds.size != lastSize || safeTop != lastSafeInsets.top {
            needsHeaderMeasurement = false
            let measured = min(max(44, measureHeader(bounds.width)), max(44, bounds.height - safeTop))
            if abs(measured - oldHeight) > 0.5 { headerContentHeight = measured }
        }
        headerContainer.frame = CGRect(x: 0, y: 0, width: bounds.width,
                                       height: min(bounds.height, safeTop + headerContentHeight))
        headerView?.frame = CGRect(x: 0, y: safeTop, width: bounds.width, height: headerContentHeight)
        let headerBand = min(bounds.height,
                             ChatChromeGeometry.headerBackdropHeight(safeTop: safeTop,
                                                                     headerHeight: headerContentHeight))
        standIn.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)
        let insets = UIEdgeInsets(top: safeTop, left: 0, bottom: safeBottom, right: 0)
        if bounds.size != lastSize || insets != lastSafeInsets
            || abs(headerContentHeight - oldHeight) > 0.5 {
            lastSize = bounds.size
            lastSafeInsets = insets
            onLayout?()
        }
    }
}

/// The status area itself is transparent to touches; only the mounted controls are interactive.
final class ChatHeaderContainer: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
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
            // A cell that intersects the status area or home indicator otherwise inherits
            // window safe-area insets into SwiftUI, shifting/shrinking the premeasured row
            // and clipping the bubble at the fixed row height. Rows are full-viewport
            // coordinates owned by the table, so their host must see zero safe-area regions.
            controller.safeAreaRegions = []
            controller.view.backgroundColor = .clear
            controller.view.clipsToBounds = true
            controller.view.insetsLayoutMarginsFromSafeArea = false
            controller.view.preservesSuperviewLayoutMargins = false
            controller.view.directionalLayoutMargins = .zero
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

/// The row content is upright, matching the physical table coordinates.
struct ChatCellRoot: View {
    let view: AnyView

    var body: some View {
        view
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

final class ChatTranscriptCoordinator: NSObject, UITableViewDataSource, UITableViewDelegate,
    UITableViewDataSourcePrefetching, UIGestureRecognizerDelegate {
    var parent: ChatTranscriptHost
    private weak var tableView: ChatTranscriptTableView?
    private weak var container: ChatTranscriptContainerView?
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

    func attach(to table: ChatTranscriptTableView, container: ChatTranscriptContainerView) {
        tableView = table
        self.container = container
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
        guard let table = tableView, let container else { return (0, 0) }
        let bottom = parent.bottomInset + container.physicalSafeBottom
        let header = container.physicalSafeTop + container.headerContentHeight + parent.topInset
        let total = rows.reduce(CGFloat.zero) { $0 + (heightTable[$1.id] ?? $1.height) }
        let top = ChatUprightGeometry.topInset(header: header, bottom: bottom,
                                               contentHeight: total, viewportHeight: table.bounds.height)
        return (top, bottom)
    }

    private func endOffset(_ table: UIScrollView) -> CGFloat {
        ChatUprightGeometry.endOffset(contentHeight: table.contentSize.height,
                                       viewportHeight: table.bounds.height,
                                       topInset: table.contentInset.top,
                                       bottomInset: table.contentInset.bottom)
    }

    /// Existing anchor and follower policies operate in newest-first coordinates. Reflection maps
    /// the upright native viewport to that tested coordinate space and back.
    private func reflectedOffset(_ offset: CGFloat, table: UIScrollView,
                                   contentHeight: CGFloat? = nil) -> CGFloat {
        ChatUprightGeometry.reflectedOffset(offset,
                                            contentHeight: contentHeight ?? table.contentSize.height,
                                            viewportHeight: table.bounds.height)
    }

    func containerDidLayout() {
        guard let table = tableView else { return }
        applyInsetsIfNeeded()
        table.layoutIfNeeded()
    }

    private func applyInsetsIfNeeded(keepEnd: Bool? = nil) {
        guard let table = tableView, !applyingInset else { return }
        let insets = effectiveInsets()
        let currentTop = table.contentInset.top
        let currentBottom = table.contentInset.bottom
        guard abs(currentTop - insets.top) > 0.5 || abs(currentBottom - insets.bottom) > 0.5 else {
            return
        }
        applyingInset = true
        defer { applyingInset = false }
        let wasAtEnd = keepEnd ?? (isAtBottomNow || parent.followsStream)
        table.contentInset = UIEdgeInsets(top: insets.top, left: 0, bottom: insets.bottom, right: 0)
        table.verticalScrollIndicatorInsets = UIEdgeInsets(top: insets.top, left: 0,
                                                          bottom: insets.bottom, right: 0)
        if wasAtEnd && !rows.isEmpty {
            table.layoutIfNeeded()
            table.setContentOffset(CGPoint(x: 0, y: endOffset(table)), animated: false)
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
        // The row already supplies its measured height; if a fingerprint accidentally stays
        // stable, the committed UITableView height must still match the view's new geometry.
        for row in list { _ = heightTable.updateHeight(rowID: row.id, to: row.height) }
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
            applyInsetsIfNeeded(keepEnd: true)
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
        applyInsetsIfNeeded(keepEnd: false)
        follower.setFollowsEnd(true)
        let reflected = reflectedOffset(table.contentOffset.y, table: table)
        let decision = follower.contentChanged(contentHeight: contentHeight,
                                               contentOffset: reflected,
                                               topInset: table.contentInset.bottom,
                                               userInteracting: false)
        switch decision {
        case .carry(let offset, _), .follow(let offset):
            let target = reflectedOffset(offset, table: table)
            if abs(table.contentOffset.y - target) > 0.5 {
                table.setContentOffset(CGPoint(x: 0, y: target), animated: false)
            }
        case .none, .hold:
            // A same-height update or viewport resize can still have moved the native end.
            let target = endOffset(table)
            if abs(table.contentOffset.y - target) > 0.5 {
                table.setContentOffset(CGPoint(x: 0, y: target), animated: false)
            }
        }
        follower.followLanded(at: contentHeight)
        syncAtBottom()
        _ = growth
    }

    // MARK: Anchors

    private func currentHeights() -> [ChatRowHeight] {
        rows.reversed().map { ChatRowHeight(id: $0.id, height: heightTable[$0.id] ?? $0.height) }
    }

    private func captureAnchor() -> ChatAnchor? {
        guard let table = tableView, !rows.isEmpty else { return nil }
        var visible = table.indexPathsForVisibleRows ?? []
        if visible.isEmpty {
            table.layoutIfNeeded()
            visible = table.indexPathsForVisibleRows ?? []
        }
        let header = (container?.physicalSafeTop ?? 0) + (container?.headerContentHeight ?? 48)
        let top = table.contentOffset.y + header
        let bottom = table.contentOffset.y + table.bounds.height - table.contentInset.bottom
        let all = visible.map(\.row).sorted().filter { $0 >= 0 && $0 < rows.count }
        let unobscured = all.filter { index in
            let rect = table.rectForRow(at: IndexPath(row: index, section: 0))
            return rect.maxY > top && rect.minY < bottom
        }
        let ordered = unobscured.isEmpty ? all : unobscured + all.filter { !unobscured.contains($0) }
        guard !ordered.isEmpty else { return nil }
        let visibleIDs = ordered.map { rows[$0].id }
        let heights = currentHeights()
        let offset = reflectedOffset(table.contentOffset.y, table: table,
                                     contentHeight: ChatTranscriptAnchorKeeper.contentHeight(heights))
        return ChatTranscriptAnchorKeeper.capture(rows: heights,
                                                  visibleRowIDs: visibleIDs,
                                                  contentOffsetY: offset)
    }

    private func restore(_ anchor: ChatAnchor?) {
        guard let table = tableView else { return }
        applyInsetsIfNeeded(keepEnd: false)
        guard let anchor else { return }
        let heights = currentHeights()
        guard let reflected = ChatTranscriptAnchorKeeper.restore(
            anchor,
            rows: heights,
            topInset: table.contentInset.bottom,
            bottomInset: table.contentInset.top,
            viewportHeight: table.bounds.height
        ) else {
            if parent.followsStream { scrollToBottom(animated: false) }
            syncAtBottom()
            return
        }
        let target = reflectedOffset(reflected, table: table,
                                     contentHeight: ChatTranscriptAnchorKeeper.contentHeight(heights))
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
        let target = CGPoint(x: 0, y: endOffset(table))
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
        let maxOffset = endOffset(table)
        let desired: CGFloat
        let header = (container?.physicalSafeTop ?? 0) + (container?.headerContentHeight ?? 48)
        switch anchor {
        case .top: desired = rect.minY - header - parent.topInset
        case .center:
            let focusY = rect.minY + (memberCenterFromTop ?? rect.height / 2)
            desired = focusY - table.bounds.height / 2
        case .bottom: desired = rect.maxY - table.bounds.height + table.contentInset.bottom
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
        let nowBottom = scrollView.contentOffset.y >= endOffset(scrollView) - 6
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
        let nowBottom = table.contentOffset.y >= endOffset(table) - 6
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
