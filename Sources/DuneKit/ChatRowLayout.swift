import Foundation

/// The geometry and run rules for the phone transcript.
///
/// The values live in a platform-free module so the row builder, the table controller and the
/// tests all read the same numbers. Bubbles and timestamps are positioned here before any view is
/// built: the table only ever consumes a finished height, it never proposes one back to a cell.
public enum ChatLayout {
    // MARK: Horizontal rhythm

    /// The gutter between a bubble and the screen edge.
    public static let gutter: CGFloat = 16
    /// Inner padding of a bubble on the phone.
    public static let bubblePaddingH: CGFloat = 14
    public static let bubblePaddingV: CGFloat = 8
    /// Corner radius of a standalone bubble.
    public static let bubbleRadius: CGFloat = 18
    /// Corner radius where two bubbles in the same run meet.
    public static let joinedRadius: CGFloat = 6

    // MARK: Vertical rhythm

    /// Gap between the two bubbles of one same-speaker run.
    public static let runGap: CGFloat = 4
    /// Gap when the speaker changes.
    public static let speakerChangeGap: CGFloat = 14
    /// Gap between separate turns of the same speaker (after a timeout, reaction or card break).
    public static let turnGap: CGFloat = 6
    /// A run is broken when the next message is later than this.
    public static let runBreakInterval: TimeInterval = 300

    // MARK: Timestamp

    /// The timestamp sits inside the bubble, bottom-trailing.
    public static let timestampTrailing: CGFloat = 12
    public static let timestampBottom: CGFloat = 7
    /// Space between the message content and the timestamp band reserved below it.
    public static let timestampContentGap: CGFloat = 4
    public static let timestampDefaultSize = ChatSize(width: 48, height: 13)

    // MARK: Bubble width

    public static let userBubbleFraction: CGFloat = 0.84
    public static let assistantBubbleFraction: CGFloat = 0.88
    public static let minimumBubbleWidth: CGFloat = 44

    // MARK: Chrome

    /// Space between the composer's top edge and the bottom of the transcript viewport.
    public static let composerGap: CGFloat = 8
    public static let composerHorizontalGap: CGFloat = 8
    public static let composerVerticalPadding: CGFloat = 8
    public static let jumpButtonDiameter: CGFloat = 38
    public static let jumpButtonGap: CGFloat = 8
    public static let jumpBandPadding: CGFloat = 8
    /// The clear band reserved for the jump control when it is visible.
    public static var jumpBandHeight: CGFloat { jumpButtonDiameter + jumpBandPadding * 2 }
}

/// A size in points, owned here so the layout rules do not depend on a window server.
public struct ChatSize: Equatable, Sendable {
    public var width: CGFloat
    public var height: CGFloat

    public init(width: CGFloat, height: CGFloat) {
        self.width = width
        self.height = height
    }

    public static let zero = ChatSize(width: 0, height: 0)
}

/// A point in a row's coordinate space.
public struct ChatPoint: Equatable, Sendable {
    public var x: CGFloat
    public var y: CGFloat

    public init(x: CGFloat, y: CGFloat) {
        self.x = x
        self.y = y
    }

    public static let zero = ChatPoint(x: 0, y: 0)
}

/// A rectangle in a row's coordinate space.
public struct ChatRect: Equatable, Sendable {
    public var x: CGFloat
    public var y: CGFloat
    public var width: CGFloat
    public var height: CGFloat

    public init(x: CGFloat, y: CGFloat, width: CGFloat, height: CGFloat) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }

    public static let zero = ChatRect(x: 0, y: 0, width: 0, height: 0)

    public var minX: CGFloat { x }
    public var maxX: CGFloat { x + width }
    public var minY: CGFloat { y }
    public var maxY: CGFloat { y + height }
    public var midX: CGFloat { x + width / 2 }
    public var midY: CGFloat { y + height / 2 }

    public func contains(_ point: ChatPoint) -> Bool {
        point.x >= minX && point.x <= maxX && point.y >= minY && point.y <= maxY
    }

    public func intersects(_ other: ChatRect) -> Bool {
        minX < other.maxX && maxX > other.minX && minY < other.maxY && maxY > other.minY
    }
}

/// Which corners of a bubble are rounded, and by how much.
public struct ChatBubbleCorners: Equatable, Sendable {
    public var topLeading: CGFloat
    public var topTrailing: CGFloat
    public var bottomLeading: CGFloat
    public var bottomTrailing: CGFloat

    public init(topLeading: CGFloat, topTrailing: CGFloat,
                bottomLeading: CGFloat, bottomTrailing: CGFloat) {
        self.topLeading = topLeading
        self.topTrailing = topTrailing
        self.bottomLeading = bottomLeading
        self.bottomTrailing = bottomTrailing
    }

    public init(uniform radius: CGFloat) {
        self.init(topLeading: radius, topTrailing: radius,
                  bottomLeading: radius, bottomTrailing: radius)
    }

    public static func run(continuesPrevious: Bool,
                           continuesNext: Bool) -> ChatBubbleCorners {
        let never = ChatLayout.bubbleRadius
        let joined = ChatLayout.joinedRadius
        return ChatBubbleCorners(
            topLeading: continuesPrevious ? joined : never,
            topTrailing: continuesPrevious ? joined : never,
            bottomLeading: continuesNext ? joined : never,
            bottomTrailing: continuesNext ? joined : never
        )
    }
}

/// The measured bubble, with the content and timestamp frames already reserved.
public struct ChatBubbleLayout: Equatable, Sendable {
    public let size: ChatSize
    /// Content frame relative to the bubble's own origin.
    public let contentFrame: ChatRect
    /// Timestamp frame relative to the bubble's own origin, or nil when there is no timestamp.
    public let timestampFrame: ChatRect?
    public let corners: ChatBubbleCorners

    public init(size: ChatSize, contentFrame: ChatRect,
                timestampFrame: ChatRect?, corners: ChatBubbleCorners) {
        self.size = size
        self.contentFrame = contentFrame
        self.timestampFrame = timestampFrame
        self.corners = corners
    }
}

/// Bubble sizing shared by the measurer and the renderer.
public enum ChatBubbleGeometry {
    /// Size a bubble and reserve the timestamp band so the stamp can never cover a line of text.
    ///
    /// - Parameters:
    ///   - contentSize: The content measured at its preferred width, as supplied by `fittingContentSize`.
    ///   - timestampSize: The measured timestamp label, or nil when the message has no time.
    ///   - rowWidth: The full row width, including the outer gutters.
    ///   - isUser: Whether the bubble is the owner's.
    ///   - continuesPrevious/continuesNext: Whether the neighbouring bubble belongs to the same run.
    public static func bubble(contentSize: ChatSize,
                              timestampSize: ChatSize?,
                              rowWidth: CGFloat,
                              isUser: Bool,
                              continuesPrevious: Bool,
                              continuesNext: Bool) -> ChatBubbleLayout {
        let usable = max(0, rowWidth - ChatLayout.gutter * 2)
        let fraction = isUser ? ChatLayout.userBubbleFraction : ChatLayout.assistantBubbleFraction
        let maxBubbleWidth = max(ChatLayout.minimumBubbleWidth, usable * fraction)
        let maxContentWidth = max(0, maxBubbleWidth - ChatLayout.bubblePaddingH * 2)

        let clampedContentWidth = min(max(0, contentSize.width), maxContentWidth)
        var bubbleWidth = max(ChatLayout.minimumBubbleWidth,
                              clampedContentWidth + ChatLayout.bubblePaddingH * 2)
        if let timestampSize {
            let neededForStamp = timestampSize.width + ChatLayout.timestampTrailing
                + ChatLayout.bubblePaddingH
            bubbleWidth = max(bubbleWidth, neededForStamp)
        }
        bubbleWidth = min(maxBubbleWidth, ceil(bubbleWidth))

        let contentWidth = max(0, bubbleWidth - ChatLayout.bubblePaddingH * 2)
        let contentHeight = max(0, contentSize.height)
        let timestampFrame: ChatRect?
        let bubbleHeight: CGFloat
        if let timestampSize {
            let timestampY = ChatLayout.bubblePaddingV + contentHeight
                + ChatLayout.timestampContentGap
            timestampFrame = ChatRect(
                x: bubbleWidth - ChatLayout.timestampTrailing - timestampSize.width,
                y: timestampY,
                width: timestampSize.width,
                height: timestampSize.height
            )
            bubbleHeight = timestampY + timestampSize.height + ChatLayout.timestampBottom
        } else {
            timestampFrame = nil
            bubbleHeight = ChatLayout.bubblePaddingV * 2 + contentHeight
        }

        let contentFrame = ChatRect(
            x: ChatLayout.bubblePaddingH,
            y: ChatLayout.bubblePaddingV,
            width: contentWidth,
            height: contentHeight
        )
        return ChatBubbleLayout(
            size: ChatSize(width: bubbleWidth, height: ceil(bubbleHeight)),
            contentFrame: contentFrame,
            timestampFrame: timestampFrame,
            corners: .run(continuesPrevious: continuesPrevious,
                          continuesNext: continuesNext)
        )
    }

    /// Measure content in two passes so its height matches the bubble's preferred content
    /// width rather than the maximum width it was probed at.
    ///
    /// The first pass at the maximum content width yields the content's preferred width (its
    /// widest rendered line). The second pass measures height at that preferred width so a line
    /// that wraps there is reserved. The returned width is the content frame width after the
    /// minimum bubble width and timestamp band are accounted for; if either expands that frame
    /// beyond the preferred width, the preferred-width height is conservative for the wider draw.
    public static func fittingContentSize(rowWidth: CGFloat,
                                          isUser: Bool,
                                          timestampSize: ChatSize?,
                                          measure: (CGFloat) -> ChatSize) -> ChatSize {
        let usable = max(0, rowWidth - ChatLayout.gutter * 2)
        let fraction = isUser ? ChatLayout.userBubbleFraction : ChatLayout.assistantBubbleFraction
        let maxBubbleWidth = max(ChatLayout.minimumBubbleWidth, usable * fraction)
        let maxContentWidth = max(0, maxBubbleWidth - ChatLayout.bubblePaddingH * 2)

        let probe = measure(maxContentWidth)
        let preferredContentWidth = min(maxContentWidth,
                                        max(1, max(0, ceil(probe.width))))
        let shell = bubble(contentSize: ChatSize(width: preferredContentWidth, height: probe.height),
                           timestampSize: timestampSize,
                           rowWidth: rowWidth,
                           isUser: isUser,
                           continuesPrevious: false,
                           continuesNext: false)
        let fitted = preferredContentWidth >= maxContentWidth
            ? probe
            : measure(preferredContentWidth)
        return ChatSize(width: shell.contentFrame.width,
                        height: max(0, ceil(fitted.height)))
    }
}

/// Whether a bubble row continues the run above/below it.
public struct ChatRunPlacement: Equatable, Sendable {
    public let continuesPrevious: Bool
    public let continuesNext: Bool
    /// Gap above this row, in reading order.
    public let gap: CGFloat
    public let breakReason: ChatRunBreak?

    public init(continuesPrevious: Bool, continuesNext: Bool,
                gap: CGFloat, breakReason: ChatRunBreak?) {
        self.continuesPrevious = continuesPrevious
        self.continuesNext = continuesNext
        self.gap = gap
        self.breakReason = breakReason
    }
}

public enum ChatRunBreak: String, Equatable, Sendable {
    case first
    case speakerChange
    case timeout
    case reaction
    case chrome
}

/// The minimum facts a row contributes to its run.
public struct ChatRunMember: Equatable, Sendable {
    public let speaker: String?
    /// True for a plain message bubble; tool rows, system notes, reasoning and cards break a run.
    public let isMessage: Bool
    public let at: Date?
    public let hasReaction: Bool
    /// A row with attachments/cards/commentary chrome reserves its own spacing.
    public let breaksRun: Bool

    public init(speaker: String?,
                isMessage: Bool = true,
                at: Date? = nil,
                hasReaction: Bool = false,
                breaksRun: Bool = false) {
        self.speaker = speaker
        self.isMessage = isMessage
        self.at = at
        self.hasReaction = hasReaction
        self.breaksRun = breaksRun
    }
}

/// The one implementation of consecutive-bubble runs and the gaps between them.
public enum ChatRowBuilder {
    /// Whether `next` can join the run ending at `previous`.
    public static func canJoin(_ previous: ChatRunMember, _ next: ChatRunMember) -> Bool {
        guard previous.isMessage, next.isMessage else { return false }
        guard !previous.breaksRun, !next.breaksRun else { return false }
        guard !previous.hasReaction, !next.hasReaction else { return false }
        guard let left = previous.speaker, let right = next.speaker, left == right else {
            return false
        }
        if let a = previous.at, let b = next.at {
            let delta = b.timeIntervalSince(a)
            guard delta >= 0, delta <= ChatLayout.runBreakInterval else { return false }
        }
        return true
    }

    static func breakReason(_ previous: ChatRunMember, _ next: ChatRunMember) -> ChatRunBreak? {
        if previous.breaksRun || next.breaksRun { return .chrome }
        if previous.hasReaction || next.hasReaction { return .reaction }
        if previous.speaker != next.speaker { return .speakerChange }
        if let a = previous.at, let b = next.at {
            let delta = b.timeIntervalSince(a)
            if delta < 0 || delta > ChatLayout.runBreakInterval { return .timeout }
        }
        return .speakerChange
    }

    /// Apply the run rules and gaps to a chronological list of message rows.
    public static func applyRunsAndGaps(_ members: [ChatRunMember]) -> [ChatRunPlacement] {
        guard !members.isEmpty else { return [] }
        var joins = Array(repeating: false, count: max(0, members.count - 1))
        if members.count > 1 {
            for index in 0..<(members.count - 1) {
                joins[index] = canJoin(members[index], members[index + 1])
            }
        }
        return members.indices.map { index in
            let previousJoin = index > 0 ? joins[index - 1] : false
            let nextJoin = index < joins.count ? joins[index] : false
            let gap: CGFloat
            let reason: ChatRunBreak?
            if index == 0 {
                gap = 0
                reason = .first
            } else if previousJoin {
                gap = ChatLayout.runGap
                reason = nil
            } else {
                reason = breakReason(members[index - 1], members[index])
                if members[index - 1].speaker != members[index].speaker {
                    gap = ChatLayout.speakerChangeGap
                } else {
                    gap = ChatLayout.turnGap
                }
            }
            return ChatRunPlacement(
                continuesPrevious: previousJoin,
                continuesNext: nextJoin,
                gap: gap,
                breakReason: reason
            )
        }
    }

    /// A full bubble row: the run placement, the measured bubble and its frame inside the row.
    public static func bubbleRow(id: String,
                                 gap: CGFloat,
                                 rowWidth: CGFloat,
                                 isUser: Bool,
                                 contentSize: ChatSize,
                                 timestampSize: ChatSize?,
                                 continuesPrevious: Bool,
                                 continuesNext: Bool) -> ChatRowLayout {
        let bubble = ChatBubbleGeometry.bubble(
            contentSize: contentSize,
            timestampSize: timestampSize,
            rowWidth: rowWidth,
            isUser: isUser,
            continuesPrevious: continuesPrevious,
            continuesNext: continuesNext
        )
        let bubbleX = isUser
            ? max(ChatLayout.gutter, rowWidth - ChatLayout.gutter - bubble.size.width)
            : ChatLayout.gutter
        let origin = ChatPoint(x: bubbleX, y: gap)
        let bubbleFrame = ChatRect(x: origin.x, y: origin.y,
                                   width: bubble.size.width, height: bubble.size.height)
        let timestampFrame = bubble.timestampFrame.map {
            ChatRect(x: origin.x + $0.x, y: origin.y + $0.y,
                     width: $0.width, height: $0.height)
        }
        let contentFrame = ChatRect(
            x: origin.x + bubble.contentFrame.x,
            y: origin.y + bubble.contentFrame.y,
            width: bubble.contentFrame.width,
            height: bubble.contentFrame.height
        )
        return ChatRowLayout(
            id: id,
            gap: gap,
            contentHeight: bubble.size.height,
            height: ceil(gap + bubble.size.height),
            bubble: bubble,
            bubbleOrigin: origin,
            contentFrame: contentFrame,
            timestampFrame: timestampFrame,
            bubbleFrame: bubbleFrame
        )
    }
}

/// A finished row geometry: everything the table and the cell need, with no measurement left to do.
public struct ChatRowLayout: Equatable, Sendable {
    public let id: String
    /// Gap above the row's visual content (already included in `height`).
    public let gap: CGFloat
    /// Visual height below the gap.
    public let contentHeight: CGFloat
    /// Exact fixed height for the table cell: `gap + contentHeight`.
    public let height: CGFloat
    public let bubble: ChatBubbleLayout?
    public let bubbleOrigin: ChatPoint?
    /// Content frame in row coordinates.
    public let contentFrame: ChatRect?
    /// Timestamp frame in row coordinates.
    public let timestampFrame: ChatRect?
    /// Bubble frame in row coordinates.
    public let bubbleFrame: ChatRect?

    public init(id: String,
                gap: CGFloat,
                contentHeight: CGFloat,
                height: CGFloat,
                bubble: ChatBubbleLayout? = nil,
                bubbleOrigin: ChatPoint? = nil,
                contentFrame: ChatRect? = nil,
                timestampFrame: ChatRect? = nil,
                bubbleFrame: ChatRect? = nil) {
        self.id = id
        self.gap = gap
        self.contentHeight = contentHeight
        self.height = height
        self.bubble = bubble
        self.bubbleOrigin = bubbleOrigin
        self.contentFrame = contentFrame
        self.timestampFrame = timestampFrame
        self.bubbleFrame = bubbleFrame
    }

    /// A plain fixed-height row that does not draw a bubble (tools, cards, notices).
    public static func fixed(id: String, gap: CGFloat, contentHeight: CGFloat) -> ChatRowLayout {
        let visual = max(0, contentHeight)
        return ChatRowLayout(id: id,
                             gap: max(0, gap),
                             contentHeight: visual,
                             height: ceil(max(0, gap) + visual))
    }
}

/// Insets for the flipped transcript table and visuals.
public struct ChatInsets: Equatable, Sendable {
    public var top: CGFloat
    public var left: CGFloat
    public var bottom: CGFloat
    public var right: CGFloat

    public init(top: CGFloat, left: CGFloat = 0, bottom: CGFloat, right: CGFloat = 0) {
        self.top = top
        self.left = left
        self.bottom = bottom
        self.right = right
    }
}

/// Geometry for the floating composer and the jump control.
public enum ChatChromeGeometry {
    /// Bottom inset of the transcript's visual content: the last row clears the composer, the
    /// home indicator, and the jump control's reserved band when that control is shown.
    public static func transcriptBottomInset(composerHeight: CGFloat,
                                             safeBottom: CGFloat,
                                             jumpVisible: Bool) -> CGFloat {
        let composer = max(0, composerHeight) + ChatLayout.composerGap + max(0, safeBottom)
        return composer + (jumpVisible ? ChatLayout.jumpBandHeight : 0)
    }

    /// Top inset beneath the floating header.
    public static func transcriptTopInset(safeTop: CGFloat,
                                          headerHeight: CGFloat,
                                          extra: CGFloat = 8) -> CGFloat {
        max(0, safeTop) + max(0, headerHeight) + max(0, extra)
    }

    /// Frame of the jump button in a viewport, using top-left coordinates.
    ///
    /// The button lives in the clear band directly above the composer; because the transcript's
    /// bottom inset includes `jumpBandHeight`, the newest row can always scroll clear of it.
    public static func jumpButtonFrame(viewportWidth: CGFloat,
                                       viewportHeight: CGFloat,
                                       composerHeight: CGFloat,
                                       safeBottom: CGFloat) -> ChatRect {
        let size = ChatLayout.jumpButtonDiameter
        let composerTop = viewportHeight - safeBottom - ChatLayout.composerGap - composerHeight
        let bandBottom = composerTop - ChatLayout.jumpButtonGap
        let x = (viewportWidth - size) / 2
        let y = bandBottom - ChatLayout.jumpBandPadding - size
        return ChatRect(x: x, y: y, width: size, height: size)
    }

    /// The clear band occupied by the jump button and its breathing room.
    public static func jumpClearBand(viewportWidth: CGFloat,
                                     viewportHeight: CGFloat,
                                     composerHeight: CGFloat,
                                     safeBottom: CGFloat) -> ChatRect {
        let composerTop = viewportHeight - safeBottom - ChatLayout.composerGap - composerHeight
        let bottom = composerTop - ChatLayout.jumpButtonGap
        return ChatRect(x: 0, y: bottom - ChatLayout.jumpBandHeight,
                        width: viewportWidth, height: ChatLayout.jumpBandHeight)
    }

    /// Height of the top-edge glass band: the safe-area height above the floating header, so the
    /// band begins at the physical screen edge and ends at the header's top boundary.
    public static func topGlassBandHeight(safeTop: CGFloat) -> CGFloat {
        max(0, safeTop)
    }

    /// Full-screen-space height of the live top backdrop: physical top through the status area
    /// and measured floating header, with a short taper into the transcript below the controls.
    public static func headerBackdropHeight(safeTop: CGFloat, headerHeight: CGFloat,
                                            tail: CGFloat = 16) -> CGFloat {
        max(0, safeTop) + max(0, headerHeight) + min(max(0, tail), 28)
    }

    /// Accessibility rendering decision for the header backdrop. Reduce Transparency asks for a
    /// legible solid page fallback. Increase Contrast alone keeps the real blur and adds only a
    /// subordinate page-colour veil; normal mode uses the pure live blur.
    public static func headerBackdropMode(reduceTransparency: Bool,
                                          increaseContrast: Bool) -> HeaderBackdropMode {
        if reduceTransparency { return .solidFallback }
        if increaseContrast { return .blurWithContrastVeil }
        return .blur
    }
}

public enum HeaderBackdropMode: Equatable, Sendable {
    case blur
    case blurWithContrastVeil
    case solidFallback
}
