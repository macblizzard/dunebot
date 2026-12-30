import Foundation

/// A row's stable identity and its already-measured fixed height.
public struct ChatRowHeight: Equatable, Sendable {
    public let id: String
    public let height: CGFloat

    public init(id: String, height: CGFloat) {
        self.id = id
        self.height = height
    }
}

/// One fallback row to try when the primary anchor disappears in a diff.
public struct ChatAnchorFallback: Equatable, Sendable {
    public let rowID: String
    public let index: Int
    /// The row's trailing edge minus the viewport's leading offset at capture time.
    public let edgeDelta: CGFloat

    public init(rowID: String, index: Int, edgeDelta: CGFloat) {
        self.rowID = rowID
        self.index = index
        self.edgeDelta = edgeDelta
    }
}

/// A reader's place in the transcript, pinned to a row rather than to a raw offset.
public struct ChatAnchor: Equatable, Sendable {
    public let rowID: String
    public let index: Int
    public let edgeDelta: CGFloat
    public let fallbacks: [ChatAnchorFallback]

    public init(rowID: String,
                index: Int,
                edgeDelta: CGFloat,
                fallbacks: [ChatAnchorFallback] = []) {
        self.rowID = rowID
        self.index = index
        self.edgeDelta = edgeDelta
        self.fallbacks = fallbacks
    }
}

/// Captures and restores the reading anchor across row diffs, prepends and height changes.
///
/// Rows are in the flipped table's display order: row 0 is the newest row at the visual bottom,
/// higher indices are older rows above it. Each row occupies a contiguous span from its
/// predecessor's trailing edge.
public enum ChatTranscriptAnchorKeeper {
    /// The top edge of each row in content coordinates.
    public static func rowOrigins(_ rows: [ChatRowHeight]) -> [CGFloat] {
        var origins: [CGFloat] = []
        origins.reserveCapacity(rows.count)
        var y: CGFloat = 0
        for row in rows {
            origins.append(y)
            y += max(0, row.height)
        }
        return origins
    }

    public static func contentHeight(_ rows: [ChatRowHeight]) -> CGFloat {
        rows.reduce(0) { $0 + max(0, $1.height) }
    }

    /// Capture the topmost visible row and a few fallbacks from the visible rows.
    public static func capture(rows: [ChatRowHeight],
                               visibleRowIDs: [String],
                               contentOffsetY: CGFloat) -> ChatAnchor? {
        guard !rows.isEmpty, !visibleRowIDs.isEmpty else { return nil }
        var indexByID: [String: Int] = [:]
        for (index, row) in rows.enumerated() { indexByID[row.id] = index }
        let origins = rowOrigins(rows)

        guard let primaryID = visibleRowIDs.first(where: { indexByID[$0] != nil }),
              let primaryIndex = indexByID[primaryID] else { return nil }
        let primaryMaxY = origins[primaryIndex] + max(0, rows[primaryIndex].height)
        let primaryDelta = primaryMaxY - contentOffsetY

        let fallbacks: [ChatAnchorFallback] = visibleRowIDs.compactMap { id in
            guard id != primaryID, let index = indexByID[id] else { return nil }
            let maxY = origins[index] + max(0, rows[index].height)
            return ChatAnchorFallback(rowID: id, index: index, edgeDelta: maxY - contentOffsetY)
        }
        return ChatAnchor(rowID: primaryID,
                          index: primaryIndex,
                          edgeDelta: primaryDelta,
                          fallbacks: fallbacks)
    }

    /// Rebuild the content offset that puts the anchor row back where the reader saw it.
    public static func restore(_ anchor: ChatAnchor?,
                               rows: [ChatRowHeight],
                               topInset: CGFloat,
                               bottomInset: CGFloat,
                               viewportHeight: CGFloat) -> CGFloat? {
        guard let anchor, !rows.isEmpty else { return nil }
        let origins = rowOrigins(rows)
        var indexByID: [String: Int] = [:]
        for (index, row) in rows.enumerated() { indexByID[row.id] = index }

        var found: (index: Int, delta: CGFloat)?
        if let index = indexByID[anchor.rowID] {
            found = (index, anchor.edgeDelta)
        } else {
            for fallback in anchor.fallbacks {
                if let index = indexByID[fallback.rowID] {
                    found = (index, fallback.edgeDelta)
                    break
                }
            }
        }
        guard let found else { return nil }
        let maxY = origins[found.index] + max(0, rows[found.index].height)
        let raw = maxY - found.delta
        let total = contentHeight(rows)
        let minOffset = -max(0, topInset)
        let maxOffset = max(minOffset, total + max(0, bottomInset) - max(0, viewportHeight))
        return min(maxOffset, max(minOffset, raw))
    }

    /// A row changed height in place: keep the reader's anchored row on screen.
    public static func offset(afterGrowing rowID: String,
                              to newHeight: CGFloat,
                              oldRows: [ChatRowHeight],
                              newRows: [ChatRowHeight],
                              visibleRowIDs: [String],
                              contentOffsetY: CGFloat,
                              topInset: CGFloat,
                              bottomInset: CGFloat,
                              viewportHeight: CGFloat) -> CGFloat? {
        let anchor = capture(rows: oldRows,
                             visibleRowIDs: visibleRowIDs,
                             contentOffsetY: contentOffsetY)
        if let anchor,
           let restored = restore(anchor,
                                  rows: newRows,
                                  topInset: topInset,
                                  bottomInset: bottomInset,
                                  viewportHeight: viewportHeight) {
            return restored
        }
        let origins = rowOrigins(newRows)
        guard let index = newRows.firstIndex(where: { $0.id == rowID }) else { return nil }
        let maxY = origins[index] + max(0, newRows[index].height)
        return maxY - newHeight - contentOffsetY
    }
}

/// What changed between two row-id lists.
public enum ChatRowDiff: Equatable, Sendable {
    case unchanged
    case prepended(count: Int)
    case appended(count: Int)
    case replaced

    public static func detect(old: [String], new: [String]) -> ChatRowDiff {
        if old == new { return .unchanged }
        guard !old.isEmpty, new.count > old.count else { return .replaced }
        let added = new.count - old.count
        if Array(new.prefix(old.count)) == old { return .appended(count: added) }
        if Array(new.suffix(old.count)) == old { return .prepended(count: added) }
        return .replaced
    }
}

/// A measured row body plus the layout fingerprint that decides when its height cache is stale.
public struct ChatMeasuredRow: Equatable, Sendable {
    public let id: String
    public let layoutFingerprint: String
    public let height: CGFloat

    public init(id: String, layoutFingerprint: String, height: CGFloat) {
        self.id = id
        self.layoutFingerprint = layoutFingerprint
        self.height = max(0, height)
    }
}

/// The fixed-height cache the table reads in `heightForRowAt`.
///
/// Only a layout fingerprint change invalidates a cached height: visual-only changes (selection,
/// activity, highlight) leave the geometry untouched.
public struct ChatFixedHeightTable: Equatable, Sendable {
    private struct Entry: Equatable, Sendable {
        var fingerprint: String
        var height: CGFloat
    }

    private var entries: [String: Entry] = [:]
    private var order: [String] = []

    public init() {}

    public subscript(id: String) -> CGFloat? {
        entries[id]?.height
    }

    public var count: Int { entries.count }

    public mutating func replaceAll(_ rows: [ChatMeasuredRow]) {
        var fresh: [String: Entry] = [:]
        fresh.reserveCapacity(rows.count)
        var ids: [String] = []
        ids.reserveCapacity(rows.count)
        for row in rows {
            fresh[row.id] = Entry(fingerprint: row.layoutFingerprint, height: row.height)
            ids.append(row.id)
        }
        entries = fresh
        order = ids
    }

    /// Ensure every row has a height, measuring only rows whose layout changed.
    public mutating func ensure(_ rows: [ChatMeasuredRow],
                                measure: (ChatMeasuredRow) -> CGFloat) -> Bool {
        var changed = false
        var live = Set<String>()
        var freshOrder: [String] = []
        freshOrder.reserveCapacity(rows.count)
        for row in rows {
            live.insert(row.id)
            freshOrder.append(row.id)
            if let hit = entries[row.id], hit.fingerprint == row.layoutFingerprint {
                continue
            }
            let height = max(0, measure(row))
            entries[row.id] = Entry(fingerprint: row.layoutFingerprint, height: height)
            changed = true
        }
        for id in entries.keys where !live.contains(id) {
            entries.removeValue(forKey: id)
            changed = true
        }
        if order != freshOrder { order = freshOrder }
        return changed
    }

    public var heights: [ChatRowHeight] {
        order.compactMap { id in
            entries[id].map { ChatRowHeight(id: id, height: $0.height) }
        }
    }

    /// Record a single row's card growth. Returns true when the height actually changed.
    @discardableResult
    public mutating func updateHeight(rowID: String, to height: CGFloat) -> Bool {
        guard var entry = entries[rowID] else { return false }
        let clamped = max(0, height)
        guard abs(entry.height - clamped) > 0.5 else { return false }
        entry.height = clamped
        entries[rowID] = entry
        return true
    }
}

/// What the controller should do after the content height changed while a reply streams.
public enum ChatFollowDecision: Equatable, Sendable {
    case none
    /// The table is already at the live end: carry the growth in place without restarting a glide
    /// or issuing a new animated scroll.
    case carry(offset: CGFloat, growth: CGFloat)
    /// The end is off-screen while follow intent is active: one coalesced scroll to the end.
    case follow(offset: CGFloat)
    /// Leave the reader where they are.
    case hold(offset: CGFloat)
}

/// Streaming follow policy: intent, coalescing and growth carried at the live end.
public struct ChatStreamingFollower: Equatable, Sendable {
    public private(set) var followsEnd: Bool
    public private(set) var lastContentHeight: CGFloat?
    public private(set) var followInFlight: Bool
    private var catchUpOwed: Bool

    public init(followsEnd: Bool = true) {
        self.followsEnd = followsEnd
        self.lastContentHeight = nil
        self.followInFlight = false
        self.catchUpOwed = false
    }

    /// The reader dragged or tapped the jump control.
    public mutating func setFollowsEnd(_ follows: Bool) {
        followsEnd = follows
        if follows { catchUpOwed = true }
        if !follows { followInFlight = false; catchUpOwed = false }
    }

    /// A user scroll settled at (or away from) the bottom.
    public mutating func userScrolled(atBottom: Bool) {
        followsEnd = atBottom
        if atBottom { catchUpOwed = true } else { catchUpOwed = false }
    }

    /// The table finished an animated or programmatic follow and landed.
    public mutating func followLanded(at contentHeight: CGFloat) {
        followInFlight = false
        lastContentHeight = contentHeight
        if catchUpOwed && followsEnd {
            catchUpOwed = false
        }
    }

    /// Content changed. `contentOffset` is the live table offset and `topInset` the flipped top
    /// content inset; the live end is `-topInset`.
    public mutating func contentChanged(contentHeight: CGFloat,
                                        contentOffset: CGFloat,
                                        topInset: CGFloat,
                                        userInteracting: Bool) -> ChatFollowDecision {
        let previousHeight = lastContentHeight
        let growth = contentHeight - (previousHeight ?? contentHeight)
        defer { lastContentHeight = contentHeight }

        guard !userInteracting else { return .hold(offset: contentOffset) }
        guard followsEnd else { return .hold(offset: contentOffset) }
        guard previousHeight == nil || abs(growth) > 0.5 else { return .none }

        let target = -max(0, topInset)
        let atEnd = contentOffset <= target + 2
        if atEnd {
            // Growth at the pinned end is carried by keeping the same offset. No new scroll
            // transaction is started, so an in-flight glide is not restarted.
            return .carry(offset: target, growth: growth)
        }
        if followInFlight {
            catchUpOwed = true
            return .none
        }
        followInFlight = true
        catchUpOwed = false
        return .follow(offset: target)
    }
}


/// Geometry bridge between the upright iOS transcript and the established newest-first
/// scroll-anchor/follow policy. Reflection is its own inverse; no approximate scroll jumps.
public enum ChatUprightGeometry {
    public static func topInset(header: CGFloat, bottom: CGFloat, contentHeight: CGFloat,
                                viewportHeight: CGFloat) -> CGFloat {
        max(0, header, viewportHeight - max(0, bottom) - max(0, contentHeight))
    }

    public static func endOffset(contentHeight: CGFloat, viewportHeight: CGFloat,
                                 topInset: CGFloat, bottomInset: CGFloat) -> CGFloat {
        max(-max(0, topInset), max(0, contentHeight) + max(0, bottomInset) - max(0, viewportHeight))
    }

    public static func reflectedOffset(_ offset: CGFloat, contentHeight: CGFloat,
                                       viewportHeight: CGFloat) -> CGFloat {
        max(0, contentHeight) - max(0, viewportHeight) - offset
    }
}
